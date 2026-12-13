#![forbid(unsafe_code)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use gpui::{
    AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext,
    Window,
};
use hikari_document::{Selection, SubtitleFormat};
use hikari_settings::ids;
use hikari_tools_ui::{
    TranslatorConfirmChoice, TranslatorModeController, TranslatorModeOffConfirmView,
};

fn write_translation_file(dir: &Path, name: &str, tl_mode: bool) -> PathBuf {
    let path = dir.join(name);
    let mut body = String::new();
    body.push_str(if tl_mode {
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n[V4+ Styles]\n"
    } else {
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n"
    });
    body.push_str(
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
         Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
         Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,\
         10,10,10,1\n\
         Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,\
         10,10,10,1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\x0cD,Gate\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Tower\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,\n",
    );
    fs::write(&path, body).expect("write translation file");
    path
}

// parity: ShellTest::translatorModeSwitchesWithOneStepEach
#[gpui::test]
fn translator_mode_switches_with_one_step_each(cx: &mut TestAppContext) {
    let dir = common::temp_dir("translator-switch");
    let env = cx.update(|cx| common::setup_env(cx, dir.join("styles")));
    let controller = cx.new(|cx| TranslatorModeController::new(env.i18n.clone(), cx));
    let confirm = controller.read_with(cx, |c, _| c.confirm_view().clone());

    struct ConfirmHost(Entity<TranslatorModeOffConfirmView>);
    impl Render for ConfirmHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    let window = cx.add_window(|_window, _cx| ConfirmHost(confirm.clone()));
    let mut vcx = VisualTestContext::from_window(window.into(), cx);

    let initial_action = vcx.read(|cx| {
        let i18n = env.i18n.read(cx).runtime();
        controller.read(cx).action_state(i18n)
    });
    assert!(!initial_action.has_standalone_button);
    assert!(!initial_action.enabled);

    let path = write_translation_file(&dir, "e5-switch.ass", false);
    vcx.update(|_, cx| {
        controller.update(cx, |c, _| {
            c.open_file(&path).expect("open translation file");
        });
    });

    let action = vcx.read(|cx| {
        controller
            .read(cx)
            .action_state(env.i18n.read(cx).runtime())
    });
    assert!(action.enabled);
    assert!(!action.checked);
    let vis = vcx.read(|cx| controller.read(cx).editor_visibility());
    assert!(!vis.translation_text_visible);
    assert!(!vis.unconfirmed_visible);
    let steps = vcx.read(|cx| {
        controller
            .read(cx)
            .active_session()
            .expect("session")
            .history_size()
    });

    let triggered =
        vcx.update(|window, cx| controller.update(cx, |c, cx| c.trigger_action(Some(window), cx)));
    assert!(triggered);

    vcx.read(|cx| {
        let c = controller.read(cx);
        assert!(c.translation_mode());
        let session = c.active_session().expect("session");
        assert_eq!(session.history_size(), steps + 1);
        assert_eq!(
            session.history_steps().last().map(|h| h.name.clone()),
            Some(b"Turning on translator mode".to_vec())
        );
        assert_eq!(
            session.document().script_info(b"TLMode Style"),
            Some(b"TLmode".as_slice())
        );
        let action = c.action_state(env.i18n.read(cx).runtime());
        assert!(action.checked);
        let vis = c.editor_visibility();
        assert!(vis.translation_text_visible);
        assert!(vis.unconfirmed_visible);
        assert!(vis.moving_tags_visible);
    });

    vcx.update(|window, cx| {
        controller.update(cx, |c, cx| {
            assert!(c.trigger_action(Some(window), cx));
        });
    });

    vcx.read(|cx| {
        let dlg: &TranslatorModeOffConfirmView = confirm.read(cx);
        assert!(dlg.is_open());
        assert_eq!(dlg.prompt_text(cx), "Turn off Translation mode?");
        assert_eq!(dlg.default_choice(), TranslatorConfirmChoice::KeepOn);
        assert_eq!(dlg.focused_choice(), TranslatorConfirmChoice::KeepOn);
        assert!(
            controller
                .read(cx)
                .action_state(env.i18n.read(cx).runtime())
                .checked
        );
    });

    vcx.simulate_keystrokes("space");
    vcx.run_until_parked();

    vcx.read(|cx| {
        assert!(!confirm.read(cx).is_open());
        let c = controller.read(cx);
        assert!(c.translation_mode());
        assert_eq!(
            c.active_session().expect("session").history_size(),
            steps + 1
        );
    });

    vcx.update(|window, cx| {
        controller.update(cx, |c, cx| {
            assert!(c.trigger_action(Some(window), cx));
        });
    });
    assert!(vcx.read(|cx| confirm.read(cx).is_open()));
    vcx.update(|_, cx| {
        confirm.update(cx, |dlg, cx| dlg.accept(cx));
    });
    vcx.run_until_parked();

    vcx.read(|cx| {
        let c = controller.read(cx);
        assert!(!c.translation_mode());
        let session = c.active_session().expect("session");
        assert_eq!(session.history_size(), steps + 2);
        assert_eq!(
            session.history_steps().last().map(|h| h.name.clone()),
            Some(b"Turning off translator mode".to_vec())
        );
        assert!(!c.action_state(env.i18n.read(cx).runtime()).checked);
        assert!(!c.editor_visibility().translation_text_visible);
    });

    vcx.update(|_, cx| {
        controller.update(cx, |c, _| assert!(c.undo()));
    });
    vcx.read(|cx| {
        let c = controller.read(cx);
        assert!(c.translation_mode());
        assert!(c.action_state(env.i18n.read(cx).runtime()).checked);
    });

    vcx.update(|_, cx| {
        controller.update(cx, |c, _| assert!(c.undo()));
    });
    vcx.read(|cx| {
        let c = controller.read(cx);
        assert!(!c.translation_mode());
        assert!(!c.action_state(env.i18n.read(cx).runtime()).checked);
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: ShellTest::translatorModeIsForAssOnly
#[gpui::test]
fn translator_mode_is_for_ass_only(cx: &mut TestAppContext) {
    let dir = common::temp_dir("translator-ass-only");
    let env = cx.update(|cx| common::setup_env(cx, dir.join("styles")));
    let controller = cx.new(|cx| TranslatorModeController::new(env.i18n.clone(), cx));

    let srt_path = dir.join("e5.srt");
    fs::write(&srt_path, "1\n00:00:01,000 --> 00:00:02,000\nA\n\n").expect("write srt");

    cx.update(|cx| {
        controller.update(cx, |c, cx| {
            c.open_file(&srt_path).expect("open srt");
            assert!(!c.action_state(env.i18n.read(cx).runtime()).enabled);
            assert!(!c.turn_on_translation_mode());
        });
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: ShellTest::translatorModeNeedsScriptInfo
#[gpui::test]
fn translator_mode_needs_script_info(cx: &mut TestAppContext) {
    let dir = common::temp_dir("translator-script-info");
    let env = cx.update(|cx| common::setup_env(cx, dir.join("styles")));
    let controller = cx.new(|cx| TranslatorModeController::new(env.i18n.clone(), cx));

    let ass = dir.join("e5-sectionless.ass");
    let body = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,A\n";
    fs::write(&ass, body).expect("write sectionless ass");

    cx.update(|cx| {
        controller.update(cx, |c, cx| {
            c.open_file(&ass).expect("open sectionless ass");
            let i18n = env.i18n.read(cx).runtime();
            let action = c.action_state(i18n);
            assert!(action.enabled);
            assert!(c.translation_hint(i18n).is_empty());
            assert_eq!(
                action.help,
                "Shows and saves the original text and the translation of each line"
            );
            assert!(c.trigger_action(None, cx));
            assert!(c.translation_mode());
            assert!(c.action_state(env.i18n.read(cx).runtime()).checked);
        });
        controller.update(cx, |c, cx| {
            c.save_active(cx).expect("save sectionless ass");
        });
    });

    let mut bytes = fs::read(&ass).expect("read saved ass");
    let url = b"; https://hikarisub.org/\n";
    assert!(
        bytes.starts_with(b"[Script Info]\n; Script generated by HikariSub v"),
        "unexpected saved header: {}",
        String::from_utf8_lossy(&bytes)
    );
    let url_pos = bytes
        .windows(url.len())
        .position(|w| w == url)
        .expect("generator url comment");
    bytes.drain(14..(url_pos + url.len()));

    let mut expected = Vec::new();
    expected.extend_from_slice(
        b"[Script Info]\nTLMode: Yes\nActive Line: 0\n\n[Aegisub Project Garbage]\nActive Line: 0\n\n",
    );
    expected.extend_from_slice(body.as_bytes());
    expected.extend_from_slice(b"\n[Hikari]\nLayout=");
    assert_eq!(
        &bytes[..expected.len().min(bytes.len())],
        expected.as_slice(),
        "saved bytes mismatch:\n{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(
        bytes.iter().filter(|&&b| b == b'\n').count(),
        expected.iter().filter(|&&b| b == b'\n').count() + 1
    );
    assert!(bytes.ends_with(b"\n"));

    let plain = dir.join("e5-plain.txt");
    fs::write(&plain, "first line\nsecond line\n").expect("write plain text");

    cx.update(|cx| {
        controller.update(cx, |c, cx| {
            c.add_page();
            c.open_file(&plain).expect("open plain text");
            let session = c.active_session().expect("session");
            assert_eq!(session.document().parts().format, SubtitleFormat::PlainText);

            let i18n = env.i18n.read(cx).runtime();
            let action = c.action_state(i18n);
            assert!(!action.enabled);
            assert!(!c.translator_mode_available());
            assert!(!c.turn_on_translation_mode());

            let hint = c.translation_hint(i18n);
            assert_eq!(
                hint,
                "Translation needs an ASS file: plain text cannot store it."
            );
            assert_eq!(action.help, hint);
            assert!(!c.can_paste_translation());

            let paste = c.paste_translation_action(i18n);
            assert_eq!(paste.text, "Paste translation from a file\u{2026}");
            assert!(!paste.enabled);
            assert_eq!(paste.reason, hint);
            assert!(
                c.active_session()
                    .expect("session")
                    .document()
                    .script_info(b"TLMode")
                    .is_none()
            );
        });
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: ShellTest::translatorModeNeedsAFile
#[gpui::test]
fn translator_mode_needs_a_file(cx: &mut TestAppContext) {
    let dir = common::temp_dir("translator-needs-file");
    let env = cx.update(|cx| common::setup_env(cx, dir.join("styles")));
    let controller = cx.new(|cx| TranslatorModeController::new(env.i18n.clone(), cx));
    let ass_path = write_translation_file(&dir, "e5-file.ass", false);

    cx.update(|cx| {
        controller.update(cx, |c, cx| {
            c.add_page();
            let session = c.active_session().expect("session");
            assert_eq!(session.document().parts().format, SubtitleFormat::Ass);
            assert!(!c.translator_mode_available());
            assert!(!c.action_state(env.i18n.read(cx).runtime()).enabled);
            assert!(!c.turn_on_translation_mode());
            assert!(
                c.active_session()
                    .expect("session")
                    .document()
                    .script_info(b"TLMode")
                    .is_none()
            );

            c.open_file(&ass_path).expect("open ass file");
            assert!(c.action_state(env.i18n.read(cx).runtime()).enabled);
        });
    });

    let _ = fs::remove_dir_all(&dir);
}

// parity: ShellTest::hideOriginalOnVideoSavesTheOriginalsAsComments
#[gpui::test]
fn hide_original_on_video_saves_the_originals_as_comments(cx: &mut TestAppContext) {
    let dir = common::temp_dir("translator-hide-original");
    let env = cx.update(|cx| common::setup_env(cx, dir.join("styles")));
    let controller = cx.new(|cx| TranslatorModeController::new(env.i18n.clone(), cx));
    let path = write_translation_file(&dir, "e5-hide.ass", true);

    cx.update(|cx| {
        env.settings.update(cx, |s, cx| {
            s.set(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, true, cx)
                .expect("set hideOriginalOnVideo");
        });
        controller.update(cx, |c, _| {
            c.open_file(&path).expect("open tl file");
            let second_id = c
                .active_session()
                .expect("session")
                .document()
                .lines()
                .nth(1)
                .expect("second line")
                .id;
            c.active_session_mut()
                .expect("session")
                .set_selection(Selection::single(second_id));
            assert!(c.toggle_active_unconfirmed());
        });
        controller.update(cx, |c, cx| {
            c.save_active(cx).expect("save tl file");
        });
    });

    let bytes = fs::read(&path).expect("read saved file");
    let expected = b"Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,Gate\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n\
Comment: 0,0:00:03.00,0:00:04.00,O,,0,0,0,\\fD,Tower\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza\n\
Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n";
    assert!(
        bytes.windows(expected.len()).any(|w| w == expected),
        "expected hidden originals as comments, got:\n{}",
        String::from_utf8_lossy(&bytes)
    );

    let _ = fs::remove_dir_all(&dir);
}
