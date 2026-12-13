#![cfg(unix)]
#![forbid(unsafe_code)]

mod common;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_tools::find_replace::FindScope;
use hikari_tools_ui::FindReplacePanelView;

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
