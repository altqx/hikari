#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{AppContext as _, TestAppContext};
use hikari_editor::{TagButtonSettingsList, TagButtonsChanged};
use hikari_editor_core::{MAX_TAG_BUTTONS, TagButton, TagButtonProblem, TagButtonType};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{I18nEntity, SettingsEntity};

fn tag_button(name: &str, tag: &str) -> TagButton {
    TagButton {
        name: name.to_owned(),
        tag: tag.to_owned(),
        kind: TagButtonType::AtCaret,
        icon: String::new(),
    }
}

// parity: SettingsApplyTests::theTagButtonsFollowAWriteFromOutsideThem
#[gpui::test]
fn the_tag_buttons_follow_a_write_from_outside_them(cx: &mut TestAppContext) {
    let changed = Arc::new(AtomicUsize::new(0));
    let changed_sub = Arc::clone(&changed);
    let (settings, buttons, _sub) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let buttons =
            cx.new(|cx| TagButtonSettingsList::new(settings.clone(), i18n, WindowId(0), cx));
        let sub = cx.subscribe(&buttons, move |_, _: &TagButtonsChanged, _| {
            changed_sub.fetch_add(1, Ordering::SeqCst);
        });
        (settings, buttons, sub)
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(
                ids::EDITOR_TAG_BUTTON1,
                tag_button("Italic", "\\i1").to_legacy(),
                cx,
            )
            .unwrap();
            s.set(ids::EDITOR_TAG_BUTTONS, 1i64, cx).unwrap();
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.count(), 1);
        let first = list.button(0).expect("first tag button");
        assert_eq!(first.name, "Italic");
        assert_eq!(first.tag, "\\i1");
    });
    assert_eq!(changed.load(Ordering::SeqCst), 2);
}

// parity: SettingsApplyTests::theTagButtonsFollowARowReset
#[gpui::test]
fn the_tag_buttons_follow_a_row_reset(cx: &mut TestAppContext) {
    let (settings, buttons) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let buttons =
            cx.new(|cx| TagButtonSettingsList::new(settings.clone(), i18n, WindowId(0), cx));
        (settings, buttons)
    });

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            b.add(
                "Bold".to_owned(),
                "\\b1".to_owned(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            )
            .expect("add bold button");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.reset(ids::EDITOR_TAG_BUTTON1, cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.button(0).expect("first button").name, "T1");
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.reset(ids::EDITOR_TAG_BUTTONS, cx);
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        assert_eq!(buttons.read(cx).count(), 0);
    });
}

// parity: SettingsApplyTests::theTagButtonsKeepTheirOwnWriteOfSeveralSettings
#[gpui::test]
fn the_tag_buttons_keep_their_own_write_of_several_settings(cx: &mut TestAppContext) {
    let (settings, buttons) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let buttons =
            cx.new(|cx| TagButtonSettingsList::new(settings.clone(), i18n, WindowId(0), cx));
        (settings, buttons)
    });

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            b.replace_all(
                vec![
                    tag_button("Bold", "\\b1"),
                    tag_button("Italic", "\\i1"),
                    tag_button("Blur", "\\blur2"),
                ],
                cx,
            )
            .expect("replace with three buttons");
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.count(), 3);
        assert_eq!(list.button(1).expect("second").name, "Italic");
        assert_eq!(list.button(2).expect("third").name, "Blur");
        assert_eq!(
            settings
                .read(cx)
                .integer(ids::EDITOR_TAG_BUTTONS, WindowId(0)),
            3
        );
    });

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            assert!(b.move_item(0, 2, cx));
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.button(0).expect("first after move").name, "Blur");
        assert_eq!(list.button(2).expect("third after move").name, "Bold");
    });

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            assert!(b.remove(0, cx));
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.count(), 2);
        assert_eq!(list.button(0).expect("first after remove").name, "Italic");
        assert_eq!(list.button(1).expect("second after remove").name, "Bold");
    });
}

#[gpui::test]
fn replace_all_validates_before_mutating_model_or_settings(cx: &mut TestAppContext) {
    let (settings, buttons) = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let buttons =
            cx.new(|cx| TagButtonSettingsList::new(settings.clone(), i18n, WindowId(0), cx));
        (settings, buttons)
    });

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            b.add(
                "Bold".to_owned(),
                "\\b1".to_owned(),
                TagButtonType::AtCaret,
                String::new(),
                cx,
            )
            .expect("seed button");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        buttons.update(cx, |b, cx| {
            assert_eq!(
                b.replace_all(
                    vec![tag_button("Italic", "\\i1"), tag_button("Bad", "no-slash")],
                    cx,
                ),
                Err(TagButtonProblem::MissingBackslash)
            );
            let too_many: Vec<TagButton> = (0..=MAX_TAG_BUTTONS)
                .map(|i| tag_button(&format!("B{i}"), "\\b1"))
                .collect();
            assert_eq!(b.replace_all(too_many, cx), Err(TagButtonProblem::EmptyTag));
        });
    });
    cx.run_until_parked();

    cx.read(|cx| {
        let list = buttons.read(cx);
        assert_eq!(list.count(), 1);
        assert_eq!(list.button(0).expect("seed preserved").name, "Bold");
        assert_eq!(
            settings
                .read(cx)
                .integer(ids::EDITOR_TAG_BUTTONS, WindowId(0)),
            1
        );
    });
}
