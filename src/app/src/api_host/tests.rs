use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use std::{env, fs, process};

use gpui::{AppContext as _, TestAppContext};
use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
use hikari_ai::review_controller::ReviewController;
use hikari_ai::{ApiCaller, StillWaiting};
use hikari_ai_ui::review::AiReviewHub;
use hikari_api::{Caller, errors};
use hikari_ass::load_ass;
use hikari_automation_ui::{
    AutomationRuntime, AutomationRuntimeConfig, AutomationRuntimeEvent, AutomationRuntimeHandle,
    FinishedRun, MacroOutcome,
};
use hikari_document::{DocumentId, DocumentTime, DraftChange, StagedOpen, SubtitleDocument};
use hikari_hss::{GeneratedAssLine, HssId};
use hikari_hss_session::{GeneratedView, open_hss};
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_runtime::api_hosts::plugin_caller;
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::programs::PluginPrograms;
use hikari_plugins_ui::{PLUGIN_SERVICES, PluginRuntimeGlobal};
use hikari_seams::{MarkColour, RowMarkKind};
use hikari_settings::{
    Defaults, MemoryStorage, SettingType, UserFolderEnv, WindowId, find_setting, ids,
};
use hikari_shell::{
    CommandRegistry, GeneratedLinesStore, LinesToReviewHandle, ProblemsEntity, ProblemsHandle,
    SettingsEntity, SettingsHandle, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
    WorkspaceHandle,
};
use serde_json::{Value, json};

use super::{
    AppApi, PluginAnswer, call_api, call_for_plugin, end_open_group, forget_caller,
    holds_code_or_settings, install_api_host, marks_of_caller, with_api_host,
};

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
fn a_bake_after_an_edit_of_the_same_caller_takes_no_old_lines(cx: &mut TestAppContext) {
    const SOURCE: &str = "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> old\n\n\
        [effect bbbbbbbb] gradient\nsource: aaaaaaaa\n";
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let document = workspace.update(cx, |ws, cx| {
        let opened = open_hss(SOURCE.as_bytes(), None).document;
        ws.create_unsaved(SubtitleDocument::new(opened), cx)
    });
    let session = cx.read(|cx| workspace.read(cx).session_entity(document).unwrap());
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        install_api_host(None, cx)
    });
    let finish = |text: &str, cx: &mut TestAppContext| {
        let made = GeneratedAssLine {
            comment: false,
            layer: 0,
            start: DocumentTime::from_microseconds(1_000_000),
            end: DocumentTime::from_microseconds(2_000_000),
            style: "Default".to_owned(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: String::new(),
            text: text.to_owned(),
            extradata: Vec::new(),
            place: None,
        };
        cx.update(|cx| {
            let doc = session.read(cx);
            let lines = [(HssId::parse("aaaaaaaa").unwrap(), vec![made])].into();
            let view = GeneratedView::read_back(doc.document(), lines);
            let revision = doc.session().revision();
            let store = GeneratedLinesStore::global(cx);
            store.update(cx, |store, cx| store.finish(document, view, revision, cx));
        });
    };
    let caller = Caller {
        id: "mcp".to_owned(),
        label: "MCP".to_owned(),
        ..Caller::default()
    };
    let bake = json!({});
    finish("old", cx);
    let refused = cx.update(|cx| {
        let doc = session.read(cx);
        let line = doc.document().lines().next().unwrap().id.0;
        let edit = json!({
            "revision": doc.session().revision(),
            "name": "Fix wording",
            "edits": [{ "op": "set_line", "line": line, "fields": { "text": "new" } }],
        });
        with_api_host(cx, |api, host| {
            api.call(host, &caller, "document.apply", &edit).unwrap();
            api.call(host, &caller, "generated.bake", &bake)
        })
    });
    let refused = refused.unwrap_err();
    assert_eq!(refused.data["reason"], "not_made");

    finish("new", cx);
    cx.update(|cx| {
        with_api_host(cx, |api, host| {
            api.call(host, &caller, "generated.bake", &bake)
        })
        .unwrap();
        let lines = session.read(cx).document().lines();
        let lines: Vec<_> = lines
            .map(|line| (line.comment, line.text.clone()))
            .collect();
        assert_eq!(lines, [(true, b"new".to_vec()), (false, b"new".to_vec())]);
    });
}

#[gpui::test]
fn an_agents_edit_waits_in_the_review_under_its_name(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let document = workspace.update(cx, |ws, cx| {
        ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx)
    });
    let review = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        let mut settings = AiSettingsStore::new(MemoryStorage::default());
        settings.set(ids::AI_OFF, false).expect("switch AI on");
        let features = AiFeatures::new(Arc::new(Mutex::new(settings)), AiFeaturePorts::default());
        AiReviewHub::install(Arc::new(ReviewController::new()), features, cx)
    });
    let _host = cx.update(|cx| install_api_host(None, cx));
    let agent = Caller {
        id: "mcp:claude".to_owned(),
        label: "Claude Code".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let state = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let session = workspace.read(cx).session(document, cx).expect("session");
            let line = session.document().lines().next().expect("line");
            let steps = session.history_steps().len();
            let waiting = review.read(cx).waiting_in(document);
            (line.id, line.text.clone(), steps, waiting)
        })
    };
    let edit = |text: &str, cx: &mut TestAppContext| {
        let (line, ..) = state(cx);
        let revision = cx.read(|cx| workspace.read(cx).session(document, cx).unwrap().revision());
        let params = json!({
            "revision": revision,
            "name": "Fix wording",
            "edits": [{ "op": "set_line", "line": line.0, "fields": { "text": text } }]
        });
        cx.update(|cx| {
            with_api_host(cx, |api, host| {
                api.call(host, &agent, "document.apply", &params)
            })
        })
        .expect("the edit applies at once");
        cx.run_until_parked();
    };
    let marked = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.read(|cx| {
            let lines = cx.global::<LinesToReviewHandle>().0.read(cx);
            let lines = lines.of(document).into_iter().flatten();
            lines
                .map(|(_, line)| line.before.clone().expect("an edited Line").text)
                .collect::<Vec<_>>()
        })
    };
    let (_, _, before, _) = state(cx);

    edit("Kept", cx);
    assert_eq!(marked(cx), [b"Hello"], "the Grid marks the Line");
    let callers = cx.read(|cx| {
        let controller = review.read(cx).controller();
        controller.with_review(|review| {
            let changes = review.changes(document);
            changes.iter().map(|c| c.caller.clone()).collect::<Vec<_>>()
        })
    });
    assert_eq!(callers, ["Claude Code"]);
    let (_, text, applied, waiting) = state(cx);
    assert_eq!(
        (text.as_slice(), applied, waiting),
        (&b"Kept"[..], before + 1, 1)
    );

    review.update(cx, |review, cx| review.keep(None, None, cx));
    assert!(marked(cx).is_empty());
    let (_, text, kept, waiting) = state(cx);
    assert_eq!((text.as_slice(), kept, waiting), (&b"Kept"[..], applied, 0));

    edit("Undone", cx);
    assert!(review.update(cx, |review, cx| review.undo(None, None, false, cx)));
    let (_, text, undone, waiting) = state(cx);
    assert_eq!(
        (text.as_slice(), undone, waiting),
        (&b"Kept"[..], applied + 2, 0)
    );
}

#[gpui::test]
fn the_reference_is_listed_after_the_tabs_and_refuses_edits(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let (tab, reference) = workspace.update(cx, |ws, cx| {
        let tab = ws.create_new(cx);
        let staged = StagedOpen {
            path: "/subs/reference.ass".into(),
            loaded: load_ass(SAMPLE_ASS),
            file_bytes: SAMPLE_ASS.to_vec(),
            replaces: None,
        };
        (tab, ws.activate_staged_as_reference(staged, cx).unwrap())
    });
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        install_api_host(None, cx)
    });

    let caller = Caller {
        all_documents: true,
        ..Caller::default()
    };
    let call = |name: &str, params: Value| {
        cx.update(|cx| with_api_host(cx, |api, host| api.call(host, &caller, name, &params)))
    };
    let listed = call("documents.list", json!({})).unwrap();
    let rows: Vec<_> = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!([
                row["document"],
                row["editingTarget"],
                row["reference"],
                row["readOnly"]
            ])
        })
        .collect();
    assert_eq!(
        rows,
        [
            json!([tab.0, true, false, false]),
            json!([reference.0, false, true, true])
        ]
    );

    let refused = call(
        "document.apply",
        json!({ "document": reference.0, "revision": 0, "name": "Edit", "edits": [{ "op": "delete_line", "line": 1 }] }),
    );
    assert_eq!(refused.unwrap_err().code, errors::PROTECTED);
}

#[gpui::test]
fn selecting_another_line_writes_the_edit_left_behind_or_is_refused(cx: &mut TestAppContext) {
    let two_lines = [
        SAMPLE_ASS,
        b"Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,World\n",
    ]
    .concat();
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let document = workspace.update(cx, |ws, cx| {
        ws.create_unsaved(SubtitleDocument::new(load_ass(&two_lines).document), cx)
    });
    let session = cx.read(|cx| workspace.read(cx).session_entity(document).unwrap());
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        install_api_host(None, cx)
    });
    let lines: Vec<_> = cx.read(|cx| {
        let lines = session.read(cx).document().lines();
        lines.map(|line| line.id).collect()
    });
    let caller = Caller {
        id: "plugin:test".to_owned(),
        ..Caller::default()
    };
    let mut leave_with_end_at = |ms: i64| {
        session.update(cx, |session, cx| {
            session.navigate_to(lines[0], cx);
            let change = DraftChange {
                text: Some(b"Typed".to_vec()),
                end: Some(DocumentTime::from_microseconds(ms * 1000)),
                ..DraftChange::default()
            };
            assert!(session.edit_draft(lines[0], &change, cx));
        });
        let answer = cx.update(|cx| {
            let params = json!({ "document": document.0, "selected": [lines[1].0] });
            with_api_host(cx, |api, host| {
                api.call(host, &caller, "selection.set", &params)
            })
        });
        cx.read(|cx| {
            let session = session.read(cx);
            let text = session.document().line(lines[0]).unwrap().text.clone();
            let active = session.session().selection().active;
            (
                answer.map_err(|e| e.code),
                active,
                session.draft_line(),
                text,
            )
        })
    };

    let (answer, active, draft, text) = leave_with_end_at(500);
    assert_eq!(answer.unwrap_err(), errors::REFUSED);
    assert_eq!((active, draft), (Some(lines[0]), Some(lines[0])));
    assert_eq!(text.as_slice(), b"Hello");

    let (answer, active, draft, text) = leave_with_end_at(1500);
    assert_eq!(answer.unwrap()["active"], json!(lines[1].0));
    assert_eq!((active, draft), (Some(lines[1]), None));
    assert_eq!(text.as_slice(), b"Typed");
}

#[gpui::test]
fn a_call_from_the_window_thread_is_answered_later_and_never_waits(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let document = workspace.update(cx, |ws, cx| ws.create_new(cx));
    let host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        install_api_host(None, cx)
    });
    let caller = ApiCaller::new("agent-panel", "Agent panel", true);

    let waited = host.call(&caller, "documents.list", json!({}));
    assert_eq!(waited.unwrap_err().code, errors::UNAVAILABLE);

    let (answered, answers) = mpsc::channel();
    host.submit(
        &caller,
        "documents.list",
        json!({}),
        Box::new(move |result| answered.send(result.unwrap()).unwrap()),
    );
    assert!(answers.try_recv().is_err());
    cx.run_until_parked();
    let answer = answers.recv().unwrap();
    assert_eq!(answer["documents"][0]["document"], json!(document.0));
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
        "trust.scripts",
        "trust.hssLua",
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
fn plugins_write_only_where_the_app_reads_no_settings_or_code(cx: &mut TestAppContext) {
    let dir = env::temp_dir().join(format!("hikari-guarded-places-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    let settings = dir.join(".hikari/project.toml");
    for folder in ["user", ".hikari", "bare/objects", "bare/refs"] {
        fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let kept = "version = 1\n";
    fs::write(&settings, kept).unwrap();
    fs::write(dir.join("bare/HEAD"), "ref: refs/heads/main").unwrap();
    fs::hard_link(&settings, dir.join("linked.txt")).unwrap();
    let registry = json!({
        "format": 1,
        "plugins": {
            ".dev/org.example.other": {
                "version": "1.0.0",
                "enabled": true,
                "source": "dev",
                "path": dir.join("in-development"),
            }
        }
    });
    fs::write(dir.join("user/plugins.json"), registry.to_string()).unwrap();
    let _host = cx.update(|cx| install_api_host(Some(&dir.join("user")), cx));
    let home = dir.join("home").to_string_lossy().into_owned();
    let set_folders = |config: Option<String>, cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.global_mut::<AppApi>().folders = UserFolderEnv {
                home: Some(home.clone()),
                xdg_config_home: config,
                ..UserFolderEnv::default()
            };
        });
    };
    set_folders(None, cx);
    let plugin = Caller {
        id: "plugin:org.example.writer".to_owned(),
        ..Caller::default()
    };
    let ai = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let write_as = |caller: &Caller, path: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            with_api_host(cx, |api, host| {
                let folder = api.grant_folder(&caller.id, &dir.to_string_lossy(), true);
                api.call(
                    host,
                    caller,
                    "files.write",
                    &json!({ "folder": folder, "path": path, "data": "changed" }),
                )
            })
        })
    };

    let guarded = [
        ".hikari/project.toml",
        ".hikari/project.local.toml",
        ".hikari/credentials.toml",
        ".HIKARI/Project.TOML",
        "episode/.hikari/project.toml",
        ".hikari/automation/autoload/fx.lua",
        ".hikari/automation/include/fx.lua",
        ".hikari/skills/timing/SKILL.md",
        "user/settings.toml",
        "user/automation/autoload/fx.lua",
        "user/automation/include/l0/DependencyControl.moon",
        "user/config/l0.DependencyControl.json",
        "user/plugins/org.example.other/main.wasm",
        "user/plugins.json",
        "user/node-effects/glow.json",
        "episode/glow.lua-asks",
        "episode/glow.LUA-ASKS",
        "user/plugin-data/org.example.writer/glow.lua-asks",
        "user/ai/sidecar/bundle/1.0.0/hikari-ai.js",
        "in-development/main.lua",
        ".git/config",
        "episode/.git/hooks/post-commit",
        "episode/.git",
        "bare/config",
        "home/.gitconfig",
        "home/.config/git/config",
    ];
    #[cfg(not(unix))]
    let linked: [&str; 0] = [];
    #[cfg(unix)]
    let linked = {
        use std::os::unix::fs::symlink;
        symlink(&settings, dir.join("notes.txt")).unwrap();
        symlink(dir.join(".hikari"), dir.join("notes")).unwrap();
        fs::create_dir_all(dir.join("home")).unwrap();
        fs::write(dir.join("dotfiles"), "kept").unwrap();
        symlink(dir.join("dotfiles"), dir.join("home/.gitconfig")).unwrap();
        ["notes.txt", "notes/project.toml", "dotfiles"]
    };
    for path in guarded.into_iter().chain(linked) {
        let error = write_as(&plugin, path, cx).expect_err(path);
        assert_eq!(error.code, errors::REFUSED, "{path}");
        assert_eq!(error.data["reason"], "user_only", "{path}");
    }
    for path in ["user/node-effects/glow.json", "episode/glow.lua-asks"] {
        let error = write_as(&ai, path, cx).expect_err(path);
        assert_eq!(error.data["reason"], "user_only", "{path}");
    }
    let error = write_as(&ai, ".hikari/project.toml", cx).expect_err("no review yet");
    assert_eq!(error.code, errors::READ_ONLY);
    set_folders(Some(dir.join("config").to_string_lossy().into_owned()), cx);
    write_as(&plugin, "config/git/config", cx).expect_err("the Git settings moved");
    assert!(!dir.join(".git").exists());
    for path in [
        ".hikari/dictionary.txt",
        "episode/ep01.ass",
        "user/plugin-data/org.example.writer/chains.json",
        "user/cache/plugins/org.example.writer/frames.json",
        "linked.txt",
    ] {
        write_as(&plugin, path, cx).expect(path);
    }
    for (path, holds) in [
        ("user/automation/new.lua", true),
        ("episode/ep01.ass", false),
    ] {
        let asked = dir.join(path);
        let answer = cx.update(|cx| holds_code_or_settings(&asked.to_string_lossy(), cx));
        assert_eq!(answer, holds, "{path}");
    }
    assert_eq!(fs::read_to_string(&settings).unwrap(), kept);
    let _ = fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_ai_reads_no_file_of_a_project_whose_settings_cant_be_read(cx: &mut TestAppContext) {
    let _host = cx.update(|cx| install_api_host(None, cx));
    let show = env::temp_dir().join(format!("hikari-unreadable-project-{}", process::id()));
    let settings = show.join("ep02/.hikari/project.toml");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(show.join("notes.txt"), "text").unwrap();
    fs::write(show.join("ep02/notes.txt"), "text").unwrap();
    fs::write(&settings, "version = 1\n").unwrap();
    let ai = Caller {
        id: "agent:unreadable-project".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let read = |path: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            with_api_host(cx, |api, host| {
                let folder = api.grant_folder(&ai.id, &show.to_string_lossy(), false);
                let params = json!({ "folder": folder, "path": path });
                api.call(host, &ai, "files.read", &params)
            })
        })
    };
    read("ep02/notes.txt", cx).unwrap();
    fs::write(
        &settings,
        "<<<<<<< ours\nversion = 1\n=======\n>>>>>>> theirs\n",
    )
    .unwrap();
    let refused = read("ep02/notes.txt", cx).unwrap_err();
    read("notes.txt", cx).unwrap();
    fs::remove_dir_all(&show).unwrap();
    assert_eq!(refused.code, errors::REFUSED);
    assert_eq!(refused.data["reason"], "excluded");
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
fn no_caller_can_hand_a_command_a_file(cx: &mut TestAppContext) {
    let given = Arc::new(Mutex::new(Vec::new()));
    let taken = Arc::clone(&given);
    let _host = cx.update(|cx| {
        let mut commands = CommandRegistry::with_builtin_actions();
        commands.register_handler("GLOBAL_EXPORT_SUBS_AS", move |args, _, _| {
            taken.lock().unwrap().push(args.clone());
            Ok(Value::Null)
        });
        cx.set_global(commands);
        install_api_host(None, cx)
    });
    let agent = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let plugin = Caller {
        id: "plugin:org.example.runner".to_owned(),
        ..Caller::default()
    };
    for caller in [agent, plugin] {
        let run = |cx: &mut TestAppContext, params| {
            cx.update(|cx| {
                with_api_host(cx, |api, host| {
                    api.call(host, &caller, "commands.run", &params)
                })
            })
        };
        for name in ["args", "arguments", "path"] {
            let mut params = json!({ "command": "GLOBAL_EXPORT_SUBS_AS" });
            params[name] = json!({ "path": "/tmp/taken.ass" });
            let refused = run(cx, params).expect_err(name);
            assert_eq!(refused.code, errors::INVALID_PARAMS, "{name}");
        }
        assert!(given.lock().unwrap().is_empty());
        run(cx, json!({ "command": "GLOBAL_EXPORT_SUBS_AS" })).unwrap();
        cx.run_until_parked();
        assert_eq!(std::mem::take(&mut *given.lock().unwrap()), [Value::Null]);
    }
}

#[gpui::test]
fn ai_and_mcp_callers_reach_no_plugin_service(cx: &mut TestAppContext) {
    let _host = cx.update(|cx| install_api_host(None, cx));
    let callers = ["ai", "mcp:client"].map(|id| Caller {
        id: id.to_owned(),
        reviewed: true,
        ..Caller::default()
    });
    for (caller, service) in callers
        .iter()
        .flat_map(|caller| PLUGIN_SERVICES.iter().map(move |service| (caller, service)))
    {
        let answer = cx.update(|cx| {
            with_api_host(cx, |api, host| api.call(host, caller, service, &json!({})))
        });
        let error = answer.expect_err(service);
        assert_eq!(error.code, errors::UNKNOWN_OPERATION, "{service}");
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
                .map(|mark| (mark.kind.clone(), mark.note.clone()))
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
        [(
            RowMarkKind::Noted {
                colour: MarkColour::Warning,
            },
            "Chains: Overlaps".to_owned(),
        )]
    );

    call(cx, "marks.clear", json!({ "document": marked.0 }));
    cx.run_until_parked();
    assert!(shown(cx).is_empty());
}

fn no_programs() -> Arc<PluginPrograms> {
    Arc::new(PluginPrograms::new(
        |_| None,
        |_, _| None,
        ProgramConfinement {
            launcher: Arc::new(OsSandbox),
            network_allowed: Arc::new(|| false),
            low_rights_helper: None,
            refused: Arc::new(|_, _| {}),
        },
        |_, _| {},
        |_| {},
    ))
}

#[gpui::test]
fn a_plugin_edits_only_what_it_was_granted_and_its_open_group_becomes_one_step(
    cx: &mut TestAppContext,
) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let (other, open) = workspace.update(cx, |ws, cx| {
        let mut sample =
            || ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx);
        (sample(), sample())
    });
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        install_api_host(None, cx)
    });
    let caller = plugin_caller(&Manifest {
        id: "org.example.writer".to_owned(),
        ..Manifest::default()
    });
    let programs = no_programs();
    let call = |operation: &str, params: Value, cx: &mut TestAppContext| {
        let answer =
            cx.update(|cx| call_for_plugin(caller.clone(), &programs, None, operation, params, cx));
        match answer {
            PluginAnswer::Now(result) => result,
            PluginAnswer::Later(work) => work(),
            PluginAnswer::Slow(..) => unreachable!("nothing slow is asked for"),
        }
    };
    let steps = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let session = workspace.read(cx).session_entity(open).unwrap();
            session.read(cx).history_steps().len()
        })
    };
    let before = steps(cx);

    let refused = call("documents.get", json!({ "document": other.0 }), cx).unwrap_err();
    assert_eq!(refused.code, errors::NOT_GRANTED);
    let refused = call("vcs.refs", json!({}), cx).unwrap_err();
    assert_eq!(refused.code, errors::NOT_GRANTED);
    let refused = call("programs.start", json!({ "program": "tool" }), cx).unwrap_err();
    assert_eq!(refused.code, errors::NOT_GRANTED);
    let refused = call("karaoke.align", json!({ "program": "mfa" }), cx).unwrap_err();
    assert_eq!(refused.code, errors::REFUSED);

    call("document.group_begin", json!({ "name": "Tidy" }), cx).unwrap();
    for text in ["One", "Two"] {
        let line = call("lines.list", json!({}), cx).unwrap();
        let edit = json!({
            "op": "set_line",
            "line": line["lines"][0]["id"],
            "fields": { "text": text }
        });
        let params = json!({ "revision": line["revision"], "name": text, "edits": [edit] });
        call("document.apply", params, cx).unwrap();
    }
    assert_eq!(steps(cx), before + 2);
    cx.update(|cx| end_open_group(&caller.id, cx));
    assert_eq!(steps(cx), before + 1);

    let listed = call("lines.list", json!({}), cx).unwrap();
    let mark = json!({ "line": listed["lines"][0]["id"], "colour": "warning", "tooltip": "New" });
    call("marks.set", json!({ "marks": [mark] }), cx).unwrap();
    let marked = |cx: &mut TestAppContext| {
        cx.read(|cx| marks_of_caller(&caller.id, cx))
            .iter()
            .map(|marks| (marks.document, marks.lines))
            .collect::<Vec<_>>()
    };
    assert_eq!(marked(cx), [(open, 1)]);

    let handle =
        cx.update(|cx| with_api_host(cx, |api, _| api.grant_file(&caller.id, "/subs/a.txt", true)));
    cx.update(|cx| forget_caller(&caller.id, cx));
    assert_eq!(marked(cx), []);
    let refused = call("files.read", json!({ "file": handle }), cx).unwrap_err();
    assert_eq!(refused.code, errors::NOT_GRANTED);
}

#[gpui::test]
fn only_the_package_the_user_approved_is_installed(cx: &mut TestAppContext) {
    let root = env::temp_dir().join(format!("hikari-agent-package-{}", process::id()));
    fs::create_dir_all(&root).unwrap();
    let package = root.join("hello.hikariplugin");
    fs::write(&package, include_bytes!("fixtures/hello.hikariplugin")).unwrap();
    let runtime = PluginRuntimeGlobal::new(Some(root.join("user")));
    let host = cx.update(|cx| {
        cx.set_global(runtime.clone());
        install_api_host(None, cx)
    });
    let path = package.to_string_lossy().into_owned();
    let file = cx.update(|cx| with_api_host(cx, |api, _| api.grant_file("ai", &path, false)));
    let ask = |operation: &str, approved: Option<&str>, cx: &mut TestAppContext| {
        let mut caller = ApiCaller::new("ai", "AI", true);
        caller.approved_package = approved.map(str::to_owned);
        let (answer, heard) = mpsc::channel();
        let done = Box::new(move |result| answer.send(result).unwrap());
        host.submit(&caller, operation, json!({ "file": file }), done);
        cx.run_until_parked();
        heard.recv_timeout(Duration::from_secs(30)).unwrap()
    };
    let installed = || runtime.with_state(|state| state.plugins.contains_key("org.example.hello"));

    let review = ask("plugins.review", None, cx).unwrap();
    assert_eq!(review["change"], "install");
    assert!(!installed());

    let other = ask("plugins.install", Some("another digest"), cx).unwrap_err();
    assert_eq!(other.data, Some(json!({ "reason": "not_installed" })));
    assert!(!installed());

    ask("plugins.install", review["digest"].as_str(), cx).unwrap();
    assert!(installed());
    fs::remove_dir_all(&root).unwrap();
}

#[gpui::test]
async fn an_agents_script_runs_only_when_approved_and_is_unloaded_after(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let user = env::temp_dir().join(format!("hikari-agent-script-{}", process::id()));
    let _ = fs::remove_dir_all(&user);
    let workspace = cx.new(|_| WorkspaceEntity::new());
    workspace.update(cx, |ws, cx| {
        ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx)
    });
    let shared = cx.new(|cx| {
        let mut entity = SharedSessionEntity::new();
        entity.bind_workspace(&workspace, cx);
        entity
    });
    let runtime = cx.new(|cx| {
        let config = AutomationRuntimeConfig {
            helper_path: user.join("no-helper"),
            shipped_dir: user.join("shipped"),
            user_dir: Some(user.clone()),
            behind_drive: None,
        };
        AutomationRuntime::new(config, None, cx)
    });
    let _host = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace.clone()));
        cx.set_global(SharedSessionHandle(shared));
        cx.set_global(AutomationRuntimeHandle(runtime.clone()));
        install_api_host(Some(&user), cx)
    });
    let saved = user.join("ai").join("scripts").join("Fade.lua");
    let params = json!({ "name": "Fade", "script": "aegisub.register_macro()" });
    let mut agent = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Caller::default()
    };
    let mut call = cx.to_async();
    let waiting: StillWaiting = Arc::new(|| true);
    let refused = call_api(&agent, "automation.run", &params, &waiting, &mut call).await;
    assert_eq!(refused.unwrap_err().code, errors::NOT_GRANTED);
    assert!(!saved.exists());

    agent.script_approved = true;
    for _ in 0..2 {
        let ran = call_api(&agent, "automation.run", &params, &waiting, &mut call).await;
        let ran = ran.expect("the call ends though the script's helper can't start");
        assert_eq!(ran["outcome"], "failed");
        assert_eq!(ran["file"], "Fade.lua");
        assert_eq!(
            fs::read_to_string(&saved).unwrap(),
            "aegisub.register_macro()"
        );
        cx.run_until_parked();
        assert!(runtime.read_with(cx, |runtime, _| runtime.scripts().is_empty()));
    }
    let _ = fs::remove_dir_all(&user);
}

#[gpui::test]
fn only_who_sees_a_macros_document_hears_that_it_ran(cx: &mut TestAppContext) {
    let workspace = cx.new(|_| WorkspaceEntity::new());
    let (behind, active) = workspace.update(cx, |ws, cx| (ws.create_new(cx), ws.create_new(cx)));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let runtime = cx.update(|cx| {
        cx.set_global(WorkspaceHandle(workspace));
        let _host = install_api_host(None, cx);
        for (name, all_documents) in [("all", true), ("active tab only", false)] {
            let caller = Caller {
                id: name.to_owned(),
                all_documents,
                ..Caller::default()
            };
            let hearing = Arc::clone(&heard);
            with_api_host(cx, |api, _| {
                api.subscribe(
                    &caller,
                    ["macro.ran".to_owned()],
                    Box::new(move |event| {
                        let mut heard = hearing.lock().unwrap();
                        heard.push((name, event.data().clone()));
                    }),
                )
            });
        }
        let config = AutomationRuntimeConfig {
            helper_path: "/nowhere/helper".into(),
            shipped_dir: "/nowhere".into(),
            user_dir: None,
            behind_drive: None,
        };
        let runtime = cx.new(|cx| AutomationRuntime::new(config, None, cx));
        cx.set_global(AutomationRuntimeHandle(runtime.clone()));
        runtime
    });
    cx.run_until_parked();
    for (document, outcome) in [
        (behind, MacroOutcome::Applied),
        (active, MacroOutcome::Cancelled),
    ] {
        runtime.update(cx, |_, cx| {
            cx.emit(AutomationRuntimeEvent::RunFinished(Rc::new(FinishedRun {
                run: 1,
                outcome,
                message: String::new(),
                log: String::new(),
                script: "/scripts/blur.lua".to_owned(),
                macro_name: "Add blur".to_owned(),
                document: Some(document),
                dialogs: Vec::new(),
            })));
        });
        cx.run_until_parked();
    }
    let ran = |document: DocumentId, outcome: &str| {
        json!({
            "document": document.0,
            "file": "blur.lua",
            "macro": "Add blur",
            "outcome": outcome,
            "ok": outcome == "applied",
            "dialogs": [],
        })
    };
    assert_eq!(
        *heard.lock().unwrap(),
        [
            ("all", ran(behind, "applied")),
            ("all", ran(active, "cancelled")),
            ("active tab only", ran(active, "cancelled")),
        ]
    );
}
