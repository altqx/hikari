use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
use hikari_ai::review_controller::ReviewController;
use hikari_ai_ui::review::AiReviewHub;
use hikari_api::{Caller, errors};
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_settings::{Defaults, MemoryStorage, WindowId};
use hikari_shell::{SettingsEntity, SettingsHandle, WorkspaceEntity, WorkspaceHandle};
use serde_json::json;

use super::{install_api_host, with_api_host};

const SAMPLE_ASS: &[u8] = concat!(
    "[Script Info]\n",
    "Title: Test\n",
    "ScriptType: v4.00+\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n",
)
.as_bytes();

#[gpui::test]
fn reviewed_document_apply_updates_session_history_and_review(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let doc_id = workspace.update(cx, |ws, cx| {
        ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx)
    });
    let session_entity = cx.read(|cx| {
        workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("document session entity")
    });

    let review_controller = Arc::new(ReviewController::new());
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
        let features = AiFeatures::new(settings, AiFeaturePorts::default());
        AiReviewHub::install(Arc::clone(&review_controller), features, cx);
        install_api_host(None, cx)
    });

    let (revision, line_id, steps_before) = cx.read(|cx| {
        let doc = session_entity.read(cx);
        let line = doc.document().lines().next().expect("initial line").id;
        (doc.session().revision(), line.0, doc.history_steps().len())
    });

    let caller = Caller {
        id: "ai".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let params = json!({
        "revision": revision,
        "name": "Fix wording",
        "edits": [
            {
                "op": "set_line",
                "line": line_id,
                "fields": { "text": "Updated" }
            },
            {
                "op": "insert_line",
                "after": line_id,
                "fields": { "text": "Second" }
            }
        ]
    });

    let result = cx.update(|cx| {
        with_api_host(cx, Some(&caller), |api, host| {
            api.call(host, &caller, "document.apply", &params)
        })
    });
    let value = result.expect("document.apply should succeed");
    assert_eq!(value["changed"], json!(true));

    let (texts, steps_after) = cx.read(|cx| {
        let doc = session_entity.read(cx);
        let texts: Vec<Vec<u8>> = doc
            .document()
            .lines()
            .map(|line| line.text.clone())
            .collect();
        (texts, doc.history_steps().len())
    });
    assert_eq!(texts, vec![b"Updated".to_vec(), b"Second".to_vec()]);
    assert_eq!(steps_after, steps_before + 1);

    let changes = review_controller.with_review(|review| {
        review
            .changes(doc_id)
            .into_iter()
            .map(|c| (c.caller.clone(), c.name.clone(), c.items.len()))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        changes,
        vec![("AI".to_owned(), "Fix wording".to_owned(), 2)]
    );
}

#[gpui::test]
fn files_write_replaces_granted_file_atomically(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("hikari-api-host-write-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let target = dir.join("note.txt");
    std::fs::write(&target, b"before").expect("seed target");

    let _host = cx.update(|cx| install_api_host(None, cx));
    let caller = Caller {
        id: "plugin".to_owned(),
        label: "Plugin".to_owned(),
        reviewed: false,
        ..Caller::default()
    };
    let target_str = target.to_string_lossy().into_owned();
    let value = cx
        .update(|cx| {
            with_api_host(cx, Some(&caller), |api, host| {
                let handle = api.grant_file(&caller.id, &target_str, true);
                api.call(
                    host,
                    &caller,
                    "files.write",
                    &json!({ "file": handle, "data": "after" }),
                )
            })
        })
        .expect("files.write should succeed");

    assert_eq!(value["size"], json!(5));
    assert_eq!(std::fs::read(&target).expect("read target"), b"after");
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("note.txt")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn settings_set_updates_live_entity_and_refuses_privacy_for_reviewed_caller(
    cx: &mut TestAppContext,
) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let _host = cx.update(|cx| {
        cx.set_global(SettingsHandle(settings.clone()));
        install_api_host(None, cx)
    });

    let reviewed = Caller {
        id: "ai".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let set = cx
        .update(|cx| {
            with_api_host(cx, Some(&reviewed), |api, host| {
                api.call(
                    host,
                    &reviewed,
                    "settings.set",
                    &json!({ "setting": "grid.copyColumns", "value": 3 }),
                )
            })
        })
        .expect("settings.set should update offered setting");
    assert_eq!(set, json!({ "setting": "grid.copyColumns", "value": 3 }));
    let live = cx.read(|cx| {
        settings
            .read(cx)
            .integer("grid.copyColumns", WindowId::YOURS)
    });
    assert_eq!(live, 3);

    let refused = cx
        .update(|cx| {
            with_api_host(cx, Some(&reviewed), |api, host| {
                api.call(
                    host,
                    &reviewed,
                    "settings.set",
                    &json!({ "setting": "privacy.usageData", "value": false }),
                )
            })
        })
        .expect_err("reviewed caller cannot modify privacy.*");
    assert_eq!(refused.code, errors::REFUSED);
    assert_eq!(
        refused.data,
        json!({ "setting": "privacy.usageData", "reason": "private" })
    );
    let untouched = cx.read(|cx| {
        settings
            .read(cx)
            .boolean("privacy.usageData", WindowId::YOURS)
    });
    assert!(untouched);
}
