#![forbid(unsafe_code)]

use gpui::{AppContext as _, TestAppContext};
use hikari_editor::TagButtonSettingsList;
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
