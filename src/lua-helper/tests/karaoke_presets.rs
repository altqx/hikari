mod karaoke_support;

use hikari_automation::karaoke_templates::karaok_effect;
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreset, LuaScriptHost, RunOutcome, ScriptHostEvent,
    ScriptHostState, apply_macro_result, read_karaoke_preset, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use karaoke_support::{
    corpus_dir, encode_ass_text, fake_measure_reply, helper_path, include_dir, load_ass_text,
    preset_fixtures_dir, presets_dir, without_karaoke_marks,
};
use serde_json::Value as JsonValue;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ALL: &str = "Apply karaoke template";
const UPSTREAM_KARAOK_APPLY: &str = "Apply karaoke template (modded with furigana)";
const SELECTED: &str = "Apply karaoke template to selected lines";

fn pristine_script() -> String {
    corpus_dir()
        .join("kara-templater-aegisub-3.2.2.lua")
        .to_string_lossy()
        .into_owned()
}

fn karaok_dir() -> PathBuf {
    corpus_dir().join("karaok")
}

fn upstream_karaok() -> String {
    karaok_dir()
        .join("kara-templater-karaok.lua")
        .to_string_lossy()
        .into_owned()
}

struct PresetEntry {
    file: String,
    preset: KaraokePreset,
}

fn all_presets() -> Vec<PresetEntry> {
    let mut names: Vec<String> = std::fs::read_dir(presets_dir())
        .expect("read presets dir")
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".ass").then_some(name)
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|file| {
            let bytes = std::fs::read(presets_dir().join(&file)).expect("read preset");
            let preset = read_karaoke_preset(&bytes)
                .unwrap_or_else(|| panic!("preset {file} failed to parse"));
            PresetEntry { file, preset }
        })
        .collect()
}

fn filtered_presets(kara_ok: bool) -> Vec<PresetEntry> {
    all_presets()
        .into_iter()
        .filter(|p| p.preset.kara_ok == kara_ok)
        .collect()
}

fn fixture_with(preset: &KaraokePreset, fixture: &str) -> String {
    let mut text = std::fs::read_to_string(preset_fixtures_dir().join(fixture))
        .unwrap_or_else(|e| panic!("read fixture {fixture}: {e}"));
    let mut lines = String::new();
    for l in &preset.lines {
        lines.push_str(&format!(
            "Comment: {},0:00:00.00,0:00:00.00,Romaji,,0,0,0,{},{}\n",
            l.layer, l.effect, l.text
        ));
    }
    let at = text.find("Dialogue: ").expect("fixture has Dialogue:");
    text.insert_str(at, &lines);
    text
}

fn fixture_for(preset: &KaraokePreset) -> &'static str {
    if preset.kara_ok {
        "fixture-karaok.ass"
    } else {
        "fixture.ass"
    }
}

fn golden_of(preset_file: &str, suffix: &str) -> String {
    let stem = preset_file.strip_suffix(".ass").unwrap_or(preset_file);
    let path = preset_fixtures_dir().join(format!("{stem}{suffix}"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()))
}

fn generated_lines(ass_text: &str) -> Vec<&str> {
    ass_text
        .lines()
        .filter(|l| l.starts_with("Dialogue: ") && l.contains(",fx,"))
        .collect()
}

fn in_karaok_mode(mut text: String) -> String {
    let at = text.find("ScriptType: v4.00+\n").expect("ScriptType line");
    let after = at + "ScriptType: v4.00+\n".len();
    text.insert_str(after, "Karaoke Templater: karaOK\n");
    text
}

struct RunOutput {
    log: String,
    report: JsonValue,
}

fn apply_script(session: &mut DocumentSession, script: &str, macro_name: &str) -> RunOutput {
    let includes = if script == upstream_karaok() {
        format!(
            "{}\n{}",
            include_dir(),
            karaok_dir().join("include").display()
        )
    } else {
        include_dir()
    };
    let host = LuaScriptHost::new(helper_path(), script, includes, 3);
    host.set_service_handler(Some(Arc::new(|r, reply| {
        reply(fake_measure_reply(&r));
    })));
    let log = Arc::new(Mutex::new(String::new()));
    let log_ref = log.clone();
    host.set_listener(Arc::new(move |ev| {
        if let ScriptHostEvent::Logged { text, .. } = ev {
            log_ref.lock().unwrap().push_str(&text);
        }
    }));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(10)),
        ScriptHostState::Ready,
        "{script}: {}",
        host.last_error()
    );
    let index = host
        .info()
        .macros
        .iter()
        .position(|m| m.name == macro_name)
        .unwrap_or_else(|| panic!("no macro {macro_name} in {script}")) as i32;
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    assert!(host.run(index, &snapshot, false));
    let (outcome, msg) = host
        .wait_finished(Duration::from_secs(50))
        .expect("finished");
    let log_text = log.lock().unwrap().clone();
    assert_eq!(outcome, RunOutcome::Ok, "{script}: {msg}\n{log_text}");
    let res = host.last_result().expect("last result");
    let report = if res.report.is_empty() {
        JsonValue::Null
    } else {
        serde_json::from_str(&res.report).unwrap_or(JsonValue::Null)
    };
    apply_macro_result(session, &snapshot, &res, macro_name, "").expect("apply");
    RunOutput {
        log: log_text,
        report,
    }
}

fn templated(ass_text: &str, script: &str, macro_name: &str) -> String {
    let mut session = DocumentSession::new(load_ass_text(ass_text), false);
    apply_script(&mut session, script, macro_name);
    encode_ass_text(&without_karaoke_marks(session.document()))
}

// parity: KaraokePresets.TenPresetsReadWithTitlesAndDescriptions
#[test]
fn karaoke_presets_ten_presets_read_with_titles_and_descriptions() {
    let all = all_presets();
    assert!(all.len() >= 10);
    let mut titles = BTreeSet::new();
    for entry in all {
        assert!(
            titles.insert(entry.preset.title.clone()),
            "duplicate title {} in {}",
            entry.preset.title,
            entry.file
        );
        assert!(!entry.preset.description.is_empty(), "{}", entry.file);
        assert!(!entry.preset.lines.is_empty(), "{}", entry.file);
    }
}

// parity: KaraokePresets.OnlyTemplateAndCodeCommentsMakeAPreset
#[test]
fn karaoke_presets_only_template_and_code_comments_make_a_preset() {
    let head = "[Script Info]\nTitle: T\nDescription: D\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let read = |events: &str| read_karaoke_preset(format!("{head}{events}").as_bytes());
    let ok = read(
        "Comment: 1,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n\
         Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n",
    )
    .expect("valid preset");
    assert_eq!(ok.lines.len(), 2);
    assert_eq!(ok.lines[0].layer, 1);
    assert_eq!(ok.lines[0].effect, "template syl");
    assert_eq!(ok.lines[0].text, "{\\b1}");
    assert_eq!(ok.lines[1].effect, "code once");
    assert_eq!(ok.title, "T");
    assert_eq!(ok.description, "D");
    assert!(read("").is_none());
    assert!(
        read("Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\b1}\n").is_none()
    );
    assert!(read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,karaoke,{\\k10}a\n").is_none());
    assert!(
        read("Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,templates syl,{\\b1}\n").is_none()
    );
    assert!(
        read_karaoke_preset(
            b"[Script Info]\nTitle: T\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,x\n"
        )
        .is_none()
    );
}

// parity: KaraokePresets.EachStockPresetGeneratesItsGolden
#[test]
fn karaoke_presets_each_stock_preset_generates_its_golden() {
    let pristine = pristine_script();
    for entry in filtered_presets(false) {
        let input = fixture_with(&entry.preset, "fixture.ass");
        let reference = templated(&input, &pristine, ALL);
        assert!(!reference.is_empty(), "{}", entry.file);
        assert_eq!(
            reference,
            golden_of(&entry.file, ".out.ass"),
            "pristine 3.2.2 mismatch on {}",
            entry.file
        );

        let mut session = DocumentSession::new(load_ass_text(&input), false);
        let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        assert_eq!(
            encode_ass_text(&without_karaoke_marks(session.document())),
            reference,
            "{}",
            entry.file
        );
        assert_eq!(
            out.report.get("problems").and_then(JsonValue::as_i64),
            Some(0),
            "{}: {}",
            entry.file,
            out.log
        );
        let mut generated = 0i64;
        for l in session.document().lines() {
            if l.comment || l.effect != b"fx" {
                continue;
            }
            generated += 1;
            assert_eq!(l.style, b"Romaji");
            assert!(!l.text.contains(&b'$'));
            assert!(!l.text.contains(&b'!'));
        }
        assert!(generated > 0);
        assert_eq!(
            out.report.get("generated").and_then(JsonValue::as_i64),
            Some(generated)
        );
    }
}

// parity: KaraokePresets.ScaledStylesKeepTheirScale
#[test]
fn karaoke_presets_scaled_styles_keep_their_scale() {
    let cases = [
        (
            "04-scale-pop.ass",
            vec!["\\fscx104\\fscy156\\1c", "\\fscx80\\fscy120)"],
        ),
        ("08-echo.ass", vec!["\\fscx144\\fscy216\\alpha"]),
    ];
    let all = all_presets();
    let pristine = pristine_script();
    for (file, scales) in cases {
        let entry = all.iter().find(|p| p.file == file).expect("preset found");
        let mut text = fixture_with(&entry.preset, "fixture.ass");
        let style =
            "Style: Romaji,Arial,48,&H00FFFFFF,&H00FF8C3C,&H00202020,&H80000000,0,0,0,0,100,100,";
        let at = text.find(style).expect("Romaji style");
        text.replace_range(at + style.len() - 8..at + style.len(), "80,120,");
        let reference = templated(&text, &pristine, ALL);
        let mut session = DocumentSession::new(load_ass_text(&text), false);
        apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        assert_eq!(
            encode_ass_text(&without_karaoke_marks(session.document())),
            reference
        );
        let mut scaled = 0;
        for l in session.document().lines() {
            if l.comment || l.effect != b"fx" {
                continue;
            }
            let lt = String::from_utf8_lossy(&l.text);
            if !lt.contains("\\fsc") {
                continue;
            }
            scaled += 1;
            for s in &scales {
                assert!(lt.contains(s), "{file}: {lt}");
            }
        }
        assert!(scaled > 0);
    }
}

// parity: KaraokePresets.KaraOKPresetsGiveUpstreamKaraOKsLinesOrADeparture
#[test]
fn karaoke_presets_karaok_presets_give_upstream_karaoks_lines_or_a_departure() {
    let departures: BTreeSet<(&str, &str)> = [
        ("11-word-pop.ass", "fixture-karaok.ass"),
        ("11-word-pop.ass", "fixture-thai.ass"),
        ("12-word-wipe.ass", "fixture-karaok.ass"),
        ("12-word-wipe.ass", "fixture-thai.ass"),
        ("13-letter-cascade.ass", "fixture-thai.ass"),
        ("14-letter-shimmer.ass", "fixture-thai.ass"),
        ("15-furigana-rise.ass", "fixture-karaok.ass"),
        ("19-line-gradient.ass", "fixture-thai.ass"),
        ("20-thai-fade.ass", "fixture-thai.ass"),
    ]
    .into_iter()
    .collect();
    let all = filtered_presets(true);
    assert_eq!(all.len(), 10);
    let upstream_script = upstream_karaok();
    for entry in &all {
        for fixture in ["fixture-karaok.ass", "fixture-thai.ass"] {
            let input = fixture_with(&entry.preset, fixture);
            let suffix = if fixture == "fixture-thai.ass" {
                ".thai.out.ass"
            } else {
                ".out.ass"
            };
            let departure = departures.contains(&(entry.file.as_str(), fixture));
            let upstream = templated(&input, &upstream_script, UPSTREAM_KARAOK_APPLY);
            assert!(!upstream.is_empty(), "{} on {fixture}", entry.file);
            let mut session = DocumentSession::new(load_ass_text(&input), false);
            let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
            assert_eq!(
                out.report.get("problems").and_then(JsonValue::as_i64),
                Some(0),
                "{} on {fixture}: {}",
                entry.file,
                out.log
            );
            let built_in = encode_ass_text(&without_karaoke_marks(session.document()));
            assert_eq!(
                built_in,
                golden_of(&entry.file, suffix),
                "{} on {fixture}",
                entry.file
            );
            if departure {
                assert_ne!(upstream, built_in, "{} on {fixture}", entry.file);
            } else {
                assert_eq!(upstream, built_in, "{} on {fixture}", entry.file);
            }
            assert!(!generated_lines(&built_in).is_empty());
        }
    }
}

// parity: KaraokePresets.StockPresetsTranslatedToKaraOKGiveUpstreamKaraOKsLines
#[test]
fn karaoke_presets_stock_presets_translated_to_karaok_give_upstream_karaoks_lines() {
    let upstream_script = upstream_karaok();
    for mut entry in filtered_presets(false) {
        for l in &mut entry.preset.lines {
            l.effect = karaok_effect(&l.effect);
        }
        let input = in_karaok_mode(fixture_with(&entry.preset, "fixture.ass"));
        let upstream = templated(&input, &upstream_script, UPSTREAM_KARAOK_APPLY);
        assert!(!upstream.is_empty(), "{}", entry.file);
        let mut session = DocumentSession::new(load_ass_text(&input), false);
        let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        assert_eq!(
            out.report.get("problems").and_then(JsonValue::as_i64),
            Some(0),
            "{}: {}",
            entry.file,
            out.log
        );
        assert_eq!(
            encode_ass_text(&without_karaoke_marks(session.document())),
            upstream,
            "{}",
            entry.file
        );
        assert!(!generated_lines(&upstream).is_empty());
    }
}

// parity: KaraokePresets.RegeneratingOneLineChangesNothing
#[test]
fn karaoke_presets_regenerating_one_line_changes_nothing() {
    for entry in all_presets() {
        let input = fixture_with(&entry.preset, fixture_for(&entry.preset));
        let mut session = DocumentSession::new(load_ass_text(&input), false);
        apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, ALL);
        let whole = encode_ass_text(&without_karaoke_marks(session.document()));
        let karaoke: Vec<_> = session
            .document()
            .lines()
            .filter(|l| l.effect == b"karaoke" && l.style == b"Romaji")
            .map(|l| l.id)
            .collect();
        assert_eq!(
            karaoke.len(),
            if entry.preset.kara_ok { 4 } else { 3 },
            "{}",
            entry.file
        );
        for id in karaoke {
            session.set_selection(Selection {
                active: Some(id),
                selected: [id].into_iter().collect(),
                ..Selection::default()
            });
            let out = apply_script(&mut session, BUILTIN_KARAOKE_TEMPLATER, SELECTED);
            assert_eq!(
                out.report.get("problems").and_then(JsonValue::as_i64),
                Some(0),
                "{}",
                entry.file
            );
            assert_eq!(
                encode_ass_text(&without_karaoke_marks(session.document())),
                whole,
                "{}",
                entry.file
            );
        }
    }
}
