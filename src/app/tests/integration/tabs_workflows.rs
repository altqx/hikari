#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use hikari_i18n::I18n;
use hikari_panel_tabs::{
    CloseDecision, CloseReason, CloseReviewController, CloseReviewView, TabBarView,
    TabWorkspaceController,
};
use hikari_panel_workspace::FileSessionPopupsController;
use hikari_settings::{Defaults, MemoryStorage, Settings, WindowId};
use hikari_shell::{I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals};
use hikari_theme::BuiltinTheme;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-tabs-workflows-{}-{}-{}",
            std::process::id(),
            tag,
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_ass(path: &Path, text: &str) {
    let raw = format!(
        "[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
    );
    fs::write(path, raw).expect("write ass file");
}

fn install_tabs_globals(cx: &mut App) {
    install_shell_globals(cx);
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut entity = I18nEntity::bundled();
        entity.bind_settings(&settings, WindowId(0), cx);
        entity
    });
    cx.set_global(I18nHandle(i18n));
}

struct TabBarWorkflowHost {
    tab_bar: Entity<TabBarView>,
}

impl Render for TabBarWorkflowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.tab_bar.clone())
    }
}

struct CloseWorkflowHost {
    close_review: Entity<CloseReviewView>,
}

impl Render for CloseWorkflowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.close_review.clone())
    }
}

fn mount_tab_bar<'a>(
    cx: &'a mut TestAppContext,
    home: &Path,
) -> (&'a mut VisualTestContext, Entity<TabBarView>) {
    cx.update(install_tabs_globals);
    let mut tab_bar_slot: Option<Entity<TabBarView>> = None;
    let home = home.to_path_buf();
    let (_window, visual) = cx.add_window_view(|_window, cx| {
        let controller = TabWorkspaceController::new(
            home.clone(),
            Settings::new(MemoryStorage::default()),
            I18n::bundled(),
        );
        let tab_bar = cx.new(|cx| TabBarView::new(controller, BuiltinTheme::Dark, cx));
        tab_bar_slot = Some(tab_bar.clone());
        TabBarWorkflowHost { tab_bar }
    });
    let tab_bar = tab_bar_slot.expect("tab bar mounted");
    (visual, tab_bar)
}

fn mount_close_review(
    cx: &mut TestAppContext,
) -> (&mut VisualTestContext, Entity<CloseReviewView>) {
    cx.update(install_tabs_globals);
    let mut view_slot: Option<Entity<CloseReviewView>> = None;
    let (_window, visual) = cx.add_window_view(|_window, cx| {
        let controller = CloseReviewController::new(I18n::bundled());
        let close_review = cx.new(|cx| CloseReviewView::new(controller, BuiltinTheme::Dark, cx));
        view_slot = Some(close_review.clone());
        CloseWorkflowHost { close_review }
    });
    let close_review = view_slot.expect("close review mounted");
    (visual, close_review)
}

// parity: open_workflow
#[gpui::test]
fn open_workflow_reviews_unsaved_replacement_tracks_recent_and_reloads_disk_changes(
    cx: &mut TestAppContext,
) {
    let dir = TempDirGuard::new("open");
    let first = dir.path().join("first.ass");
    let second = dir.path().join("second.ass");
    write_ass(&first, "Gate");
    write_ass(&second, "Door");
    let first_before = fs::read(&first).expect("read first.ass");

    let (visual, tab_bar) = mount_tab_bar(cx, dir.path());

    let first_id = visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert!(view.controller_mut().open_file(&first));
            assert!(view.controller_mut().edit_tab_first_line(0, "Gate edited"));
            cx.notify();
            view.controller()
                .tab_document(0)
                .expect("first tab document id")
        })
    });
    visual.run_until_parked();

    let rows = visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            let rows = view.controller_mut().review_open(&second);
            cx.notify();
            rows
        })
    });
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, first_id);
    assert!(tab_bar.read_with(visual, |v, _| v.controller().close_review().opened));

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            view.controller_mut().cancel_close();
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(!tab_bar.read_with(visual, |v, _| v.controller().close_review().opened));
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("first.ass - ")
    );
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().active_first_line_text()),
        Some("Gate edited".to_owned())
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            let rows = view.controller_mut().review_open(&second);
            assert_eq!(rows.len(), 1);
            view.controller_mut().resolve_close(&[(first_id, false)]);
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("second.ass - ")
    );
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().active_first_line_text()),
        Some("Door".to_owned())
    );
    assert_eq!(fs::read(&first).expect("read first.ass"), first_before);

    let recent = tab_bar.read_with(visual, |v, _| {
        v.controller().recent_files().entries().to_vec()
    });
    assert_eq!(
        recent,
        vec![
            second.to_string_lossy().into_owned(),
            first.to_string_lossy().into_owned(),
        ]
    );

    let i18n = I18n::bundled();
    let mut popups = FileSessionPopupsController::new(dir.path().join("recovery"), 0);
    popups.open_file(&second).expect("open second.ass");
    assert_eq!(popups.first_line_text().as_deref(), Some("Door"));
    assert!(!popups.disk_change_bar(&i18n).visible);

    write_ass(&second, "Changed");
    assert!(popups.check_external_change());
    assert!(popups.disk_change_bar(&i18n).visible);
    assert!(popups.reload_target(&i18n));
    assert_eq!(popups.first_line_text().as_deref(), Some("Changed"));
    assert!(!popups.disk_change_bar(&i18n).visible);
}

// parity: tabs_workflow
#[gpui::test]
fn tabs_workflow_cycles_wraps_marks_dirty_reviews_close_and_opens_untitled(
    cx: &mut TestAppContext,
) {
    let dir = TempDirGuard::new("tabs");
    let one = dir.path().join("one.ass");
    let two = dir.path().join("two.ass");
    let three = dir.path().join("three.ass");
    write_ass(&one, "one.ass");
    write_ass(&two, "two.ass");
    write_ass(&three, "three.ass");
    let two_before = fs::read(&two).expect("read two.ass");

    let (visual, tab_bar) = mount_tab_bar(cx, dir.path());

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert!(view.controller_mut().open_file(&one));
            assert!(view.controller_mut().open_file(&two));
            assert!(view.controller_mut().open_file(&three));
            assert!(view.controller_mut().select_tab(0));
            cx.notify();
        });
    });
    visual.run_until_parked();

    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("one.ass")
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert_eq!(
                view.controller_mut()
                    .dispatch_shortcut("Ctrl-PgDn")
                    .as_deref(),
                Some("GLOBAL_NEXT_TAB")
            );
            cx.notify();
        });
    });
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("two.ass")
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            view.controller_mut().dispatch_shortcut("Ctrl-PgDn");
            view.controller_mut().dispatch_shortcut("Ctrl-PgDn");
            cx.notify();
        });
    });
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("one.ass")
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert_eq!(
                view.controller_mut()
                    .dispatch_shortcut("Ctrl-PgUp")
                    .as_deref(),
                Some("GLOBAL_PREVIOUS_TAB")
            );
            cx.notify();
        });
    });
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("three.ass")
    );

    let two_id = visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert!(view.controller_mut().select_tab(1));
            assert!(
                view.controller_mut()
                    .edit_tab_first_line(1, "two.ass edited")
            );
            cx.notify();
            view.controller().tab_document(1).expect("second tab id")
        })
    });
    visual.run_until_parked();
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("two.ass")
    );
    assert!(tab_bar.read_with(visual, |v, _| v.controller().is_tab_dirty(1)));
    assert_eq!(
        tab_bar.read_with(visual, |v, _| {
            v.controller()
                .session_of(1)
                .map(|session| session.history_cursor())
        }),
        Some(1)
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            view.controller_mut().open_tab_menu(Some(1));
            assert!(view.controller_mut().trigger_tab_menu("tabMenuClose"));
            cx.notify();
        });
    });
    assert!(tab_bar.read_with(visual, |v, _| v.controller().close_review().opened));
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().close_review().rows.len()),
        1
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            view.controller_mut().cancel_close();
            cx.notify();
        });
    });
    assert!(!tab_bar.read_with(visual, |v, _| v.controller().close_review().opened));
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("two.ass")
    );

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            view.controller_mut().open_tab_menu(Some(1));
            assert!(view.controller_mut().trigger_tab_menu("tabMenuClose"));
            view.controller_mut().resolve_close(&[(two_id, false)]);
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("three.ass")
    );
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().titles()),
        vec!["one.ass".to_owned(), "three.ass".to_owned()]
    );
    assert_eq!(fs::read(&two).expect("read two.ass"), two_before);

    visual.update(|_window, cx| {
        tab_bar.update(cx, |view, cx| {
            assert_eq!(
                view.controller_mut().dispatch_shortcut("Ctrl-T").as_deref(),
                Some("GLOBAL_ADD_PAGE")
            );
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(
        tab_bar
            .read_with(visual, |v, _| v.controller().window_title())
            .starts_with("Untitled")
    );
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().titles()),
        vec![
            "one.ass".to_owned(),
            "three.ass".to_owned(),
            "Untitled".to_owned(),
        ]
    );
    assert_eq!(
        tab_bar.read_with(visual, |v, _| v.controller().current_tab()),
        Some(2)
    );
}

// parity: close_workflow
#[gpui::test]
fn close_workflow_reviews_cancel_discard_and_save_on_window_quit(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("close");
    let first = dir.path().join("first.ass");
    let second = dir.path().join("second.ass");
    write_ass(&first, "Gate");
    write_ass(&second, "Door");
    let first_before = fs::read(&first).expect("read first.ass");

    let (visual, close_review) = mount_close_review(cx);

    let first_id = visual.update(|window, cx| {
        close_review.read(cx).focus_handle(cx).focus(window, cx);
        close_review.update(cx, |view, cx| {
            let id = view
                .controller_mut()
                .open_file(&first)
                .expect("open first.ass");
            assert!(view.controller_mut().edit_target_first_line("Gate edited"));
            cx.notify();
            id
        })
    });
    visual.run_until_parked();

    let rows = visual.update(|_window, cx| {
        close_review.update(cx, |view, cx| {
            let rows = view.controller_mut().review_close(CloseReason::Close);
            cx.notify();
            rows
        })
    });
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, first_id);

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(
        close_review.read_with(visual, |v, _| v.controller().editing_target()),
        Some(first_id)
    );
    assert!(!close_review.read_with(visual, |v, _| v.controller().closed_to_home()));

    visual.update(|_window, cx| {
        close_review.update(cx, |view, cx| {
            let rows = view.controller_mut().review_close(CloseReason::Close);
            assert_eq!(rows.len(), 1);
            view.controller_mut().resolve_close(&[CloseDecision {
                id: first_id,
                save: false,
                path: None,
            }]);
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(close_review.read_with(visual, |v, _| v.controller().closed_to_home()));
    assert_eq!(
        close_review.read_with(visual, |v, _| v.controller().editing_target()),
        None
    );
    assert_eq!(fs::read(&first).expect("read first.ass"), first_before);

    visual.update(|_window, cx| {
        close_review.update(cx, |view, cx| {
            assert!(view.controller_mut().open_file(&second).is_some());
            assert!(view.controller_mut().edit_target_first_line("Door saved"));
            view.controller_mut().request_window_close();
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(close_review.read_with(visual, |v, _| v.controller().single_question().visible));
    assert!(close_review.read_with(visual, |v, _| v.controller().window_visible()));
    assert!(!close_review.read_with(visual, |v, _| v.controller().quit_approved()));

    visual.update(|_window, cx| {
        close_review.update(cx, |view, cx| {
            view.controller_mut().answer_single_question("save");
            view.controller_mut().wait_for_writes();
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(!close_review.read_with(visual, |v, _| v.controller().window_visible()));
    assert!(close_review.read_with(visual, |v, _| v.controller().quit_approved()));

    let saved = fs::read_to_string(&second).expect("read saved second.ass");
    assert!(
        saved.contains(",,Door saved"),
        "expected saved second.ass to contain edited line, got:\n{saved}"
    );
}
