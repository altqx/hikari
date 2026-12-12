#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use hikari_i18n::I18n;
use hikari_settings::{
    ApplyMode, Defaults, Hub, MemoryStorage, SETTING_APPLY_AUDIT, SETTING_DEFINITIONS,
    SettingDisposition, SettingValue, SettingsStorage, WindowId, apply_notice_ftl,
    find_apply_audit, find_setting, mode_counts, pending_counts_by_card, project_may_set,
};

const KNOWN_CARDS: &[&str] = &[
    "#1698-PR2",
    "#1698-PR3",
    "B1",
    "B2",
    "B3",
    "B4",
    "B5",
    "B6a",
    "B6b",
    "B7",
    "B8",
    "B10",
    "B11",
    "B13",
    "B16",
    "Hotkeys",
];

#[test]
fn setting_apply_audit_is_sorted_unique_and_matches_every_active_definition() {
    for pair in SETTING_APPLY_AUDIT.windows(2) {
        assert!(
            pair[0].id < pair[1].id,
            "SETTING_APPLY_AUDIT must be strictly sorted by id: `{}` before `{}`",
            pair[0].id,
            pair[1].id
        );
    }

    let expected_active: BTreeSet<&str> = SETTING_DEFINITIONS
        .iter()
        .filter(|def| def.disposition != SettingDisposition::Excluded)
        .map(|def| def.id)
        .collect();
    let mut audited = BTreeSet::new();
    for entry in SETTING_APPLY_AUDIT {
        assert!(
            audited.insert(entry.id),
            "duplicate SETTING_APPLY_AUDIT entry: `{}`",
            entry.id
        );
        assert_eq!(find_apply_audit(entry.id), Some(entry));
    }

    let missing: Vec<&str> = expected_active.difference(&audited).copied().collect();
    let extra: Vec<&str> = audited.difference(&expected_active).copied().collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "SETTING_APPLY_AUDIT drifted from SETTING_DEFINITIONS: missing={missing:?}, extra={extra:?}"
    );
}

#[test]
fn setting_apply_audit_owners_cards_and_notices_are_valid() {
    let i18n = I18n::bundled();
    for entry in SETTING_APPLY_AUDIT {
        match entry.mode {
            ApplyMode::Live { owner } | ApplyMode::OnAction { owner } => {
                assert!(
                    !owner.trim().is_empty(),
                    "`{}` must name a non-empty owner",
                    entry.id
                );
                assert_eq!(apply_notice_ftl(entry.id), None);
            }
            ApplyMode::NextOpen { owner, notice_ftl }
            | ApplyMode::Restart { owner, notice_ftl } => {
                assert!(
                    !owner.trim().is_empty(),
                    "`{}` must name a non-empty owner",
                    entry.id
                );
                assert!(
                    !notice_ftl.trim().is_empty(),
                    "`{}` must name a non-empty Fluent notice key",
                    entry.id
                );
                assert_eq!(apply_notice_ftl(entry.id), Some(notice_ftl));
                assert!(
                    i18n.try_get(notice_ftl).is_some(),
                    "`{}` notice_ftl `{notice_ftl}` missing from English Fluent catalog",
                    entry.id
                );
            }
            ApplyMode::PendingPanel { card } => {
                assert!(
                    KNOWN_CARDS.contains(&card),
                    "`{}` names unknown card `{card}`",
                    entry.id
                );
                assert_eq!(apply_notice_ftl(entry.id), None);
            }
        }
    }

    for audio_next_open in [
        "audio.delay",
        "audio.ramCache",
        "audio.cacheFilesLimit",
        "video.acceptedAudioStream",
    ] {
        assert_eq!(
            apply_notice_ftl(audio_next_open),
            Some("options-applies-when-the-audio-opens")
        );
    }

    let summary = mode_counts();
    let by_card = pending_counts_by_card();
    assert_eq!(
        summary.live
            + summary.on_action
            + summary.next_open
            + summary.restart
            + summary.pending_panel,
        summary.total
    );
    assert_eq!(by_card.values().sum::<usize>(), summary.pending_panel);

    println!(
        "#1698 audit summary: total={} live={} on_action={} next_open={} restart={} pending={}",
        summary.total,
        summary.live,
        summary.on_action,
        summary.next_open,
        summary.restart,
        summary.pending_panel
    );
    for (card, count) in &by_card {
        println!("  pending[{card}] = {count}");
    }
}

type SeenLog = Arc<Mutex<BTreeMap<(WindowId, &'static str), Vec<SettingValue>>>>;

#[test]
fn every_live_audited_setting_notifies_every_window_across_write_paths() {
    let defaults = Defaults::default();
    let mut hub = Hub::new(defaults);
    let w1 = WindowId(1);
    let w2 = WindowId(2);
    hub.open_window(w1, None, false);
    hub.open_window(w2, None, false);

    let live_ids: Vec<&'static str> = SETTING_APPLY_AUDIT
        .iter()
        .filter_map(|entry| matches!(entry.mode, ApplyMode::Live { .. }).then_some(entry.id))
        .collect();
    assert!(!live_ids.is_empty());

    let seen: SeenLog = Arc::new(Mutex::new(BTreeMap::new()));
    for &window in &[w1, w2] {
        for &id in &live_ids {
            let def = find_setting(id).expect("live setting in SETTING_DEFINITIONS");
            let log = Arc::clone(&seen);
            hub.bind(def, window, move |val| {
                log.lock()
                    .unwrap()
                    .entry((window, id))
                    .or_default()
                    .push(val.clone());
            });
        }
    }

    for &id in &live_ids {
        let def = find_setting(id).expect("live setting in SETTING_DEFINITIONS");
        let next = defaults.next_value(def);
        hub.set(id, next.clone()).unwrap();
        for &window in &[w1, w2] {
            let recorded = seen.lock().unwrap();
            assert_eq!(
                recorded.get(&(window, id)).and_then(|v| v.last()),
                Some(&next),
                "live setting `{id}` failed to notify {window:?} on set"
            );
        }

        hub.reset(id);
        let default_val = defaults.value(def);
        for &window in &[w1, w2] {
            let recorded = seen.lock().unwrap();
            assert_eq!(
                recorded.get(&(window, id)).and_then(|v| v.last()),
                Some(&default_val),
                "live setting `{id}` failed to notify {window:?} on reset"
            );
        }

        hub.set(id, next.clone()).unwrap();
    }

    hub.reset_all();
    for &id in &live_ids {
        let def = find_setting(id).expect("live setting in SETTING_DEFINITIONS");
        let default_val = defaults.value(def);
        for &window in &[w1, w2] {
            let recorded = seen.lock().unwrap();
            assert_eq!(
                recorded.get(&(window, id)).and_then(|v| v.last()),
                Some(&default_val),
                "live setting `{id}` failed to notify {window:?} on reset_all"
            );
        }
    }

    let projectable_live: Vec<&'static str> = live_ids
        .iter()
        .copied()
        .filter(|id| project_may_set(find_setting(id).unwrap(), true))
        .collect();
    if let Some(&id) = projectable_live.first() {
        let def = find_setting(id).unwrap();
        let override_val = defaults.next_value(def);
        let mut proj = MemoryStorage::default();
        proj.write(def, override_val.clone());
        hub.set_project(w1, Some(proj));
        hub.set_trusted(w1, true);
        let recorded = seen.lock().unwrap();
        assert_eq!(
            recorded.get(&(w1, id)).and_then(|v| v.last()),
            Some(&override_val),
            "project override on `{id}` must apply to w1"
        );
        assert_ne!(
            recorded.get(&(w2, id)).and_then(|v| v.last()),
            Some(&override_val),
            "project override on `{id}` must stay isolated from w2"
        );
    }
}
