use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::AppContext as _;
use hikari_i18n::I18n;
use hikari_panel_explorer::{
    QuickOpenController, QuickOpenKey, QuickOpenOutcome, QuickOpenPopupView, QuickOpenShortcut,
    QuickOpenTabDocument, parse_time_or_frame,
};
use hikari_settings::{MemoryStorage, Settings, ids};
use hikari_shell::Keymap;
use hikari_subtitle::LineId;
use hikari_theme::BuiltinTheme;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-panel-quick-open-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_all(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, bytes).expect("write fixture");
}

fn ass(lines: &[&str]) -> Vec<u8> {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
         Style: Sign,Georgia,36,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\
         \n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for (second, text) in lines.iter().enumerate() {
        out.push_str(&format!(
            "Dialogue: 0,0:00:0{second}.00,0:00:0{}.00,Default,,0,0,0,,{text}\n",
            second + 1
        ));
    }
    out.into_bytes()
}

fn make_controller() -> QuickOpenController {
    let settings = Settings::new(MemoryStorage::default());
    let keymap = Keymap::with_defaults();
    QuickOpenController::new(settings, I18n::bundled(), &keymap)
}

fn open_doc(ctrl: &mut QuickOpenController, lines: &[&str]) {
    let bytes = ass(lines);
    ctrl.set_document(Some(QuickOpenTabDocument::from_ass_bytes(&bytes)));
}

// parity: QuickOpenTests::ctrlShiftPOpensThePaletteAndEnterRunsTheCommand
#[test]
fn ctrl_shift_p_opens_the_palette_and_enter_runs_the_command() {
    let mut ctrl = make_controller();
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::CommandPalette));
    assert!(ctrl.visible());
    assert_eq!(ctrl.text(), ">");
    assert_eq!(ctrl.accessible_name(), "Command palette");
    assert!(ctrl.model().count() > 100);

    ctrl.type_text("clear command");
    assert_eq!(
        ctrl.model().current_id(),
        Some("GLOBAL_CLEAR_COMMAND_HISTORY")
    );
    let _ = ctrl
        .settings_mut()
        .set(ids::RECENT_COMMANDS, vec!["GLOBAL_UNDO".to_owned()]);

    let outcome = ctrl.handle_key(QuickOpenKey::Enter);
    assert_eq!(
        outcome,
        QuickOpenOutcome::ExecutedCommand("GLOBAL_CLEAR_COMMAND_HISTORY".to_owned())
    );
    assert!(!ctrl.visible());
    assert!(ctrl.settings().list(ids::RECENT_COMMANDS).is_empty());
}

// parity: QuickOpenTests::recentlyUsedCommandsComeFirstAndShowTheirMenuPathAndKey
#[test]
fn recently_used_commands_come_first_and_show_their_menu_path_and_key() {
    let mut ctrl = make_controller();
    let _ = ctrl.settings_mut().set(
        ids::RECENT_COMMANDS,
        vec!["GLOBAL_SAVE_SUBS".to_owned(), "GLOBAL_UNDO".to_owned()],
    );

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::CommandPalette));
    assert!(ctrl.visible());
    let rows = ctrl.labels();
    assert_eq!(&rows[0..3], &["Recently used", "Save", "Undo"]);
    assert_eq!(rows[3], "All commands");

    let save = ctrl.model().item_at(1).expect("save row");
    assert_eq!(save.description, "File");
    assert_eq!(save.shortcut, "Ctrl+S");

    let _ = ctrl.handle_key(QuickOpenKey::Escape);
    assert!(!ctrl.visible());
}

// parity: QuickOpenTests::typingAPrefixSwitchesAndBackspaceOnItGoesBackToFiles
#[test]
fn typing_a_prefix_switches_and_backspace_on_it_goes_back_to_files() {
    let mut ctrl = make_controller();
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    assert_eq!(ctrl.text(), "");
    assert_eq!(ctrl.accessible_name(), "Quick Open");

    ctrl.type_text(">");
    assert_eq!(ctrl.accessible_name(), "Command palette");
    let _ = ctrl.handle_key(QuickOpenKey::Backspace);
    assert_eq!(ctrl.accessible_name(), "Quick Open");

    ctrl.type_text("view ");
    assert!(ctrl.labels().contains(&"Panels".to_owned()));
    let _ = ctrl.handle_key(QuickOpenKey::Backspace);
    assert_eq!(ctrl.text(), "");

    ctrl.type_text("abc");
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::CommandPalette));
    assert_eq!(ctrl.text(), ">abc");
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert_eq!(ctrl.text(), "abc");

    let _ = ctrl.handle_key(QuickOpenKey::Escape);
    assert!(!ctrl.visible());
}

// parity: QuickOpenTests::quickOpenFindsAProjectFileAndOpensIt
#[test]
fn quick_open_finds_a_project_file_and_opens_it() {
    let dir = TempDir::new("project-file");
    let project = dir.file("project");
    write_all(&project.join("ep01.ass"), &ass(&["one"]));
    write_all(&project.join("signs/sprite-fright.ass"), &ass(&["two"]));
    write_all(&project.join("notes.md"), b"x");

    let mut ctrl = make_controller();
    assert!(ctrl.open_project_folder(&project));

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    let labels = ctrl.labels();
    assert!(labels.contains(&"sprite-fright.ass".to_owned()));
    assert!(labels.contains(&"Project files".to_owned()));
    assert!(!labels.contains(&"notes.md".to_owned()));

    ctrl.type_text("spfr");
    assert_eq!(ctrl.model().count(), 1);
    assert_eq!(
        ctrl.model()
            .current_item()
            .expect("matched file")
            .description,
        "signs"
    );

    let _ = ctrl.handle_key(QuickOpenKey::Enter);
    assert!(!ctrl.visible());
    let opened = project.join("signs/sprite-fright.ass");
    assert!(ctrl.tab_of_file(&opened).is_some());
}

// parity: QuickOpenTests::colonGoesToALineByNumber
#[test]
fn colon_goes_to_a_line_by_number() {
    let mut ctrl = make_controller();
    open_doc(&mut ctrl, &["first", "second", "third"]);

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    ctrl.type_text(":");
    assert_eq!(ctrl.foot(), "Type a line number, 1 to 3.");

    ctrl.type_text("9");
    assert_eq!(
        ctrl.empty_text(),
        "Not a line: 9. This document has 3 lines."
    );

    let _ = ctrl.handle_key(QuickOpenKey::Backspace);
    ctrl.type_text("2");
    assert_eq!(ctrl.model().count(), 1);
    assert!(
        ctrl.model()
            .item_at(0)
            .expect("line 2 item")
            .description
            .ends_with("second")
    );

    let _ = ctrl.handle_key(QuickOpenKey::Enter);
    assert!(!ctrl.visible());
    assert_eq!(
        ctrl.document().and_then(|d| d.active_row_one_based()),
        Some(2)
    );
}

// parity: QuickOpenTests::atWithoutVideoSelectsTheLineShownAtATimeAndRefusesFrames
#[test]
fn at_without_video_selects_the_line_shown_at_a_time_and_refuses_frames() {
    let mut ctrl = make_controller();
    open_doc(&mut ctrl, &["first", "second", "third"]);

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    ctrl.type_text("@3:99");
    assert_eq!(
        ctrl.empty_text(),
        "Not a time or frame: 3:99. Try 3:40 or a frame number."
    );

    for _ in 0..4 {
        let _ = ctrl.handle_key(QuickOpenKey::Backspace);
    }
    ctrl.type_text("120");
    assert_eq!(ctrl.empty_text(), "Frames need a video.");

    for _ in 0..3 {
        let _ = ctrl.handle_key(QuickOpenKey::Backspace);
    }
    ctrl.type_text("0:01.5");
    assert_eq!(ctrl.model().count(), 1);

    let _ = ctrl.handle_key(QuickOpenKey::Enter);
    assert!(!ctrl.visible());
    assert_eq!(
        ctrl.document().and_then(|d| d.active_row_one_based()),
        Some(2)
    );
}

// parity: QuickOpenTests::hashListsStylesAndNeedsASelectionToApply
#[test]
fn hash_lists_styles_and_needs_a_selection_to_apply() {
    let mut ctrl = make_controller();
    open_doc(&mut ctrl, &["first", "second"]);
    ctrl.document_mut()
        .expect("document")
        .set_selection(std::iter::empty::<LineId>());

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    ctrl.type_text("#sig");
    assert_eq!(ctrl.model().count(), 1);
    let sign = ctrl.model().current_item().expect("sign style");
    assert_eq!(sign.description, "Georgia 36");
    assert_eq!(sign.disabled, "Needs a selection");

    let _ = ctrl.handle_key(QuickOpenKey::Enter);
    assert!(ctrl.visible());
    let _ = ctrl.handle_key(QuickOpenKey::Escape);
    assert!(!ctrl.visible());
}

// parity: QuickOpenTests::escapeCancelsAndAPressOutsideCloses
#[test]
fn escape_cancels_and_a_press_outside_closes() {
    let mut ctrl = make_controller();
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    let _ = ctrl.handle_key(QuickOpenKey::Escape);
    assert!(!ctrl.visible());

    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    assert!(ctrl.press_at(600.0, 780.0));
    assert!(!ctrl.visible());
}

// parity: QuickOpenTests::helpListsThePrefixesAndChoosingOneTypesIt
#[test]
fn help_lists_the_prefixes_and_choosing_one_types_it() {
    let mut ctrl = make_controller();
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::QuickOpen));
    assert!(ctrl.visible());
    ctrl.type_text("?");
    assert_eq!(ctrl.labels(), vec![">", ":", "@", "#", "view", "?"]);

    let _ = ctrl.handle_key(QuickOpenKey::Down);
    let _ = ctrl.handle_key(QuickOpenKey::Enter);
    assert_eq!(ctrl.text(), ":");
    assert!(ctrl.visible());

    let _ = ctrl.handle_key(QuickOpenKey::Escape);
    assert!(!ctrl.visible());
}

#[test]
fn headless_quick_open_popup_view_renders_cleanly() {
    let mut ctrl = make_controller();
    let _ = ctrl.handle_key(QuickOpenKey::Shortcut(QuickOpenShortcut::CommandPalette));

    hikari_test_support::run_headless(|session| async move {
        let win = session
            .open_window(hikari_test_support::viewport(1200, 800), move |_w, cx| {
                cx.new(|cx| QuickOpenPopupView::new(ctrl, BuiltinTheme::Dark, cx))
            })
            .await
            .expect("open quick open window");
        let frame = session
            .capture_frame(win)
            .expect("capture quick open frame");
        assert!(frame.width > 0 && frame.height > 0);
        Ok(())
    })
    .expect("headless quick open render");
}

#[test]
fn parse_time_or_frame_rejects_overflowing_hours() {
    assert!(parse_time_or_frame("99999999999999999:00:00").is_none());
    assert!(parse_time_or_frame("9223372036854775807:59:59.999").is_none());
}
