pub mod contract;
pub mod scope;

pub use contract::{
    BoardMessage, HonyaBibleEntry, HonyaCharacterEntry, HonyaLiveSnapshot, HonyaTermPolicy,
    QaArtifactKind, QaStatus, QaTimelineEntry, SwarmBudgetSnapshot, SwarmCommand, SwarmEvent,
    SwarmGoal, SwarmGroup, SwarmModelRef, SwarmPlan, SwarmProjection, SwarmRunState, SwarmSnapshot,
    SwarmTaskItem, SwarmTaskStatus, WorkerSnapshot, WorkerState, WorkerTokenUsage,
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
    fn a_sign_worker_changes_only_lines_it_inserted_whatever_operation_it_uses() {
        let document = DocumentId(1);
        let lease = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            may_insert: true,
            may_edit_own_lines: true,
            blocks: BTreeSet::new(),
            allowed_styles: BTreeSet::new(),
            time_range: None,
        });
        let owned = BTreeSet::from([(document, hikari_document::LineId(7))]);
        let is_allowed = |operation: &str, params: &serde_json::Value| {
            let (target, owned) = (Some(document), Some(&owned));
            check_operation_in_scope_with_owned(&lease, operation, params, target, &[], owned)
                .is_ok()
        };
        for (operation, own, foreign) in [
            (
                "typeset.apply",
                json!({ "lines": [{ "line": 7 }] }),
                json!({ "lines": [{ "line": 7 }, { "line": 8 }] }),
            ),
            (
                "effects.apply",
                json!({ "line": 7, "sources": [7] }),
                json!({ "line": 7 }),
            ),
            ("effects.save", json!({ "graph": {} }), json!({ "line": 8 })),
            ("karaoke.apply_template", json!({ "lines": [7] }), json!({})),
        ] {
            assert!(is_allowed(operation, &own), "{operation}");
            assert!(!is_allowed(operation, &foreign), "{operation}");
        }
        let whole_text = json!({ "edits": [{ "op": "replace_text", "old": "a", "new": "b" }] });
        assert!(!is_allowed("hss.patch", &whole_text));
    }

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

        let commands = [
            (SwarmCommand::PauseAll, json!({ "command": "pause_all" })),
            (SwarmCommand::ResumeAll, json!({ "command": "resume_all" })),
            (
                SwarmCommand::StopAll {
                    reason: Some("emergency".to_owned()),
                },
                json!({ "command": "stop_all", "reason": "emergency" }),
            ),
            (
                SwarmCommand::PauseWorker {
                    worker: "tl-1".to_owned(),
                    reason: Some("hold".to_owned()),
                },
                json!({ "command": "pause_worker", "worker": "tl-1", "reason": "hold" }),
            ),
            (
                SwarmCommand::ResumeWorker {
                    worker: "tl-1".to_owned(),
                },
                json!({ "command": "resume_worker", "worker": "tl-1" }),
            ),
            (
                SwarmCommand::SwitchWorkerModel {
                    target: "tl-1".to_owned(),
                    model: SwarmModelRef {
                        provider_id: "openai".to_owned(),
                        model: "gpt-6.3-astra".to_owned(),
                    },
                    reason: Some("fallback".to_owned()),
                    resume: Some(true),
                },
                json!({
                    "command": "switch_worker_model",
                    "target": "tl-1",
                    "model": { "providerId": "openai", "model": "gpt-6.3-astra" },
                    "reason": "fallback",
                    "resume": true
                }),
            ),
            (
                SwarmCommand::PostMessage {
                    from: Some("user".to_owned()),
                    channel: Some("#qa".to_owned()),
                    to: Some(vec!["ts-1".to_owned()]),
                    body: "@ts-1 adjust blur".to_owned(),
                },
                json!({
                    "command": "post_message",
                    "from": "user",
                    "channel": "#qa",
                    "to": ["ts-1"],
                    "body": "@ts-1 adjust blur"
                }),
            ),
            (
                SwarmCommand::KillWorker {
                    worker: "tl-1".to_owned(),
                    reason: None,
                },
                json!({ "command": "kill_worker", "worker": "tl-1" }),
            ),
            (
                SwarmCommand::SetQaStatus {
                    seq: 2,
                    artifact_index: Some(0),
                    status: QaStatus::FixRequested,
                    note: Some("Lower blur".to_owned()),
                },
                json!({
                    "command": "set_qa_status",
                    "seq": 2,
                    "artifactIndex": 0,
                    "status": "fix_requested",
                    "note": "Lower blur"
                }),
            ),
            (
                SwarmCommand::UpdateHonyaTerm {
                    entry: HonyaBibleEntry {
                        term: "結界".to_owned(),
                        translation: "Barrier".to_owned(),
                        policy: HonyaTermPolicy::Locked,
                        notes: None,
                        proposed_by: Some("tl-1".to_owned()),
                        conflict: false,
                    },
                },
                json!({
                    "command": "update_honya_term",
                    "entry": {
                        "term": "結界",
                        "translation": "Barrier",
                        "policy": "locked",
                        "proposedBy": "tl-1",
                        "conflict": false
                    }
                }),
            ),
        ];
        for (command, wire) in commands {
            assert_eq!(serde_json::to_value(&command).expect("serialize"), wire);
            let decoded: SwarmCommand = serde_json::from_value(wire).expect("deserialize");
            assert_eq!(decoded, command);
        }
        let paused: WorkerState = serde_json::from_value(json!("paused")).expect("paused");
        assert_eq!(paused, WorkerState::Paused);
    }

    #[test]
    fn episode_swarm_four_stage_projection_rebase_scope_enforcement_and_atomic_undo() {
        use crate::ai_review::{AiReview, ReviewTarget};
        use crate::swarm_merge::{LineFieldPatch, SwarmMerger, SwarmPatch, SwarmPatchOp};
        use hikari_ass::load_ass;
        use hikari_document::{DocumentSession, DocumentTime, Line, LineId, SubtitleDocument};

        let script = concat!(
            "[Script Info]\r\nScriptType: v4.00+\r\n\r\n",
            "[V4+ Styles]\r\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n",
            "Style: Default,Arial,40,&H00FFFFFF,&H00000000,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n",
            "Style: Sign,Arial,36,&H00FFFFFF,&H00000000,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\r\n\r\n",
            "[Events]\r\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
            "Dialogue: 0,0:00:01.00,0:00:03.00,Default,Hero,0,0,0,,{\\i1}Maou ga kita\r\n",
            "Dialogue: 0,0:00:04.00,0:00:06.00,Default,Mage,0,0,0,,Kurokishi mo iru\r\n",
            "Dialogue: 0,0:00:10.00,0:00:12.00,Default,Hero,0,0,0,,Iku zo\r\n",
            "Dialogue: 0,0:00:13.00,0:00:15.00,Default,Mage,0,0,0,,Wakatta\r\n",
        );
        let mut session = DocumentSession::new(
            SubtitleDocument::new(load_ass(script.as_bytes()).document),
            false,
        );
        let mut review = AiReview::new();
        let mut merger = SwarmMerger::new();
        let doc_id = DocumentId(1);
        let base_rev = session.revision();
        let line_ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let (l1, l2, l3, l4) = (line_ids[0], line_ids[1], line_ids[2], line_ids[3]);

        let root = std::env::temp_dir().join(format!("hikari-ep-swarm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("honya dir");

        let glossary_lease = SwarmScope::HonyaFiles(HonyaFilesScope {
            project_dir: root.to_string_lossy().into_owned(),
            allowed_paths: BTreeSet::from(["GLOSSARY.md".to_owned(), "CHARACTERS.md".to_owned()]),
        });
        let tl1_lease = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::new(),
            line_range: Some((l1.0, l2.0)),
            fields: LineFieldMask::TEXT,
        });
        let tl2_lease = SwarmScope::LineField(LineFieldScope {
            document: 1,
            lines: BTreeSet::new(),
            line_range: Some((l3.0, l4.0)),
            fields: LineFieldMask::TEXT,
        });
        let ts1_lease = SwarmScope::SignBlock(SignBlockScope {
            document: 1,
            blocks: BTreeSet::from(["sign-shop".to_owned()]),
            allowed_styles: BTreeSet::from(["Sign".to_owned()]),
            time_range: Some((20_000, 26_000)),
            may_insert: true,
            may_edit_own_lines: true,
        });

        assert!(!swarm_scopes_overlap(&tl1_lease, &tl2_lease));
        assert!(!swarm_scopes_overlap(&tl1_lease, &ts1_lease));
        assert!(!swarm_scopes_overlap(&glossary_lease, &ts1_lease));

        let glossary_out = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:glossary-bible".to_owned(),
                    worker_label: "Glossary Bible".to_owned(),
                    lease: glossary_lease,
                    document: doc_id,
                    base_revision: base_rev,
                    name: "Lock Honya glossary".to_owned(),
                    ops: vec![SwarmPatchOp::WriteHonyaFile {
                        relative_path: "GLOSSARY.md".to_owned(),
                        content: b"# Glossary\n".to_vec(),
                    }],
                },
                &[],
            )
            .expect("stage 1 glossary write");
        assert_eq!(glossary_out.staged_file_ids.len(), 1);
        let stage2_rev = glossary_out.revision;

        let tl1_out = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:honya-translator-1".to_owned(),
                    worker_label: "Translator 1".to_owned(),
                    lease: tl1_lease.clone(),
                    document: doc_id,
                    base_revision: stage2_rev,
                    name: "Translate Act 1".to_owned(),
                    ops: vec![
                        SwarmPatchOp::SetLineFields {
                            line: l1,
                            fields: LineFieldPatch {
                                text: Some(b"The Demon King is here".to_vec()),
                                ..LineFieldPatch::default()
                            },
                        },
                        SwarmPatchOp::SetLineFields {
                            line: l2,
                            fields: LineFieldPatch {
                                text: Some(b"The Black Knight is too".to_vec()),
                                ..LineFieldPatch::default()
                            },
                        },
                    ],
                },
                &[],
            )
            .expect("stage 2 tl-1");
        assert!(!tl1_out.rebased);

        let tl2_out = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:honya-translator-2".to_owned(),
                    worker_label: "Translator 2".to_owned(),
                    lease: tl2_lease,
                    document: doc_id,
                    base_revision: stage2_rev,
                    name: "Translate Act 2".to_owned(),
                    ops: vec![
                        SwarmPatchOp::SetLineFields {
                            line: l3,
                            fields: LineFieldPatch {
                                text: Some(b"Let's go".to_vec()),
                                ..LineFieldPatch::default()
                            },
                        },
                        SwarmPatchOp::SetLineFields {
                            line: l4,
                            fields: LineFieldPatch {
                                text: Some(b"Got it".to_vec()),
                                ..LineFieldPatch::default()
                            },
                        },
                    ],
                },
                &[],
            )
            .expect("stage 2 tl-2 rebases over tl-1");
        assert!(tl2_out.rebased);

        let mut sign_line = Line {
            style: b"Sign".as_slice().into(),
            text: b"{\\pos(420,180)}DEMON KING BAKERY".to_vec(),
            ..Line::default()
        };
        sign_line.start.value = DocumentTime::from_milliseconds(21_000).expect("21s");
        sign_line.end.value = DocumentTime::from_milliseconds(24_000).expect("24s");
        let ts1_out = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:typesetter-1".to_owned(),
                    worker_label: "Typesetter 1".to_owned(),
                    lease: ts1_lease,
                    document: doc_id,
                    base_revision: stage2_rev,
                    name: "Typeset shop sign".to_owned(),
                    ops: vec![
                        SwarmPatchOp::InsertLine {
                            after: Some(l4),
                            line: sign_line,
                        },
                        SwarmPatchOp::SetHssBlock {
                            block_id: "sign-shop".to_owned(),
                            source: "line sign-shop { style = Sign }".to_owned(),
                        },
                    ],
                },
                &[],
            )
            .expect("stage 2 ts-1 rebases over translators");
        assert!(ts1_out.rebased);
        assert_eq!(ts1_out.inserted_lines.len(), 1);

        let latest_rev = session.revision();
        let cross_scope_err = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:honya-translator-1".to_owned(),
                    worker_label: "Translator 1".to_owned(),
                    lease: tl1_lease,
                    document: doc_id,
                    base_revision: latest_rev,
                    name: "Illegal Act 2 write".to_owned(),
                    ops: vec![SwarmPatchOp::SetLineFields {
                        line: l3,
                        fields: LineFieldPatch {
                            text: Some(b"Hijack".to_vec()),
                            ..LineFieldPatch::default()
                        },
                    }],
                },
                &[],
            )
            .expect_err("cross-scope write must fail");
        assert_eq!(cross_scope_err.code, "scope_violation");

        let qc_err = merger
            .apply_patch(
                &mut session,
                &mut review,
                &SwarmPatch {
                    worker_id: "swarm:ep04:qc-verifier".to_owned(),
                    worker_label: "QC Verifier".to_owned(),
                    lease: SwarmScope::ReadOnly,
                    document: doc_id,
                    base_revision: latest_rev,
                    name: "Read-only violation".to_owned(),
                    ops: vec![SwarmPatchOp::SetLineFields {
                        line: l1,
                        fields: LineFieldPatch {
                            text: Some(b"Mutated".to_vec()),
                            ..LineFieldPatch::default()
                        },
                    }],
                },
                &[],
            )
            .expect_err("read-only qc-verifier must not mutate");
        assert_eq!(qc_err.code, "scope_violation");

        assert_eq!(
            session.document().line(l1).expect("l1").text,
            b"{\\i1}The Demon King is here"
        );
        assert_eq!(session.document().line(l3).expect("l3").text, b"Let's go");

        let mut projection = SwarmProjection::new();
        for raw in [
            json!({
                "event": "honya_updated",
                "swarmId": "swarm-ep04",
                "entries": [
                    { "term": "魔王", "translation": "Demon King", "policy": "locked", "conflict": false },
                    { "term": "黒騎士", "translation": "Black Knight", "policy": "locked", "conflict": false }
                ],
                "snapshot": {
                    "glossaryTerms": 2,
                    "lockedTerms": 2,
                    "characters": 2,
                    "conflictCount": 0,
                    "unconfirmedLines": 0,
                    "auditFindings": 0,
                    "auditClean": true
                }
            }),
            json!({
                "event": "qa_updated",
                "swarmId": "swarm-ep04",
                "entry": {
                    "seq": 8,
                    "artifactIndex": 0,
                    "worker": "qc-verifier",
                    "kind": "clip",
                    "uri": "hikari://clips/ep04-sign-01",
                    "timestampMs": 21000,
                    "lineId": 5,
                    "caption": "Shop sign burned clip verified",
                    "status": "approved"
                }
            }),
        ] {
            projection.apply_event(SwarmEvent::from_json(&raw).expect("parse event"));
        }
        let snap = projection.snapshot("swarm-ep04").expect("snapshot");
        let honya = snap.honya.as_ref().expect("honya live snapshot");
        assert_eq!(honya.glossary_terms, 2);
        assert_eq!(honya.locked_terms, 2);
        assert_eq!(honya.characters, 2);
        assert_eq!(honya.conflict_count, 0);
        assert!(honya.audit_clean);
        assert_eq!(snap.qa_timeline.len(), 1);
        assert_eq!(snap.qa_timeline[0].status, QaStatus::Approved);

        assert!(
            review
                .undo(
                    doc_id,
                    &mut session,
                    ReviewTarget {
                        change: ts1_out.review_change_id,
                        ..ReviewTarget::default()
                    },
                    false,
                )
                .expect("atomic undo ts-1")
        );
        assert!(session.document().line(ts1_out.inserted_lines[0]).is_none());
        assert_eq!(
            session.document().line(l1).expect("tl-1 preserved").text,
            b"{\\i1}The Demon King is here"
        );
        assert_eq!(
            session.document().line(l3).expect("tl-2 preserved").text,
            b"Let's go"
        );

        let mux_lease = SwarmScope::MuxOutput(MuxOutputScope {
            output_paths: BTreeSet::from(["out/ep04.mkv".to_owned()]),
        });
        for allowed in [
            ("fonts.audit", json!({})),
            ("fonts.check_coverage", json!({})),
            ("mux.plan", json!({})),
            (
                "mux.run",
                json!({ "folder": "project", "path": "out/ep04.mkv" }),
            ),
        ] {
            assert!(
                check_operation_in_scope(&mux_lease, allowed.0, &allowed.1, Some(doc_id), &[])
                    .is_ok(),
                "muxer should allow {}",
                allowed.0
            );
        }
        assert!(
            check_operation_in_scope(
                &mux_lease,
                "fonts.collect",
                &json!({ "directory": "fonts" }),
                Some(doc_id),
                &[],
            )
            .is_err()
        );
        assert!(
            check_operation_in_scope(
                &mux_lease,
                "mux.run",
                &json!({ "folder": "project", "path": "out/other.mkv" }),
                Some(doc_id),
                &[],
            )
            .is_err()
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
