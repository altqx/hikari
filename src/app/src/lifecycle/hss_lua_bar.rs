//! The bar that asks before a `.hss` runs its Lua, and the question in front of an export.

use std::collections::BTreeSet;
use std::path::Path;

use gpui::{App, BorrowAppContext as _};
use hikari_automation_ui::template_state::open_template_block;
use hikari_document::DocumentId;
use hikari_hss::{GeneratorFailure, HssBlock, HssId};
use hikari_hss_generate::LuaCodeId;
use hikari_hss_session::HssBinding;
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, InlineBarAction, InlineBarSeverity, InlineBarSpec,
    PushButtonKind, WaitingLua, WorkspaceHandle, allow_hss_lua, allow_hss_lua_codes,
    close_hss_lua_bar, generated_lines, hss_lua_codes, install_hss_lua, is_hss_lua_bar_closed,
    waiting_hss_lua,
};
use hikari_tools_ui::hss_export::Answered;
use serde_json::Value;

use super::dialog_window::{tr, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::trust_question::ask_to_trust;
use crate::document_commands::document_to_save;
use crate::projects;

/// Allows the Lua of the document as it is now.
pub(crate) const RUN_TEMPLATES: &str = "app.hss.run_templates";
/// Asks whether the Lua of the document may run.
const ASK_ABOUT_LUA: &str = "app.hss.ask_about_lua";
const TRUST_FOLDER: &str = "app.hss.trust_folder";
const CLOSE_BAR: &str = "app.hss.close_templates_bar";
/// Opens the Template editor on `block`, or on the first template of the active karaoke Line.
pub(crate) const EDIT_TEMPLATE: &str = "app.hss.edit_template";

/// Lines can be there without the Lua: from an earlier run, or from the compiled `.ass`.
fn misses_lines(id: DocumentId, cx: &App) -> bool {
    generated_lines(id, cx).is_some_and(|view| {
        view.failures().any(|(source, failed)| {
            failed.failure == GeneratorFailure::LuaNotAllowed
                && view.lines.get(source).is_none_or(Vec::is_empty)
        })
    })
}

fn text(id: DocumentId, waiting: WaitingLua, cx: &App) -> String {
    let misses_lines = misses_lines(id, cx);
    let (key, count) = match (waiting.templates, waiting.graphs) {
        (0, graphs) if misses_lines => ("hss-bar-graphs", graphs),
        (0, graphs) => ("hss-bar-graphs-waiting", graphs),
        (templates, 0) if misses_lines => ("hss-bar-templates", templates),
        (templates, 0) => ("hss-bar-templates-waiting", templates),
        _ if misses_lines => return tr(cx, "hss-bar-templates-and-graphs").to_string(),
        _ => return tr(cx, "hss-bar-templates-and-graphs-waiting").to_string(),
    };
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    tr_count(cx, key, count, &[]).to_string()
}

fn run_label(waiting: WaitingLua) -> &'static str {
    match (waiting.templates, waiting.graphs) {
        (0, _) => "hss-bar-run-graphs",
        (_, 0) => "hss-bar-run-templates",
        _ => "hss-bar-run-templates-and-graphs",
    }
}

pub(super) fn lua_bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let waiting = waiting_hss_lua(id, cx).filter(|_| !is_hss_lua_bar_closed(id, cx))?;
    let button = |label, kind, command| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind,
        enabled: true,
        command: BarCommand::new(command),
    };
    let mut actions = vec![button(
        run_label(waiting),
        PushButtonKind::Primary,
        RUN_TEMPLATES,
    )];
    if folder_of(id, cx).is_some() {
        let label = "project-trust-folder-ask";
        actions.push(button(label, PushButtonKind::Normal, TRUST_FOLDER));
    }
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text: text(id, waiting, cx),
        progress: None,
        actions,
        close: Some(BarCommand::new(CLOSE_BAR)),
    })
}

fn folder_of(id: DocumentId, cx: &App) -> Option<&Path> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace.destination(id)?.parent()
}

fn ask_to_trust_folder(id: DocumentId, cx: &mut App) {
    if let Some(folder) = folder_of(id, cx).map(Path::to_path_buf) {
        ask_to_trust(&folder, cx);
    }
}

/// Asks before `id` is compiled, when some of its Lua may not run yet. `then` hears whether all may.
pub(crate) fn ask_before_compile(id: DocumentId, then: Answered, cx: &mut App) {
    let Some(waiting) = waiting_hss_lua(id, cx) else {
        then(true, cx);
        return;
    };
    let message = Message {
        id: "hssRunLua",
        severity: Severity::Warning,
        title: tr(cx, "hss-run-lua-title"),
        text: format!("{} {}", text(id, waiting, cx), tr(cx, "hss-run-lua-text")).into(),
        detail: Vec::new(),
        accept: tr(cx, run_label(waiting)),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let asked = hss_lua_codes(id, cx);
    let answered = move |yes: bool, cx: &mut App| take_answer(id, asked, yes, then, cx);
    ask(message, Box::new(answered), cx);
}

/// A yes is for the Lua that was asked about. When the file holds other Lua by now, it asks again.
fn take_answer(
    id: DocumentId,
    asked: BTreeSet<LuaCodeId>,
    yes: bool,
    then: Answered,
    cx: &mut App,
) {
    if yes {
        allow_hss_lua_codes(id, asked, cx);
        ask_before_compile(id, then, cx);
    } else {
        then(false, cx);
    }
}

fn template_of_active_line(id: DocumentId, cx: &App) -> Option<HssId> {
    let session = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = session.session(id, cx)?;
    let binding = HssBinding::of(session.document())?;
    let karaoke = binding.karaoke_block(session.selection().active?)?;
    binding.blocks().find_map(|block| match block {
        HssBlock::Template(template) if karaoke.shown_styles().any(|s| template.replaces(s)) => {
            Some(template.id.clone())
        }
        _ => None,
    })
}

pub(super) fn register(cx: &mut App) {
    install_hss_lua(projects::trusted, cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(EDIT_TEMPLATE, |args, window, cx| {
            let block = match args.get("block").and_then(Value::as_str) {
                Some(block) => HssId::parse(block).ok(),
                None => template_of_active_line(document_to_save(window.as_deref(), cx)?, cx),
            };
            let block = block.ok_or_else(|| CommandError::InvalidArgs("no template".into()))?;
            open_template_block(block, cx);
            Ok(Value::Null)
        });
        for (command, run) in [
            (RUN_TEMPLATES, allow_hss_lua as fn(DocumentId, &mut App)),
            (ASK_ABOUT_LUA, |id, cx| {
                ask_before_compile(id, Box::new(|_, _| {}), cx);
            }),
            (TRUST_FOLDER, ask_to_trust_folder),
            (CLOSE_BAR, close_hss_lua_bar),
        ] {
            reg.register_handler(command, move |_, window, cx| {
                run(document_to_save(window.as_deref(), cx)?, cx);
                Ok(Value::Null)
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::fs;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{Command, DraftChange, SubtitleDocument};
    use hikari_hss_session::edit_hss;
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, SettingsHandle, hss_lua_saved};
    use hikari_subtitle::{Line, SharedLine};
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::background_save::tests::Desk;

    const KARAOKE: &str = "HikariSub Source 1\n\n[style Romaji]\nfont: 60 Arial\n\n\
        [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\n~ 0 hi\n\n\
        [template t5k2m7qa]\nclass: syl\nstyle: Romaji\nbody:\n  {\\frz!syl.i!}\n";

    fn open(desk: &Desk, name: &str, cx: &mut App) -> DocumentId {
        let args = json!({ "file": desk.folder.join(name) });
        CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
        desk.workspace.read(cx).active_document().unwrap()
    }

    fn run(
        desk: &Desk,
        id: DocumentId,
        edit: impl FnOnce(&mut SubtitleDocument) -> bool,
        cx: &mut App,
    ) {
        let session = desk.workspace.read(cx).session_entity(id).unwrap();
        session.update(cx, |session, cx| {
            let revision = session.session().revision();
            let command = Command::new("Edit", revision, BTreeSet::new(), true, edit);
            session.run(command, cx).unwrap();
        });
    }

    fn set_body(desk: &Desk, id: DocumentId, body: &str, cx: &mut App) {
        let edit = |doc: &mut SubtitleDocument| {
            let changed = edit_hss(doc, |hss| {
                for block in &mut hss.blocks {
                    if let HssBlock::Template(template) = block {
                        template.body = vec![body.to_owned()];
                        template.meta.edited = true;
                    }
                }
                Ok::<_, Infallible>(())
            });
            changed.is_ok()
        };
        run(desk, id, edit, cx);
    }

    fn set_actor(desk: &Desk, id: DocumentId, actor: &str, cx: &mut App) {
        let edit = |doc: &mut SubtitleDocument| {
            let line = doc.lines().next().unwrap();
            let line = Line {
                actor: actor.into(),
                ..Line::clone(line)
            };
            doc.replace_line(SharedLine::new(line))
        };
        run(desk, id, edit, cx);
    }

    #[gpui::test]
    fn a_file_asks_once_for_its_lua_and_again_when_others_change_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let desk = Desk::new("hss-lua", cx);
            fs::write(desk.folder.join("ep.hss"), KARAOKE).unwrap();
            fs::write(desk.folder.join("copy.hss"), KARAOKE).unwrap();
            let asks = |id, cx: &App| lua_bar(id, cx).is_some();

            let id = open(&desk, "ep.hss", cx);
            assert!(asks(id, cx));
            CommandRegistry::dispatch_global(RUN_TEMPLATES, &Value::Null, None, cx).unwrap();
            assert!(!asks(id, cx));

            set_body(&desk, id, "{\\frz!os.exit()!}", cx);
            assert!(asks(id, cx), "the code changed");
            set_body(&desk, id, "{\\frz!syl.i!}", cx);
            assert!(!asks(id, cx), "it is the allowed code again");

            let copy = open(&desk, "copy.hss", cx);
            assert!(asks(copy, cx), "a yes is for one file");
            CommandRegistry::dispatch_global(CLOSE_BAR, &Value::Null, None, cx).unwrap();
            assert!(!asks(copy, cx));
            assert!(waiting_hss_lua(copy, cx).is_some(), "closing isn't a yes");

            desk.workspace.update(cx, |ws, cx| ws.close(id, cx));
            let again = open(&desk, "ep.hss", cx);
            assert!(!asks(again, cx), "remembered");
            desk.workspace.update(cx, |ws, cx| ws.close(again, cx));
            fs::write(
                desk.folder.join("ep.hss"),
                KARAOKE.replace("syl.i", "os.exit()"),
            )
            .unwrap();
            let other = open(&desk, "ep.hss", cx);
            assert!(asks(other, cx), "changed outside");
        });
    }

    #[gpui::test]
    fn an_actor_that_becomes_part_of_the_code_asks_again(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let desk = Desk::new("hss-lua-actor", cx);
            let file = KARAOKE.replace("!syl.i!", "!fx(\"$actor\")!");
            fs::write(desk.folder.join("ep.hss"), file).unwrap();
            let id = open(&desk, "ep.hss", cx);
            allow_hss_lua(id, cx);
            assert!(waiting_hss_lua(id, cx).is_none());

            set_actor(&desk, id, "Mai", cx);
            assert!(waiting_hss_lua(id, cx).is_some());
            assert!(lua_bar(id, cx).is_some());
            allow_hss_lua(id, cx);
            assert!(waiting_hss_lua(id, cx).is_none());

            let session = desk.workspace.read(cx).session_entity(id).unwrap();
            session.update(cx, |session, cx| {
                let line = session.document().lines().next().unwrap().id;
                let typed = DraftChange {
                    actor: Some(b"Ren".to_vec()),
                    ..DraftChange::default()
                };
                assert!(session.edit_draft(line, &typed, cx));
            });
            assert!(waiting_hss_lua(id, cx).is_some(), "typed, not committed");
            allow_hss_lua(id, cx);
            session.update(cx, |session, cx| assert!(session.commit_draft(cx)));
            assert!(waiting_hss_lua(id, cx).is_none(), "the same code");
        });
    }

    #[test]
    fn the_button_names_all_that_it_allows() {
        let label = |templates, graphs| run_label(WaitingLua { templates, graphs });
        assert_eq!(label(2, 0), "hss-bar-run-templates");
        assert_eq!(label(0, 1), "hss-bar-run-graphs");
        assert_eq!(label(2, 1), "hss-bar-run-templates-and-graphs");
    }

    #[gpui::test]
    fn a_yes_covers_only_what_was_asked_and_a_trusted_folder_isnt_one(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let desk = Desk::new("hss-lua-asked", cx);
            fs::write(desk.folder.join("ep.hss"), KARAOKE).unwrap();
            let id = open(&desk, "ep.hss", cx);

            install_hss_lua(|_, _| true, cx);
            assert!(waiting_hss_lua(id, cx).is_none());
            hss_lua_saved(id, cx);
            install_hss_lua(|_, _| false, cx);
            assert!(waiting_hss_lua(id, cx).is_some(), "the folder was trusted");

            let may_run = Rc::new(Cell::new(None));
            let then = |heard: &Rc<Cell<Option<bool>>>| -> Answered {
                let heard = Rc::clone(heard);
                Box::new(move |yes, _| heard.set(Some(yes)))
            };
            let asked = hss_lua_codes(id, cx);
            set_body(&desk, id, "{\\frz!os.exit()!}", cx);
            take_answer(id, asked.clone(), true, then(&may_run), cx);
            assert_eq!(may_run.get(), None, "other code asks again");
            assert!(waiting_hss_lua(id, cx).is_some());
            set_body(&desk, id, "{\\frz!syl.i!}", cx);
            take_answer(id, asked, true, then(&may_run), cx);
            assert_eq!(may_run.get(), Some(true));
        });
    }
}
