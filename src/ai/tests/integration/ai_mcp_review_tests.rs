#![forbid(unsafe_code)]

use hikari_ai::mcp_server::{McpBridgeClient, McpEndpoint, McpServer, new_mcp_token};
use hikari_ai::review_controller::ReviewController;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentId, DocumentSession, LineId, SharedLine, SubtitleDocument};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const DOC_ID: DocumentId = DocumentId(1);
const EPISODE_ASS: &[u8] = concat!(
    "[Script Info]\n",
    "ScriptType: v4.00+\n\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\n",
)
.as_bytes();

static HARNESS_COUNTER: AtomicU64 = AtomicU64::new(0);

struct LiveReviewApi {
    session: Mutex<DocumentSession>,
    review: Arc<ReviewController>,
}

impl LiveReviewApi {
    fn new(review: Arc<ReviewController>) -> Self {
        Self {
            session: Mutex::new(DocumentSession::from_loaded(load_ass(EPISODE_ASS))),
            review,
        }
    }
}

impl AiApiHost for LiveReviewApi {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        if method != "document.apply" {
            return Err(ApiError::new(
                api_errors::NOT_FOUND,
                format!("unsupported test method {method}"),
            ));
        }
        let revision = params
            .get("revision")
            .and_then(Value::as_u64)
            .ok_or_else(|| ApiError::new(api_errors::INVALID_PARAMS, "missing revision"))?;
        let name = params.get("name").and_then(Value::as_str).unwrap_or("Edit");
        let edits = params
            .get("edits")
            .and_then(Value::as_array)
            .ok_or_else(|| ApiError::new(api_errors::INVALID_PARAMS, "missing edits"))?;

        let mut parsed_edits: Vec<(LineId, Vec<u8>)> = Vec::with_capacity(edits.len());
        for edit in edits {
            let op = edit.get("op").and_then(Value::as_str).unwrap_or("");
            if op != "set_line" {
                return Err(ApiError::new(api_errors::INVALID_PARAMS, "unsupported op"));
            }
            let line_id = edit
                .get("line")
                .and_then(Value::as_u64)
                .ok_or_else(|| ApiError::new(api_errors::INVALID_PARAMS, "missing line"))?;
            let text = edit
                .get("fields")
                .and_then(|f| f.get("text"))
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::new(api_errors::INVALID_PARAMS, "missing text"))?;
            parsed_edits.push((LineId(line_id), text.as_bytes().to_vec()));
        }

        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let before = session.document().clone();
        let previous = session.content_id();
        let command_label = if caller.reviewed && !caller.label.is_empty() {
            format!("{}: {name}", caller.label)
        } else {
            name.to_owned()
        };
        let command = Command::new(
            command_label.into_bytes(),
            revision,
            BTreeSet::new(),
            false,
            move |doc: &mut SubtitleDocument| {
                let mut changed = false;
                for (line_id, text) in &parsed_edits {
                    if let Some(existing) = doc.line(*line_id) {
                        let mut updated = (**existing).clone();
                        updated.text = text.clone();
                        updated.edited = true;
                        updated.change_version += 1;
                        changed |= doc.replace_line(SharedLine::new(updated));
                    }
                }
                changed
            },
        );
        session
            .run(command)
            .map_err(|_| ApiError::new(api_errors::STALE_REVISION, "stale revision"))?;
        if caller.reviewed {
            self.review.record(
                DOC_ID,
                &caller.id,
                &caller.label,
                name,
                &before,
                previous,
                &session,
            );
        }
        Ok(json!({ "revision": session.revision() }))
    }
}

struct McpReviewHarness {
    bridge: Option<McpBridgeClient>,
    server: Option<McpServer>,
    host: AiSidecarHost,
    api: Arc<LiveReviewApi>,
    review: Arc<ReviewController>,
    work_dir: PathBuf,
}

impl McpReviewHarness {
    fn new(tag: &str) -> Self {
        let seq = HARNESS_COUNTER.fetch_add(1, Ordering::Relaxed);
        let work_dir = std::env::temp_dir().join(format!(
            "hikari-ai-mcp-review-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&work_dir);
        fs::create_dir_all(&work_dir).expect("create work dir");

        let review = Arc::new(ReviewController::new());
        let api = Arc::new(LiveReviewApi::new(Arc::clone(&review)));
        let opts = SidecarOptions {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake_ai_sidecar")),
            working_directory: Some(work_dir.clone()),
            ..SidecarOptions::default()
        };
        let host = AiSidecarHost::new(
            opts,
            Some(Arc::clone(&api) as Arc<dyn AiApiHost>),
            ApiCaller::new("ai", "AI", true),
        );
        let weak = host.weak();
        let token = new_mcp_token();
        let server = McpServer::new(Arc::new(move || Some(weak.clone())), token.clone());
        let socket = server.listen_local().expect("listen local");

        let mut bridge = McpBridgeClient::open(&McpEndpoint {
            socket,
            token,
            port: 0,
        })
        .expect("bridge open");

        let init_reply = bridge
            .send_and_read_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Claude Code","title":"Claude Code","version":"3"}}}"#,
            )
            .expect("initialize io")
            .expect("initialize reply");
        let init_json: Value = serde_json::from_str(&init_reply).expect("initialize json");
        assert!(init_json.get("result").is_some_and(Value::is_object));
        bridge
            .send_notification(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .expect("send initialized notification");

        Self {
            bridge: Some(bridge),
            server: Some(server),
            host,
            api,
            review,
            work_dir,
        }
    }

    fn agent_writes(&mut self, text: &str) -> bool {
        let (revision, first_line_id) = {
            let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
            let first = session.document().lines().next().expect("first line").id.0;
            (session.revision(), first)
        };
        let req = json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "document_apply",
                "arguments": {
                    "revision": revision,
                    "name": "Tightened",
                    "edits": [
                        {
                            "op": "set_line",
                            "line": first_line_id,
                            "fields": { "text": text }
                        }
                    ]
                }
            }
        });
        let reply = self
            .bridge
            .as_mut()
            .expect("bridge open")
            .send_and_read_line(&req.to_string())
            .expect("tools/call io")
            .expect("tools/call reply");
        let parsed: Value = serde_json::from_str(&reply).expect("tools/call json");
        let Some(result) = parsed.get("result") else {
            return false;
        };
        !result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    fn text_at(&self, row: usize) -> String {
        let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
        let line = session.document().lines().nth(row).expect("row exists");
        String::from_utf8(line.text.clone()).expect("utf8 line")
    }

    fn last_step_name(&self) -> String {
        let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
        let cursor = session.history_cursor();
        let bytes = session.step_name(cursor).expect("step name");
        String::from_utf8(bytes.to_vec()).expect("utf8 step name")
    }

    fn history_size(&self) -> usize {
        let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
        session.history_size()
    }

    fn waiting(&self) -> usize {
        let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
        self.review.waiting(DOC_ID, session.document())
    }

    fn waiting_change(&self) -> u64 {
        let session = self.api.session.lock().unwrap_or_else(|e| e.into_inner());
        self.review
            .turns(DOC_ID, session.document())
            .first()
            .and_then(|t| t.changes.first())
            .map(|c| c.change)
            .unwrap_or(0)
    }
}

impl Drop for McpReviewHarness {
    fn drop(&mut self) {
        self.bridge.take();
        self.server.take();
        self.host.shutdown();
        let _ = fs::remove_dir_all(&self.work_dir);
    }
}

// parity: AiMcpReviewTest::aClaudeCodeEditWaitsInTheReviewPanelUntilKept
#[test]
fn a_claude_code_edit_waits_in_the_review_panel_until_kept() {
    let mut harness = McpReviewHarness::new("keep");
    assert!(harness.agent_writes("changed by Claude Code"));
    assert_eq!(harness.text_at(0), "changed by Claude Code");
    assert_eq!(harness.waiting(), 1);
    assert_eq!(harness.last_step_name(), "Claude Code: Tightened");

    let turns = {
        let session = harness
            .api
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        harness.review.turns(DOC_ID, session.document())
    };
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].changes.len(), 1);
    assert_eq!(turns[0].changes[0].caller, "Claude Code");
    assert_eq!(turns[0].changes[0].name, "Tightened");
    assert_eq!(turns[0].changes[0].waiting, 1);

    let steps = harness.history_size();
    let change_id = turns[0].changes[0].change;
    {
        let session = harness
            .api
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        harness
            .review
            .keep(DOC_ID, session.document(), Some(change_id), None);
    }
    assert_eq!(harness.waiting(), 0);
    assert_eq!(harness.history_size(), steps);
    assert_eq!(harness.text_at(0), "changed by Claude Code");

    let after_keep = {
        let session = harness
            .api
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        harness.review.turns(DOC_ID, session.document())
    };
    assert_eq!(after_keep[0].changes[0].waiting, 0);
}

// parity: AiMcpReviewTest::theMainWindowsLineEditorTellsTheReviewItsLineChanged
#[test]
fn the_main_windows_line_editor_tells_the_review_its_line_changed() {
    let review = ReviewController::new();
    let notifications = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&notifications);
    let subscription = review.subscribe_current_changed(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });

    review.notify_current_changed();
    assert_eq!(notifications.load(Ordering::SeqCst), 1);

    drop(subscription);
    review.notify_current_changed();
    assert_eq!(notifications.load(Ordering::SeqCst), 1);
}

// parity: AiMcpReviewTest::undoInTheReviewPanelPutsTheLineBackAsOneStep
#[test]
fn undo_in_the_review_panel_puts_the_line_back_as_one_step() {
    let mut harness = McpReviewHarness::new("undo");
    assert!(harness.agent_writes("changed by Claude Code"));
    let change = harness.waiting_change();
    assert_ne!(change, 0);
    let steps = harness.history_size();

    let undone = {
        let mut session = harness
            .api
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        harness
            .review
            .undo(DOC_ID, &mut session, Some(change), None, false)
            .expect("undo review change")
    };
    assert!(undone);
    assert_eq!(harness.text_at(0), "first");
    assert_eq!(harness.history_size(), steps + 1);
    assert_eq!(harness.last_step_name(), "Undo Claude Code: Tightened");
    assert_eq!(harness.waiting(), 0);
}
