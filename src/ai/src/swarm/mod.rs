pub mod contract;
pub mod scope;

pub use contract::{
    BoardMessage, HonyaBibleEntry, HonyaTermPolicy, QaArtifactKind, QaStatus, QaTimelineEntry,
    SwarmBudgetSnapshot, SwarmCommand, SwarmEvent, SwarmGoal, SwarmGroup, SwarmModelRef, SwarmPlan,
    SwarmProjection, SwarmRunState, SwarmSnapshot, SwarmTaskItem, SwarmTaskStatus, WorkerSnapshot,
    WorkerState, WorkerTokenUsage,
};
pub use scope::{
    HonyaFilesScope, LineField, LineFieldMask, LineFieldScope, MuxOutputScope, ScopeViolation,
    SignBlockScope, SwarmScope, check_operation_in_scope, check_operation_in_scope_with_owned,
    check_worker_mode, swarm_scopes_overlap,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::AgentMode;
    use hikari_document::DocumentId;
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn swarm_scope_overlap_mode_ceiling_and_operation_checks() {
        let translator = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::new(),
            line_range: Some((1, 50)),
            fields: LineFieldMask::TEXT.union(LineFieldMask::TRANSLATION),
        });
        let typesetter_same_lines = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::new(),
            line_range: Some((1, 50)),
            fields: LineFieldMask::STYLE.union(LineFieldMask::TAGS),
        });
        let translator_overlap = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::from([25]),
            line_range: None,
            fields: LineFieldMask::TEXT,
        });
        assert!(!swarm_scopes_overlap(&translator, &typesetter_same_lines));
        assert!(swarm_scopes_overlap(&translator, &translator_overlap));
        assert!(!swarm_scopes_overlap(&translator, &SwarmScope::ReadOnly));

        let sign_a = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            blocks: BTreeSet::from(["sign-1".to_owned()]),
            allowed_styles: BTreeSet::from(["Sign".to_owned()]),
            time_range: None,
            may_insert: true,
            may_edit_own_lines: true,
        });
        let sign_b = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            blocks: BTreeSet::from(["sign-2".to_owned()]),
            allowed_styles: BTreeSet::from(["Sign".to_owned()]),
            time_range: None,
            may_insert: true,
            may_edit_own_lines: true,
        });
        assert!(!swarm_scopes_overlap(&sign_a, &sign_b));

        let mux_a = SwarmScope::MuxOutput(MuxOutputScope {
            output_paths: BTreeSet::from(["out/ep04.mkv".to_owned()]),
        });
        let mux_b = SwarmScope::MuxOutput(MuxOutputScope {
            output_paths: BTreeSet::from(["out/ep04_preview.mkv".to_owned()]),
        });
        assert!(!swarm_scopes_overlap(&mux_a, &mux_b));
        assert!(swarm_scopes_overlap(&mux_a, &mux_a));

        assert_eq!(
            check_worker_mode(AgentMode::Auto, Some(AgentMode::Manual)),
            Ok(AgentMode::Manual)
        );
        assert!(check_worker_mode(AgentMode::Auto, Some(AgentMode::FullAccess)).is_err());

        assert!(
            check_operation_in_scope(
                &translator,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "set_line", "line": 10, "fields": { "text": "Hi" } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_ok()
        );
        assert!(
            check_operation_in_scope(
                &translator,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "set_line", "line": 10, "fields": { "style": "Sign" } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_err()
        );
        assert!(
            check_operation_in_scope(
                &SwarmScope::ReadOnly,
                "document.apply",
                &json!({"document": 1, "edits": []}),
                Some(DocumentId(1)),
                &[],
            )
            .is_err()
        );
        assert!(
            check_operation_in_scope(
                &SwarmScope::ReadOnly,
                "lines.list",
                &json!({}),
                Some(DocumentId(1)),
                &[],
            )
            .is_ok()
        );

        let sign_wild = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            blocks: BTreeSet::new(),
            allowed_styles: BTreeSet::from(["StyleA".to_owned()]),
            time_range: None,
            may_insert: true,
            may_edit_own_lines: true,
        });
        assert!(swarm_scopes_overlap(&sign_wild, &sign_a));

        let margins_scope = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::from([10]),
            line_range: None,
            fields: LineFieldMask::MARGINS,
        });
        assert!(
            check_operation_in_scope(
                &margins_scope,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "set_line", "line": 10, "fields": { "marginL": 20, "marginR": 20, "marginV": 15 } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_ok()
        );

        assert!(
            check_operation_in_scope(
                &sign_a,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "insert_line", "fields": { "style": "Sign", "text": "OPEN" } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_ok()
        );
        assert!(
            check_operation_in_scope(
                &sign_a,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "insert_line", "fields": { "style": "Default", "text": "Dialogue" } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_err()
        );
        assert!(
            check_operation_in_scope(
                &sign_a,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "set_line", "line": 99, "fields": { "text": "Hijack" } }]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_err()
        );
        let owned = BTreeSet::from([(DocumentId(1), hikari_document::LineId(99))]);
        assert!(
            check_operation_in_scope_with_owned(
                &sign_a,
                "document.apply",
                &json!({
                    "document": 1,
                    "edits": [{ "op": "set_line", "line": 99, "fields": { "style": "Sign", "text": "Own" } }]
                }),
                Some(DocumentId(1)),
                &[],
                Some(&owned),
            )
            .is_ok()
        );

        assert!(
            check_operation_in_scope(
                &sign_a,
                "hss.patch",
                &json!({
                    "document": 1,
                    "edits": [
                        { "op": "replace_block", "id": "sign-1", "source": "line sign-1 {}" },
                        { "op": "upsert_block", "id": "sign-1", "source": "line sign-1 {}" },
                        { "op": "delete_block", "id": "sign-1" }
                    ]
                }),
                Some(DocumentId(1)),
                &[],
            )
            .is_ok()
        );
        for bad_edit in [
            json!({ "op": "replace_block", "id": "sign-2", "source": "line sign-2 {}" }),
            json!({ "op": "upsert_block", "source": "line new {}" }),
            json!({ "op": "delete_block", "id": "sign-2" }),
            json!({ "op": "replace_lines", "startLine": 1, "endLine": 2, "text": "x" }),
            json!({ "op": "replace_text", "search": "a", "replace": "b" }),
            json!({ "op": "unknown_op" }),
        ] {
            assert!(
                check_operation_in_scope(
                    &sign_a,
                    "hss.patch",
                    &json!({ "document": 1, "edits": [bad_edit] }),
                    Some(DocumentId(1)),
                    &[],
                )
                .is_err()
            );
        }

        let root = std::env::temp_dir().join(format!("hikari-honya-op-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("honya dir");
        let honya = SwarmScope::HonyaFiles(HonyaFilesScope {
            project_dir: root.to_string_lossy().into_owned(),
            allowed_paths: BTreeSet::new(),
        });
        assert!(
            check_operation_in_scope(
                &honya,
                "translation.project_write",
                &json!({ "file": "GLOSSARY.md", "data": "x" }),
                None,
                &[],
            )
            .is_ok()
        );
        assert!(
            check_operation_in_scope(
                &honya,
                "files.write",
                &json!({ "file": "opaque-handle", "data": "x" }),
                None,
                &[],
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn swarm_snapshot_event_and_command_round_trip_matches_sidecar_wire_format() {
        let mut projection = SwarmProjection::new();
        let events = vec![
            json!({
                "event": "title_updated",
                "swarmId": "swarm-ep04",
                "title": "Episode 04 Production",
                "goal": { "title": "Ship Ep 04", "line": "Translate, typeset, QC" }
            }),
            json!({
                "event": "plan_updated",
                "swarmId": "swarm-ep04",
                "plan": {
                    "goal": { "title": "Ship Ep 04", "line": "Translate, typeset, QC" },
                    "groups": [{ "id": "tl", "title": "Translation", "status": "in_progress", "taskIds": ["act1"] }],
                    "tasks": [{ "id": "act1", "title": "Act 1", "status": "in_progress", "owner": "tl-1", "groupId": "tl" }]
                }
            }),
            json!({
                "event": "worker_updated",
                "swarmId": "swarm-ep04",
                "worker": {
                    "name": "tl-1",
                    "role": "translator",
                    "model": { "providerId": "anthropic", "model": "claude-sonnet-4-6" },
                    "mode": "auto",
                    "state": "waiting",
                    "scope": { "kind": "lineField", "document": 1, "lineRange": [1, 50], "fields": ["text"] },
                    "scopeLabel": "doc 1 L1..50 (text)",
                    "channels": ["#general", "#bible"],
                    "tokens": { "inputTokens": 120, "outputTokens": 80, "totalTokens": 200, "costUsd": 0.01 },
                    "readSeq": 1,
                    "lastPostSeq": 0,
                    "currentTask": "Act 1",
                    "historyLength": 2
                }
            }),
            json!({
                "event": "board_posted",
                "swarmId": "swarm-ep04",
                "message": {
                    "seq": 1,
                    "timestampMs": 1700000000,
                    "from": "coordinator",
                    "channel": "#general",
                    "mentions": ["tl-1"],
                    "body": "@tl-1 start Act 1"
                }
            }),
            json!({
                "event": "qa_updated",
                "swarmId": "swarm-ep04",
                "entry": {
                    "seq": 2,
                    "artifactIndex": 0,
                    "worker": "ts-1",
                    "kind": "clip",
                    "uri": "hikari://clips/c1",
                    "timestampMs": 252400,
                    "lineId": 42,
                    "caption": "Neon sign",
                    "status": "pending"
                }
            }),
            json!({
                "event": "qa_updated",
                "swarmId": "swarm-ep04",
                "entry": {
                    "seq": 2,
                    "artifactIndex": 1,
                    "worker": "ts-1",
                    "kind": "screenshot",
                    "uri": "hikari://clips/s2",
                    "timestampMs": 253000,
                    "lineId": 43,
                    "caption": "Second sign",
                    "status": "approved"
                }
            }),
            json!({
                "event": "honya_updated",
                "swarmId": "swarm-ep04",
                "entries": [{
                    "term": "魔王",
                    "translation": "Demon King",
                    "policy": "locked",
                    "proposedBy": "tl-1",
                    "conflict": false
                }]
            }),
        ];

        for raw in events {
            let parsed = SwarmEvent::from_json(&raw).expect("parse event");
            let encoded = serde_json::to_value(&parsed).expect("serialize event");
            let reparsed = SwarmEvent::from_json(&encoded).expect("reparse event");
            assert_eq!(parsed, reparsed);
            projection.apply_event(reparsed);
        }

        let snap = projection.snapshot("swarm-ep04").expect("snapshot");
        assert_eq!(snap.title, "Episode 04 Production");
        assert_eq!(snap.workers.len(), 1);
        assert_eq!(snap.workers[0].state, WorkerState::Waiting);
        assert_eq!(snap.board_head_seq, 1);
        assert_eq!(snap.qa_timeline.len(), 2);
        assert_eq!(snap.qa_timeline[0].artifact_index, 0);
        assert_eq!(snap.qa_timeline[1].artifact_index, 1);
        assert_eq!(snap.honya_bible.len(), 1);

        let snap_roundtrip: SwarmSnapshot =
            serde_json::from_value(serde_json::to_value(snap).expect("to json"))
                .expect("from json");
        assert_eq!(*snap, snap_roundtrip);

        let commands = vec![
            SwarmCommand::PauseAll,
            SwarmCommand::ResumeAll,
            SwarmCommand::StopAll {
                reason: Some("emergency".to_owned()),
            },
            SwarmCommand::SwitchWorkerModel {
                target: "tl-1".to_owned(),
                model: SwarmModelRef {
                    provider_id: "openai".to_owned(),
                    model: "gpt-6.3-astra".to_owned(),
                },
                reason: Some("fallback".to_owned()),
                resume: Some(true),
            },
            SwarmCommand::PostMessage {
                from: Some("user".to_owned()),
                channel: Some("#qa".to_owned()),
                to: Some(vec!["ts-1".to_owned()]),
                body: "@ts-1 adjust blur".to_owned(),
            },
            SwarmCommand::KillWorker {
                worker: "tl-1".to_owned(),
                reason: None,
            },
        ];
        for cmd in commands {
            let encoded = serde_json::to_value(&cmd).expect("serialize cmd");
            let decoded: SwarmCommand = serde_json::from_value(encoded).expect("deserialize cmd");
            assert_eq!(cmd, decoded);
        }
    }
}
