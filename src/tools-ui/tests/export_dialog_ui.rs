#![cfg(unix)]
#![forbid(unsafe_code)]

mod common;

use std::fs;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_tools_ui::{ExportDialogView, ExportQuestionKind};

const K_SUBTITLES: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}first{\\i0}
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\clip(0,0,10,10)}second
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fad(100,100)\\frz10}third
";

#[cfg(unix)]
#[gpui::test]
fn export_refuses_to_overwrite_a_symlink(cx: &mut TestAppContext) {
    let dir = temp_dir("export-symlink");
    let target = dir.join("secret.txt");
    fs::write(&target, "untouched").expect("write target");
    let link = dir.join("out.srt");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", link.to_string_lossy(), cx);
            assert!(!d.run_export(cx));
            assert_eq!(
                d.question().map(|q| q.kind),
                Some(ExportQuestionKind::ReplaceExisting)
            );
            d.answer_question("replace", cx);
            assert!(d.write_failed());
        });
    });
    assert_eq!(
        fs::read_to_string(&target).expect("read target"),
        "untouched"
    );
}
