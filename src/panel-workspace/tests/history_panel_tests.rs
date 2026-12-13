#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use gpui::AppContext as _;
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, Selection, SubtitleDocument};
use hikari_i18n::I18n;
use hikari_panel_workspace::{
    HistoryFocusTarget, HistoryKey, HistoryPanelController, HistoryPanelView,
    history_touched_label_colour, resolved_history_theme,
};
use hikari_subtitle::{DocumentTime, LineId, SharedLine};
use hikari_test_support::{run_headless_no_gpu, viewport};
use hikari_theme::BuiltinTheme;

fn session_of(text: &str) -> DocumentSession {
    let doc = SubtitleDocument::new(load_ass(text.as_bytes()).document);
    let mut session = DocumentSession::new(doc, false);
    let first = session.document().lines().next().map(|l| l.id);
    if let Some(first) = first {
        session.set_selection(Selection {
            active: Some(first),
            selected: BTreeSet::from([first]),
            anchor: Some(first),
            extent: None,
        });
    }
    session
}

fn active_text(session: &DocumentSession) -> String {
    let active = session.selection().active.expect("active line");
    let line = session.document().line(active).expect("line exists");
    String::from_utf8_lossy(&line.text).into_owned()
}

fn append_to_active(session: &mut DocumentSession, name: &[u8], suffix: &str) {
    let active = session.selection().active.expect("active line");
    let rev = session.revision();
    let suffix_bytes = suffix.as_bytes().to_vec();
    session
        .run(Command::new(
            name,
            rev,
            BTreeSet::from([active]),
            false,
            move |doc| {
                let Some(existing) = doc.line(active) else {
                    return false;
                };
                let mut updated = (**existing).clone();
                updated.text.extend_from_slice(&suffix_bytes);
                updated.edited = true;
                doc.replace_line(SharedLine::new(updated))
            },
        ))
        .expect("append text");
}

// parity: ShellTest::historyPanelJumpsBetweenSteps
#[test]
fn history_panel_jumps_between_steps() {
    let ass = "\
[Events]
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second
";
    let mut ctrl = HistoryPanelController::new(I18n::bundled());
    let history_tab = ctrl.open_tab("history.ass", session_of(ass));

    {
        let session = ctrl.active_session_mut().expect("active session");
        assert_eq!(active_text(session), "first");
        append_to_active(session, b"Edit Line", "1");
        let snap = session.prepare_save().expect("prepare save");
        session.mark_saved(snap.content);
        append_to_active(session, b"Edit Line", "2");
    }

    let rows = ctrl.rows();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].display_label, "Edit Line, active line 1");
    assert_eq!(ctrl.history_cursor(), 2);
    assert!(ctrl.can_undo_to_last_save());

    assert!(!ctrl.panel_visible());
    ctrl.handle_key(HistoryKey::CtrlShiftH);
    assert!(ctrl.panel_visible());
    assert_eq!(ctrl.selected_index(), 2);
    assert_eq!(ctrl.panel_title(), "History");
    assert_eq!(
        ctrl.step_count_text(),
        "3 steps. Steps after the current one can be redone."
    );
    assert_eq!(ctrl.focus(), HistoryFocusTarget::HistoryList);
    assert!(!ctrl.can_go());

    ctrl.handle_key(HistoryKey::Return);
    assert_eq!(ctrl.history_cursor(), 2);

    ctrl.handle_key(HistoryKey::Up);
    ctrl.handle_key(HistoryKey::Up);
    assert_eq!(ctrl.selected_index(), 0);
    assert!(ctrl.can_go());

    ctrl.handle_key(HistoryKey::Return);
    assert_eq!(
        active_text(ctrl.active_session().expect("session")),
        "first"
    );
    assert!(ctrl.panel_visible());
    assert_eq!(ctrl.history_cursor(), 0);

    ctrl.set_selected_index(2);
    assert!(ctrl.click_go());
    assert_eq!(
        active_text(ctrl.active_session().expect("session")),
        "first12"
    );

    ctrl.set_selected_index(0);
    assert!(ctrl.click_go());
    assert_eq!(
        active_text(ctrl.active_session().expect("session")),
        "first"
    );
    assert!(ctrl.panel_visible());
    assert!(ctrl.document_label().contains("history.ass"));

    ctrl.set_selected_index(2);
    let other_ass = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n";
    let _other_tab = ctrl.open_tab("history-other.ass", session_of(other_ass));
    assert!(ctrl.document_label().contains("history-other.ass"));
    assert_eq!(ctrl.selected_index(), ctrl.history_cursor());

    assert!(ctrl.select_tab(history_tab));
    assert!(ctrl.document_label().contains("history.ass"));
    assert_eq!(ctrl.history_cursor(), 0);

    ctrl.set_focus(HistoryFocusTarget::HistoryPanel);
    ctrl.handle_key(HistoryKey::Escape);
    assert_eq!(ctrl.focus(), HistoryFocusTarget::Grid);

    assert!(ctrl.undo_to_last_save());
    assert_eq!(
        active_text(ctrl.active_session().expect("session")),
        "first1"
    );
    assert!(!ctrl.dirty());
    assert!(!ctrl.can_undo_to_last_save());

    assert!(ctrl.redo());
    assert_eq!(
        active_text(ctrl.active_session().expect("session")),
        "first12"
    );
}

// parity: ShellTest::historyRowsSayWhatEachStepTouched
#[test]
fn history_rows_say_what_each_step_touched() {
    let mut ass = String::from("[Events]\n");
    for i in 1..=50 {
        ass.push_str(&format!(
            "Dialogue: 0,0:00:{:02}.00,0:00:{:02}.00,Default,,0,0,0,,line {i}\n",
            i % 59,
            (i % 59) + 1
        ));
    }
    let mut ctrl = HistoryPanelController::new(I18n::bundled());
    ctrl.open_tab("fifty.ass", session_of(&ass));

    {
        let session = ctrl.active_session_mut().expect("active session");
        let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let line46 = ids[45];
        let rev = session.revision();
        session
            .run(Command::new(
                b"Set text",
                rev,
                BTreeSet::from([line46]),
                false,
                move |doc| {
                    let Some(existing) = doc.line(line46) else {
                        return false;
                    };
                    let mut updated = (**existing).clone();
                    updated.text = b"edited 46".to_vec();
                    updated.edited = true;
                    doc.replace_line(SharedLine::new(updated))
                },
            ))
            .expect("edit line 46");

        let first_six: Vec<LineId> = ids[0..6].to_vec();
        let touches: BTreeSet<LineId> = first_six.iter().copied().collect();
        let rev2 = session.revision();
        session
            .run(Command::new(
                b"Shift times",
                rev2,
                touches,
                false,
                move |doc| {
                    let mut changed = false;
                    for id in first_six {
                        let Some(existing) = doc.line(id) else {
                            continue;
                        };
                        let mut updated = (**existing).clone();
                        updated.start.value = DocumentTime::from_microseconds(
                            updated.start.value.microseconds() + 1_000_000,
                        );
                        updated.end.value = DocumentTime::from_microseconds(
                            updated.end.value.microseconds() + 1_000_000,
                        );
                        updated.edited = true;
                        changed |= doc.replace_line(SharedLine::new(updated));
                    }
                    changed
                },
            ))
            .expect("shift first six");
    }

    ctrl.show_history();
    assert!(ctrl.panel_visible());

    let steps = ctrl.rows();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0].touched, "");
    assert_eq!(steps[1].name, "Set text");
    assert_eq!(steps[1].touched, "line 46");
    assert_eq!(steps[2].name, "Shift times");
    assert_eq!(steps[2].touched, "6 lines");

    let expected = vec!["6 lines".to_owned(), "line 46".to_owned()];
    assert_eq!(ctrl.shown_touched_labels(), expected);

    for theme_id in BuiltinTheme::ALL {
        ctrl.set_theme(theme_id);
        let resolved = resolved_history_theme(theme_id);
        let fg = history_touched_label_colour(&resolved, true);
        let ratio = fg.contrast_ratio(resolved.roles.select());
        assert!(
            ratio >= 4.5,
            "theme {} contrast ratio {:.2}:1 < 4.5:1",
            theme_id.id(),
            ratio
        );
    }

    assert!(ctrl.undo());
    assert_eq!(ctrl.history_cursor(), 1);
    assert_eq!(ctrl.shown_touched_labels(), expected);

    assert!(ctrl.redo());
    assert_eq!(ctrl.history_cursor(), 2);
    assert_eq!(ctrl.shown_touched_labels(), expected);
}

#[test]
fn history_panel_view_renders_headless() {
    let mut ctrl = HistoryPanelController::new(I18n::bundled());
    let ass = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n";
    ctrl.open_tab("history.ass", session_of(ass));
    append_to_active(
        ctrl.active_session_mut().expect("session"),
        b"Edit Line",
        "1",
    );
    ctrl.show_history();

    run_headless_no_gpu(move |session| async move {
        let _window = session
            .open_window(viewport(420, 320), move |_window, cx| {
                cx.new(|cx| HistoryPanelView::new(ctrl, cx))
            })
            .await?;
        Ok(())
    })
    .expect("headless history panel render");
}
