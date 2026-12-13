#![forbid(unsafe_code)]

use hikari_ai::ai_review::KeepFileResult;
use hikari_ai::api_host::{ApiHostRuntime, SafeDisk};
use hikari_ai::review_controller::ReviewLineState;
use hikari_api::registry::{Caller, errors};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, DocumentSession, LineId, Selection};
use hikari_hotkeys::is_ai_command;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const DOC_ID: DocumentId = DocumentId(1);
const EPISODE_ASS: &[u8] = concat!(
    "[Script Info]\n",
    "ScriptType: v4.00+\n",
    "PlayResX: 320\n",
    "PlayResY: 180\n\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second\n",
)
.as_bytes();

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-api-host-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Fixture {
    root: TempDir,
    project_root: PathBuf,
    host: ApiHostRuntime,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = TempDir::new(tag);
        let project_root = root.path().join("project");
        fs::create_dir_all(&project_root).expect("create project root");
        let session = DocumentSession::from_loaded(load_ass(EPISODE_ASS));
        let mut host = ApiHostRuntime::new(DOC_ID, session);
        host.allow_disk_root(root.path());
        host.set_project("Episode", &project_root);
        Self {
            root,
            project_root,
            host,
        }
    }

    fn test_caller(&self) -> Caller {
        Caller {
            id: String::from("test.ai"),
            label: String::from("Test AI"),
            all_documents: true,
            ..Caller::default()
        }
    }

    fn reviewed_ai(&self) -> Caller {
        Caller {
            id: String::from("ai"),
            label: String::from("AI"),
            reviewed: true,
            all_documents: true,
            ..Caller::default()
        }
    }

    fn project_ai(&self) -> Caller {
        Caller {
            id: String::from("ai"),
            label: String::from("AI"),
            reviewed: true,
            all_documents: true,
            project: self.project_root.to_string_lossy().into_owned(),
            ..Caller::default()
        }
    }

    fn line_ids(&self) -> Vec<LineId> {
        self.host
            .session(DOC_ID)
            .expect("session")
            .document()
            .lines()
            .map(|l| l.id)
            .collect()
    }

    fn text_at(&self, row: usize) -> String {
        let line = self
            .host
            .session(DOC_ID)
            .expect("session")
            .document()
            .lines()
            .nth(row)
            .expect("row");
        String::from_utf8(line.text.clone()).expect("utf8")
    }

    fn revision(&self) -> u64 {
        self.host.session(DOC_ID).expect("session").revision()
    }

    fn history_size(&self) -> usize {
        self.host.session(DOC_ID).expect("session").history_size()
    }

    fn last_step_name(&self) -> String {
        let session = self.host.session(DOC_ID).expect("session");
        let cursor = session.history_cursor();
        String::from_utf8(session.step_name(cursor).expect("step name").to_vec()).expect("utf8")
    }

    fn ai_writes(&mut self, line: LineId, text: &str) -> bool {
        let caller = self.reviewed_ai();
        let rev = self.revision();
        self.host
            .call(
                &caller,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "Tightened",
                    "edits": [{ "op": "set_line", "line": line.0, "fields": { "text": text } }]
                }),
            )
            .is_ok()
    }

    fn project_file(&self, rel: &str) -> PathBuf {
        self.project_root.join(rel)
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, bytes).expect("write file");
}

// parity: ApiHostTest::aWriteIsOneNamedUndoStepAndTheShellUndoesIt
#[test]
fn a_write_is_one_named_undo_step_and_the_shell_undoes_it() {
    let mut fx = Fixture::new("named-undo");
    let first = fx.line_ids()[0];
    let rev = fx.revision();
    let steps = fx.history_size();
    let caller = fx.test_caller();

    let edit = fx.host.call(
        &caller,
        "document.apply",
        json!({
            "revision": rev,
            "name": "Rename",
            "edits": [{ "op": "set_line", "line": first.0, "fields": { "text": "changed" } }]
        }),
    );
    assert!(edit.is_ok(), "{edit:?}");
    assert_eq!(fx.history_size(), steps + 1);
    assert_eq!(fx.last_step_name(), "Test AI: Rename");
    assert!(fx.host.heard_event("document.changed"));

    let undo = fx
        .host
        .call(&caller, "commands.list", json!({ "query": "GLOBAL_UNDO" }))
        .expect("commands.list");
    let cmd = &undo["commands"][0];
    assert_eq!(cmd["enabled"], Value::Bool(true));
    assert_eq!(cmd["keys"][0], Value::String(String::from("Ctrl-Z")));

    fx.host.clear_heard();
    assert!(
        fx.host
            .call(&caller, "commands.run", json!({ "command": "GLOBAL_UNDO" }))
            .is_ok()
    );
    assert_eq!(fx.text_at(0), "first");
    assert!(fx.host.heard_event("command.ran"));
    assert!(fx.host.heard_event("document.changed"));
}

// parity: ApiHostTest::anAiWriteWaitsInTheGridAndTheLineEditorUntilKept
#[test]
fn an_ai_write_waits_in_the_grid_and_the_line_editor_until_kept() {
    let mut fx = Fixture::new("ai-wait");
    let lines = fx.line_ids();
    let (first, second) = (lines[0], lines[1]);

    assert!(fx.ai_writes(first, "changed"));
    assert_eq!(fx.host.waiting(DOC_ID), 1);
    assert_eq!(
        fx.host.review_state(DOC_ID, first),
        ReviewLineState::Waiting
    );
    assert_eq!(fx.host.review_state(DOC_ID, second), ReviewLineState::None);
    let last_step = fx.history_size() - 1;
    assert!(
        fx.host
            .review()
            .is_ai_step(DOC_ID, fx.host.session(DOC_ID).unwrap(), last_step)
    );

    assert!(fx.host.move_active_line(DOC_ID, first));
    assert_eq!(fx.text_at(0), "changed");
    let current = fx
        .host
        .current_line_review(DOC_ID, first)
        .expect("current review");
    assert_eq!(current.caller, "AI");
    assert_eq!(current.name, "Tightened");
    assert_eq!(current.count, 1);
    assert!(current.before_html.contains("<s "));
    assert_eq!(
        fx.host.status_review_text(DOC_ID),
        "1 AI change(s) to review"
    );
    assert_eq!(fx.host.turns(DOC_ID).len(), 1);

    let steps = fx.history_size();
    fx.host.keep_line(DOC_ID, first);
    assert_eq!(fx.host.waiting(DOC_ID), 0);
    assert_eq!(fx.history_size(), steps);
    assert_eq!(fx.host.review_state(DOC_ID, first), ReviewLineState::None);
    assert!(fx.host.current_line_review(DOC_ID, first).is_none());
    assert_eq!(fx.text_at(0), "changed");
}

// parity: ApiHostTest::undoPutsTheLineBackAsOneStepAndAnEditSinceAsksFirst
#[test]
fn undo_puts_the_line_back_as_one_step_and_an_edit_since_asks_first() {
    let mut fx = Fixture::new("undo-line");
    let first = fx.line_ids()[0];
    assert!(fx.ai_writes(first, "changed"));
    assert!(fx.host.undo_line(DOC_ID, first, false).expect("undo line"));
    assert_eq!(fx.text_at(0), "first");
    assert_eq!(fx.last_step_name(), "Undo AI change to Line 1");
    assert_eq!(fx.host.waiting(DOC_ID), 0);

    assert!(fx.ai_writes(first, "again"));
    let rev = fx.revision();
    let caller = fx.test_caller();
    assert!(
        fx.host
            .call(
                &caller,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "Mine",
                    "edits": [{ "op": "set_line", "line": first.0, "fields": { "text": "mine" } }]
                }),
            )
            .is_ok()
    );
    assert_eq!(
        fx.host.review_state(DOC_ID, first),
        ReviewLineState::EditedSince
    );
    assert_eq!(
        fx.host.review().line_edited_since(
            DOC_ID,
            fx.host.session(DOC_ID).unwrap().document(),
            first
        ),
        1
    );
    assert!(
        !fx.host
            .undo_line(DOC_ID, first, false)
            .expect("refuse unforced undo")
    );
    assert_eq!(fx.text_at(0), "mine");
    assert!(fx.host.undo_line(DOC_ID, first, true).expect("forced undo"));
    assert_eq!(fx.text_at(0), "first");
}

// parity: ApiHostTest::undoOnAChangeRowWithALineEditedSinceAsksFirst
#[test]
fn undo_on_a_change_row_with_a_line_edited_since_asks_first() {
    let mut fx = Fixture::new("undo-change-row");
    let lines = fx.line_ids();
    let (first, second) = (lines[0], lines[1]);
    let ai = fx.reviewed_ai();
    let rev = fx.revision();
    assert!(
        fx.host
            .call(
                &ai,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "Tightened both",
                    "edits": [
                        { "op": "set_line", "line": first.0, "fields": { "text": "one" } },
                        { "op": "set_line", "line": second.0, "fields": { "text": "two" } }
                    ]
                }),
            )
            .is_ok()
    );

    let session = fx.host.session_mut(DOC_ID).unwrap();
    session.set_selection(Selection::single(first));
    assert!(session.edit_draft_text(first, b"mine".to_vec()));
    assert!(session.commit_draft());
    assert_eq!(fx.text_at(0), "mine");
    assert_eq!(
        fx.host.review_state(DOC_ID, first),
        ReviewLineState::EditedSince
    );
    assert_eq!(fx.host.waiting(DOC_ID), 2);

    let change_id = fx.host.turns(DOC_ID)[0].changes[0].change;
    let steps = fx.history_size();
    let prompt = fx
        .host
        .review()
        .change_edited_since_prompt(
            DOC_ID,
            fx.host.session(DOC_ID).unwrap().document(),
            change_id,
        )
        .expect("confirm prompt");
    assert_eq!(
        prompt,
        "You changed 1 line(s) after this change. Undo puts the whole change back as it was before the AI, which drops your edits."
    );
    assert!(
        !fx.host
            .undo_change(DOC_ID, change_id, false)
            .expect("unforced undo asks first")
    );
    assert_eq!(fx.text_at(0), "mine");
    assert_eq!(fx.text_at(1), "two");
    assert_eq!(fx.history_size(), steps);

    assert!(
        fx.host
            .undo_change(DOC_ID, change_id, true)
            .expect("forced undo")
    );
    assert_eq!(fx.text_at(0), "first");
    assert_eq!(fx.text_at(1), "second");
    assert_eq!(fx.history_size(), steps + 1);
    assert_eq!(fx.last_step_name(), "Undo AI: Tightened both");
    assert_eq!(fx.host.waiting(DOC_ID), 0);
}

// parity: ApiHostTest::restoringACheckpointUndoesTheTurnKeptChangesToo
#[test]
fn restoring_a_checkpoint_undoes_the_turn_kept_changes_too() {
    let mut fx = Fixture::new("checkpoint-doc");
    let lines = fx.line_ids();
    let (first, second) = (lines[0], lines[1]);
    assert!(fx.ai_writes(first, "one"));
    assert!(fx.ai_writes(second, "two"));

    let turn = fx.host.turns(DOC_ID)[0].turn;
    fx.host.keep_line(DOC_ID, first);

    let cp = fx.host.checkpoint(turn);
    assert_eq!(cp.documents.len(), 1);
    assert_eq!(cp.documents[0].lines, 2);
    let step_idx = fx.history_size() - 2;
    assert_eq!(
        fx.host
            .review()
            .turn_before(DOC_ID, fx.host.session(DOC_ID).unwrap(), step_idx),
        Some(turn)
    );

    let stayed = fx.host.restore(turn, false).expect("restore checkpoint");
    assert!(stayed.is_empty());
    assert_eq!(fx.text_at(0), "first");
    assert_eq!(fx.text_at(1), "second");
    assert_eq!(fx.last_step_name(), "Restore checkpoint before turn 1");
}

// parity: ApiHostTest::withAiOffTheReviewCommandsAndPanelAreGone
#[test]
fn with_ai_off_the_review_commands_and_panel_are_gone() {
    let mut fx = Fixture::new("ai-off");
    assert_eq!(
        fx.host.accel_of("GLOBAL_KEEP_AI_CHANGE"),
        "Ctrl-Shift-Enter"
    );
    assert!(fx.host.review_menu_shown());
    assert!(fx.host.built_in_docks().iter().any(|d| d == "Review"));

    fx.host.set_ai_off(true);
    assert!(!fx.host.review().on());
    assert!(fx.host.accel_of("GLOBAL_KEEP_AI_CHANGE").is_empty());
    for sym in fx.host.global_shortcut_symbols() {
        assert!(!is_ai_command(&sym), "{sym}");
    }
    for name in fx.host.hotkey_option_names() {
        assert!(!name.contains("AI change"), "{name}");
    }
    assert!(!fx.host.review_menu_shown());
    assert!(!fx.host.built_in_docks().iter().any(|d| d == "Review"));

    let first = fx.line_ids()[0];
    assert!(fx.ai_writes(first, "changed"));
    assert_eq!(fx.host.review_state(DOC_ID, first), ReviewLineState::None);

    fx.host.set_ai_off(false);
    assert_eq!(
        fx.host.accel_of("GLOBAL_KEEP_AI_CHANGE"),
        "Ctrl-Shift-Enter"
    );
    assert!(fx.host.review_menu_shown());
    assert_eq!(
        fx.host.review_state(DOC_ID, first),
        ReviewLineState::Waiting
    );
}

// parity: ApiHostTest::aStaleRevisionIsRefused
#[test]
fn a_stale_revision_is_refused() {
    let mut fx = Fixture::new("stale-rev");
    let rev = fx.revision();
    let caller = fx.test_caller();
    assert!(
        fx.host
            .call(
                &caller,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "One",
                    "edits": [{ "op": "set_info", "key": "Title", "value": "one" }]
                }),
            )
            .is_ok()
    );
    let err = fx
        .host
        .call(
            &caller,
            "document.apply",
            json!({
                "revision": rev,
                "name": "Two",
                "edits": [{ "op": "set_info", "key": "Title", "value": "two" }]
            }),
        )
        .expect_err("stale revision must fail");
    assert_eq!(err.code, errors::STALE_REVISION);
}

// parity: ApiHostTest::selectionMovesTheGridAndTheGridIsHeard
#[test]
fn selection_moves_the_grid_and_the_grid_is_heard() {
    let mut fx = Fixture::new("selection");
    let lines = fx.line_ids();
    let (first, second) = (lines[0], lines[1]);
    let caller = fx.test_caller();

    assert!(
        fx.host
            .call(&caller, "selection.set", json!({ "selected": [second.0] }))
            .is_ok()
    );
    assert_eq!(
        fx.host.session(DOC_ID).unwrap().selection().active,
        Some(second)
    );
    assert!(fx.host.heard_event("selection.changed"));

    fx.host.clear_heard();
    assert!(fx.host.move_active_line(DOC_ID, first));
    assert_eq!(
        fx.host.session(DOC_ID).unwrap().selection().active,
        Some(first)
    );
    assert!(fx.host.heard_event("selection.changed"));
}

// parity: ApiHostTest::panelsOpenAndCloseThroughTheShell
#[test]
fn panels_open_and_close_through_the_shell() {
    let mut fx = Fixture::new("panels");
    let caller = fx.test_caller();

    let listed = fx
        .host
        .call(&caller, "panels.list", json!({}))
        .expect("panels.list");
    assert!(
        listed["panels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["panel"] == "Grid")
    );

    assert!(
        fx.host
            .call(&caller, "panels.open", json!({ "panel": "Log" }))
            .is_ok()
    );
    assert!(fx.host.panel_open("Log"));
    assert!(fx.host.heard_event("panel.changed"));

    assert!(
        fx.host
            .call(&caller, "panels.close", json!({ "panel": "Log" }))
            .is_ok()
    );
    assert!(!fx.host.panel_open("Log"));

    let missing = fx
        .host
        .call(&caller, "panels.open", json!({ "panel": "Nowhere" }))
        .expect_err("unknown panel");
    assert_eq!(missing.code, errors::NOT_FOUND);
}

// parity: ApiHostTest::grantedFilesAreReadAndWrittenOnDisk
#[test]
fn granted_files_are_read_and_written_on_disk() {
    let mut fx = Fixture::new("granted-files");
    let path = fx.root.path().join("notes.txt");
    write_file(&path, b"before");
    let handle = fx.host.grant_file("test.ai", &path, true);
    assert_eq!(handle, "f1");
    let caller = fx.test_caller();

    let read = fx
        .host
        .call(&caller, "files.read", json!({ "file": "f1" }))
        .expect("files.read");
    assert_eq!(read["data"], Value::String(String::from("before")));

    assert!(
        fx.host
            .call(
                &caller,
                "files.write",
                json!({ "file": "f1", "data": "after" }),
            )
            .is_ok()
    );
    assert_eq!(fs::read(&path).unwrap(), b"after");
}

// parity: ApiHostTest::withoutMediaVideoAndAudioAreClosed
#[test]
fn without_media_video_and_audio_are_closed() {
    let mut fx = Fixture::new("no-media");
    let caller = fx.test_caller();
    let video = fx
        .host
        .call(&caller, "video.info", json!({}))
        .expect("video.info");
    assert_eq!(video, json!({ "open": false }));
    let audio = fx
        .host
        .call(&caller, "audio.info", json!({}))
        .expect("audio.info");
    assert_eq!(audio, json!({ "open": false }));
}

// parity: ApiHostTest::oneLineIsDrawnApartFromTheVideosSubtitles
#[test]
fn one_line_is_drawn_apart_from_the_videos_subtitles() {
    let mut fx = Fixture::new("one-line-draw");
    assert!(
        fx.host
            .open_dummy_video("?dummy:25.000000:250:320:180:47:163:254:")
    );
    let lines = fx.line_ids();
    let (first, second) = (lines[0], lines[1]);
    let caller = fx.test_caller();
    let rev = fx.revision();
    assert!(
        fx.host
            .call(
                &caller,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "Box",
                    "edits": [{
                        "op": "set_line",
                        "line": first.0,
                        "fields": { "text": "{\\pos(20,20)\\an7\\bord0\\shad0\\p1}m 0 0 l 60 0 60 40 0 40" }
                    }]
                }),
            )
            .is_ok()
    );
    let video_scripts = fx.host.video_subtitle_updates();

    let ink = fx
        .host
        .call(
            &caller,
            "video.ink_bounds",
            json!({ "frame": 0, "line": first.0 }),
        )
        .expect("ink_bounds");
    let bounds = &ink["bounds"];
    assert!(bounds.is_object());
    let x0 = bounds["x"].as_u64().unwrap() as usize;
    let y0 = bounds["y"].as_u64().unwrap() as usize;
    let x1 = x0 + bounds["width"].as_u64().unwrap() as usize;
    let y1 = y0 + bounds["height"].as_u64().unwrap() as usize;
    assert!(x1 <= 320 && y1 <= 180 && x1 - x0 > 4 && y1 - y0 > 4);

    let second_ink = fx
        .host
        .call(
            &caller,
            "video.ink_bounds",
            json!({ "frame": 0, "line": second.0 }),
        )
        .expect("second ink_bounds");
    assert!(second_ink["bounds"].is_null());

    let drawn_val = fx
        .host
        .call(
            &caller,
            "video.frame",
            json!({ "frame": 0, "line": first.0, "maxEdge": 4096 }),
        )
        .expect("drawn frame");
    let bare_val = fx
        .host
        .call(
            &caller,
            "video.frame",
            json!({ "frame": 0, "subtitles": false, "maxEdge": 4096 }),
        )
        .expect("bare frame");
    let drawn = hikari_base64::decode(drawn_val["data"].as_str().unwrap().as_bytes()).unwrap();
    let bare = hikari_base64::decode(bare_val["data"].as_str().unwrap().as_bytes()).unwrap();
    assert_eq!(drawn.len(), 320 * 180 * 4);
    assert_eq!(bare.len(), drawn.len());

    let mut inside = 0usize;
    for y in 0..180usize {
        for x in 0..320usize {
            let off = (y * 320 + x) * 4;
            let same = drawn[off..off + 4] == bare[off..off + 4];
            if x >= x0 && x < x1 && y >= y0 && y < y1 {
                if !same {
                    inside += 1;
                }
            } else {
                assert!(same, "unexpected change outside bounds at ({x},{y})");
            }
        }
    }
    assert!(inside > 0);

    let sampled = fx
        .host
        .call(
            &caller,
            "video.colours",
            json!({ "frame": 0, "points": [{ "x": 300, "y": 170 }] }),
        )
        .expect("video.colours");
    let off = (170 * 320 + 300) * 4;
    let expected = format!(
        "&H{:02X}{:02X}{:02X}&",
        bare[off],
        bare[off + 1],
        bare[off + 2]
    );
    assert_eq!(sampled["colours"][0]["colour"], Value::String(expected));
    assert_eq!(fx.host.video_subtitle_updates(), video_scripts);
}

// parity: ApiHostTest::aUserCommandIsHeard
#[test]
fn a_user_command_is_heard() {
    let mut fx = Fixture::new("user-command");
    assert!(fx.host.trigger_user_command("GLOBAL_ABOUT"));
    assert!(fx.host.heard_event("command.ran"));
}

// parity: ApiHostTest::anAiFileWriteWaitsInTheReviewPanelUntilKept
#[test]
fn an_ai_file_write_waits_in_the_review_panel_until_kept() {
    let mut fx = Fixture::new("staged-files");
    write_file(&fx.project_file("notes.txt"), b"one\ntwo\n");
    let ai = fx.project_ai();

    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "notes.txt", "data": "one\n2\n" }),
            )
            .is_ok()
    );
    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "plan/new.md", "data": "a\nb\n" }),
            )
            .is_ok()
    );

    assert_eq!(
        fs::read(fx.project_file("notes.txt")).unwrap(),
        b"one\ntwo\n"
    );
    assert!(!fx.project_file("plan/new.md").exists());
    assert_eq!(fx.host.waiting(DOC_ID), 2);
    assert_eq!(
        fx.host.review().waiting_files(),
        vec![String::from("notes.txt"), String::from("plan/new.md")]
    );

    let rows = fx.host.file_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].detail, "Changed, +1 \u{2212}1 lines");
    assert_eq!(rows[1].detail, "New file, 2 line(s)");
    assert!(rows[1].is_new);
    assert_eq!(
        fx.host.status_review_text(DOC_ID),
        "2 AI change(s) to review"
    );

    let diff = fx.host.review().file_diff(rows[0].file).expect("file diff");
    assert!(diff.text);
    assert_eq!(diff.shown.len(), 3);

    assert_eq!(fx.host.keep_file(rows[0].file, false), KeepFileResult::Kept);
    assert_eq!(fs::read(fx.project_file("notes.txt")).unwrap(), b"one\n2\n");
    assert!(fx.host.undo_file(rows[1].file));
    assert_eq!(fx.host.waiting(DOC_ID), 0);
    assert!(!fx.project_file("plan/new.md").exists());
    assert!(fx.host.file_rows().is_empty());
}

// parity: ApiHostTest::keepingAFileChangedOnDiskAsksFirst
#[test]
fn keeping_a_file_changed_on_disk_asks_first() {
    let mut fx = Fixture::new("file-conflict");
    write_file(&fx.project_file("notes.txt"), b"one\n");
    let ai = fx.project_ai();
    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "notes.txt", "data": "ai\n" }),
            )
            .is_ok()
    );
    write_file(&fx.project_file("notes.txt"), b"mine\n");

    let rows = fx.host.file_rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].changed_on_disk);
    assert_eq!(
        fx.host.keep_file(rows[0].file, false),
        KeepFileResult::ChangedOnDisk
    );
    assert_eq!(fs::read(fx.project_file("notes.txt")).unwrap(), b"mine\n");

    assert_eq!(fx.host.keep_file(rows[0].file, true), KeepFileResult::Kept);
    assert_eq!(fs::read(fx.project_file("notes.txt")).unwrap(), b"ai\n");
    assert_eq!(fx.host.waiting(DOC_ID), 0);
}

// parity: ApiHostTest::keepAllAndUndoAllIncludeFiles
#[test]
fn keep_all_and_undo_all_include_files() {
    let mut fx = Fixture::new("keep-undo-all");
    let first = fx.line_ids()[0];
    let ai = fx.project_ai();

    assert!(fx.ai_writes(first, "changed"));
    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "a.txt", "data": "a" }),
            )
            .is_ok()
    );
    assert_eq!(fx.host.waiting(DOC_ID), 2);
    assert!(fx.host.keep_all(DOC_ID, false).is_empty());
    assert_eq!(fx.host.waiting(DOC_ID), 0);
    assert_eq!(fs::read(fx.project_file("a.txt")).unwrap(), b"a");

    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "b.txt", "data": "b" }),
            )
            .is_ok()
    );
    assert_eq!(fx.host.waiting(DOC_ID), 1);
    assert!(fx.host.undo_all(DOC_ID, false).expect("undo all"));
    assert_eq!(fx.host.waiting(DOC_ID), 0);
    assert!(!fx.project_file("b.txt").exists());
}

// parity: ApiHostTest::restoringACheckpointPutsKeptFilesBackAndDropsStagedOnes
#[test]
fn restoring_a_checkpoint_puts_kept_files_back_and_drops_staged_ones() {
    let mut fx = Fixture::new("checkpoint-files");
    write_file(&fx.project_file("notes.txt"), b"before\n");
    let ai = fx.project_ai();
    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "notes.txt", "data": "kept\n" }),
            )
            .is_ok()
    );
    assert!(
        fx.host
            .call(
                &ai,
                "files.write",
                json!({ "folder": "project", "path": "staged.txt", "data": "s" }),
            )
            .is_ok()
    );
    let turn = fx.host.turns(DOC_ID)[0].turn;
    let first_file = fx.host.file_rows()[0].file;
    assert_eq!(fx.host.keep_file(first_file, false), KeepFileResult::Kept);
    assert_eq!(fs::read(fx.project_file("notes.txt")).unwrap(), b"kept\n");

    let cp = fx.host.checkpoint(turn);
    assert_eq!(cp.files.kept + cp.files.staged, 2);
    assert!(fx.host.restore(turn, false).expect("restore").is_empty());
    assert_eq!(fs::read(fx.project_file("notes.txt")).unwrap(), b"before\n");
    assert_eq!(fx.host.waiting(DOC_ID), 0);
    assert!(!fx.project_file("staged.txt").exists());
}

// parity: ApiHostTest::quittingWithStagedFilesAsksFirst
#[test]
fn quitting_with_staged_files_asks_first() {
    let mut fx = Fixture::new("quit-staged");
    let ai = fx.project_ai();
    for i in 0..12 {
        let name = format!("f{i:02}.txt");
        assert!(
            fx.host
                .call(
                    &ai,
                    "files.write",
                    json!({ "folder": "project", "path": name, "data": "x" }),
                )
                .is_ok()
        );
    }
    assert_eq!(fx.host.review().waiting_files().len(), 12);
    let prompt = fx
        .host
        .staged_files_quit_prompt()
        .expect("quit prompt for staged files");
    assert_eq!(prompt.text, "Keep the AI\u{2019}s file changes?");
    assert!(prompt.detail.starts_with("f00.txt\nf01.txt"));
    assert!(prompt.detail.ends_with("f09.txt\nand 2 more"));
    assert_eq!(prompt.choices, vec!["keep", "discard", "cancel"]);
    assert_eq!(fx.host.review().waiting_files().len(), 12);
    assert!(!fx.project_file("f00.txt").exists());
}

#[test]
fn current_line_review_escapes_html_and_safe_disk_refuses_traversal() {
    let mut fx = Fixture::new("safety");
    let first = fx.line_ids()[0];
    let caller = fx.test_caller();
    let rev = fx.revision();
    assert!(
        fx.host
            .call(
                &caller,
                "document.apply",
                json!({
                    "revision": rev,
                    "name": "SeedHtml",
                    "edits": [{ "op": "set_line", "line": first.0, "fields": { "text": "<b>a & b</b>" } }]
                }),
            )
            .is_ok()
    );
    assert!(fx.ai_writes(first, "clean"));
    let current = fx
        .host
        .current_line_review(DOC_ID, first)
        .expect("current review");
    assert!(current.before_html.contains("&lt;b&gt;a &amp; b&lt;/b&gt;"));
    assert!(!current.before_html.contains("<b>"));

    let mut disk = SafeDisk::new();
    assert!(disk.allow_root(&fx.project_root));
    let escaped = fx.project_root.join("..").join("escape.txt");
    assert!(!disk.write_atomic(&escaped.to_string_lossy(), b"nope"));
    let outside = fx.root.path().join("outside.txt");
    assert!(!disk.write_atomic(&outside.to_string_lossy(), b"nope"));
}
