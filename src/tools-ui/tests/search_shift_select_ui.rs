#![forbid(unsafe_code)]

mod common;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{WindowId, ids};
#[cfg(unix)]
use hikari_tools::find_replace::FindScope;
#[cfg(unix)]
use hikari_tools_ui::FindReplacePanelView;
use hikari_tools_ui::ScriptPropertiesDialogView;

const K_EPISODE: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
";

#[cfg(unix)]
#[gpui::test]
fn folder_find_skips_symlink_loops_and_symlink_files(cx: &mut TestAppContext) {
    let dir = temp_dir("find-symlink-loop");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).expect("sub dir");
    std::fs::write(
        dir.join("real.ass"),
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,needle\n",
    )
    .expect("real file");
    let outside = temp_dir("find-symlink-outside");
    let secret = outside.join("outside.ass");
    std::fs::write(&secret, "needle outside\n").expect("outside file");
    std::os::unix::fs::symlink(&dir, sub.join("loop")).expect("dir loop symlink");
    std::os::unix::fs::symlink(&secret, dir.join("linked.ass")).expect("file symlink");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(true, None, cx);
            p.set_find_text("needle", cx);
            p.set_replace_text("replaced", cx);
            p.set_scope(FindScope::Folder, cx);
            p.click_folder_arrow_and_type(&dir.to_string_lossy(), cx);
            p.click_filters_arrow_and_type("*.ass", cx);
            p.find_all(cx);
            let match_rows: Vec<_> = p.results().iter().filter(|r| !r.header).collect();
            assert_eq!(match_rows.len(), 1);
            p.replace_all(cx);
        });
    });
    assert_eq!(
        std::fs::read_to_string(&secret).expect("outside untouched"),
        "needle outside\n"
    );
}

// parity: LanguageTest::wrapStylesShowTheirTranslation
#[gpui::test]
fn wrap_styles_show_their_translation(cx: &mut TestAppContext) {
    let dir = temp_dir("wrap-styles-i18n");
    let cat_dir = dir.join("styles");
    let (settings, i18n, dialog) = cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        env.i18n.update(cx, |entity, cx| {
            entity.bind_settings(&env.settings, WindowId(0), cx);
        });
        open_ass_in_workspace(&env.workspace, &dir, "wrap.ass", K_EPISODE, cx);
        let dialog = cx.new(|cx| {
            let mut d =
                ScriptPropertiesDialogView::new(env.workspace.clone(), env.settings.clone(), cx);
            assert!(d.open_for_active_document(cx));
            d
        });
        assert_eq!(
            dialog.read(cx).wrap_style_label(1, cx).as_deref(),
            Some("1: End-of-line wrapping, only \\N breaks")
        );
        assert_eq!(
            dialog.read(cx).wrap_style_label(2, cx).as_deref(),
            Some("2: No wrapping, both \\n and \\N break")
        );
        (env.settings, env.i18n, dialog)
    });

    for (tag, expected_lang) in [
        ("pl", "pl"),
        ("ko_KR", "ko-KR"),
        ("th_TH", "th-TH"),
        ("ta", "ta"),
    ] {
        cx.update(|cx| {
            settings.update(cx, |s, cx| {
                s.set(ids::PROGRAM_LANGUAGE, tag, cx).expect("set language");
            });
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(i18n.read(cx).language(), expected_lang);
            let mut expected_i18n = I18n::bundled();
            assert!(expected_i18n.set_language(tag));
            let mut one_args = FluentArgs::new();
            one_args.set("arg1", FluentValue::from("\\N"));
            let mut two_args = FluentArgs::new();
            two_args.set("arg1", FluentValue::from("\\n"));
            two_args.set("arg2", FluentValue::from("\\N"));
            let expected_one =
                expected_i18n.format("script-properties-1-end-of-line-wrapping", &one_args);
            let expected_two =
                expected_i18n.format("script-properties-2-no-wrapping-both-and", &two_args);
            assert!(!expected_one.is_empty() && !expected_two.is_empty());
            assert_eq!(
                dialog.read(cx).wrap_style_label(1, cx).as_deref(),
                Some(expected_one.as_str())
            );
            assert_eq!(
                dialog.read(cx).wrap_style_label(2, cx).as_deref(),
                Some(expected_two.as_str())
            );
        });
    }

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::PROGRAM_LANGUAGE, "en", cx)
                .expect("reset language");
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            dialog.read(cx).wrap_style_label(1, cx).as_deref(),
            Some("1: End-of-line wrapping, only \\N breaks")
        );
        assert_eq!(
            dialog.read(cx).wrap_style_label(2, cx).as_deref(),
            Some("2: No wrapping, both \\n and \\N break")
        );
    });
}
