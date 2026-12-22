use std::fs;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, TestAppContext};
use hikari_api::{Caller, errors};
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_seams::{MarkColour, RowMarkKind};
use hikari_settings::{Defaults, SettingType, WindowId, find_setting};
use hikari_shell::{
    ProblemsEntity, ProblemsHandle, SettingsEntity, SettingsHandle, WorkspaceEntity,
    WorkspaceHandle,
};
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
fn document_apply_is_one_undo_step_announced_once(cx: &mut TestAppContext) {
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

    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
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
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hearing = Arc::clone(&heard);
    cx.update(|cx| {
        with_api_host(cx, |api, _| {
            api.subscribe(
                &caller,
                [
                    "document.changed".to_owned(),
                    "documents.changed".to_owned(),
                ],
                Box::new(move |event| hearing.lock().unwrap().push(event.data().clone())),
            )
        })
    });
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
        with_api_host(cx, |api, host| {
            api.call(host, &caller, "document.apply", &params)
        })
    });
    let value = result.expect("document.apply should succeed");
    assert_eq!(value["changed"], json!(true));

    cx.run_until_parked();
    assert_eq!(
        *heard.lock().unwrap(),
        [json!({ "document": doc_id.0, "revision": value["revision"], "step": "AI: Fix wording" })]
    );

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
            with_api_host(cx, |api, host| {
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
fn no_caller_changes_a_setting_kept_for_the_user(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let _host = cx.update(|cx| {
        cx.set_global(SettingsHandle(settings.clone()));
        install_api_host(None, cx)
    });

    for id in [
        "trust.folders",
        "automation.scriptEditor",
        "automation.disabledAutoload",
        "ai.agents.custom",
        "ai.mcp.servers",
        "ai.agent.mode",
        "ai.agent.fullAccessWarned",
    ] {
        let setting = find_setting(id).expect(id);
        let value = match setting.setting_type {
            SettingType::Bool => json!(true),
            SettingType::Int => json!(1),
            SettingType::String => json!("full"),
            SettingType::StringList => json!(["/"]),
        };
        for reviewed in [true, false] {
            let caller = Caller {
                id: "caller".to_owned(),
                reviewed,
                all_documents: true,
                ..Caller::default()
            };
            let refused = cx
                .update(|cx| {
                    with_api_host(cx, |api, host| {
                        api.call(
                            host,
                            &caller,
                            "settings.set",
                            &json!({ "setting": id, "value": value }),
                        )
                    })
                })
                .expect_err(id);
            assert_eq!(refused.code, errors::REFUSED);
            assert_eq!(
                refused.data,
                json!({ "setting": id, "reason": "user_only" })
            );
        }
        let kept = cx.read(|cx| settings.read(cx).hub().value(setting, WindowId::YOURS));
        assert_eq!(kept, setting.default.to_value(), "{id}");
    }
}

#[gpui::test]
fn plugins_cannot_write_settings_files(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("hikari-settings-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let kept = dir.join(".hikari");
    let user = dir.join("user");
    let settings_files = [kept.join("project.toml"), user.join("settings.toml")];
    for file in &settings_files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "# kept\n").unwrap();
    }
    fs::hard_link(kept.join("project.toml"), dir.join("linked.txt")).unwrap();
    let _host = cx.update(|cx| {
        let settings = cx.new(|_| SettingsEntity::open_folder(&user, Defaults::default()));
        cx.set_global(SettingsHandle(settings));
        install_api_host(None, cx)
    });
    let plugin = Caller {
        id: "plugin:org.example.writer".to_owned(),
        ..Caller::default()
    };
    let mut write = |path: &str| {
        cx.update(|cx| {
            with_api_host(cx, |api, host| {
                let folder = api.grant_folder(&plugin.id, &dir.to_string_lossy(), true);
                api.call(
                    host,
                    &plugin,
                    "files.write",
                    &json!({ "folder": folder, "path": path, "data": "changed" }),
                )
            })
        })
    };

    let mut refused = vec![
        ".hikari/project.toml",
        ".hikari/project.local.toml",
        ".hikari/credentials.toml",
        "user/settings.toml",
        "user/hotkeys.toml",
        ".HIKARI/Project.TOML",
        "episode/.hikari/project.toml",
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(kept.join("project.toml"), dir.join("notes.txt")).unwrap();
        std::os::unix::fs::symlink(&kept, dir.join("notes")).unwrap();
        refused.extend(["notes.txt", "notes/project.toml"]);
    }
    for path in refused {
        let error = write(path).expect_err(path);
        assert_eq!(error.code, errors::REFUSED, "{path}");
        assert_eq!(error.data["reason"], "user_only", "{path}");
    }
    write(".hikari/dictionary.txt").expect("other Project files stay writable");
    write("linked.txt").expect("a hard link is replaced, not followed");
    for file in &settings_files {
        assert_eq!(fs::read_to_string(file).unwrap(), "# kept\n");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[gpui::test]
fn no_macro_or_templater_starts_without_an_automation_host(cx: &mut TestAppContext) {
    let _host = cx.update(|cx| install_api_host(None, cx));
    let plugin = Caller {
        id: "plugin:org.example.runner".to_owned(),
        all_documents: true,
        ..Caller::default()
    };
    for (operation, params, code) in [
        (
            "automation.run_macro",
            json!({ "file": "kara-templater.lua", "macro": "Apply karaoke template" }),
            errors::UNAVAILABLE,
        ),
        (
            "commands.run",
            json!({ "command": "macro:kara-templater.lua:0" }),
            errors::NOT_FOUND,
        ),
        (
            "commands.run",
            json!({ "command": "karaoke.apply_template" }),
            errors::NOT_FOUND,
        ),
    ] {
        let refused = cx
            .update(|cx| with_api_host(cx, |api, host| api.call(host, &plugin, operation, &params)))
            .expect_err(operation);
        assert_eq!(refused.code, code, "{operation}");
    }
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
            with_api_host(cx, |api, host| {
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
            with_api_host(cx, |api, host| {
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

#[gpui::test]
fn plugin_marks_show_only_while_their_document_is_active(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let grid = cx.new(|_| ProblemsEntity::new());
    let open = |cx: &mut TestAppContext| {
        workspace.update(cx, |ws, cx| {
            ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx)
        })
    };
    let marked = open(cx);
    let active = open(cx);
    let line = cx.read(|cx| {
        let session = workspace.read(cx).session_entity(marked).expect("session");
        session.read(cx).document().lines().next().expect("line").id
    });
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        cx.set_global(ProblemsHandle(grid.clone()));
        install_api_host(None, cx)
    });

    let plugin = Caller {
        id: "plugin:example.chains".to_owned(),
        label: "Chains".to_owned(),
        all_documents: true,
        ..Caller::default()
    };
    let call = |cx: &mut TestAppContext, operation: &str, params: serde_json::Value| {
        cx.update(|cx| with_api_host(cx, |api, host| api.call(host, &plugin, operation, &params)))
            .expect(operation)
    };
    call(
        cx,
        "marks.set",
        json!({
            "document": marked.0,
            "marks": [{ "line": line.0, "colour": "warning", "tooltip": "Overlaps" }],
        }),
    );
    let shown = |cx: &TestAppContext| {
        cx.read(|cx| {
            grid.read(cx)
                .marks_for_line(line)
                .iter()
                .map(|mark| mark.kind.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        cx.read(|cx| workspace.read(cx).active_document()),
        Some(active)
    );
    assert!(shown(cx).is_empty());

    workspace.update(cx, |ws, cx| {
        ws.set_active(marked, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        shown(cx),
        [RowMarkKind::Noted {
            colour: MarkColour::Warning,
            note: "Chains: Overlaps".to_owned(),
        }]
    );

    call(cx, "marks.clear", json!({ "document": marked.0 }));
    cx.run_until_parked();
    assert!(shown(cx).is_empty());
}
