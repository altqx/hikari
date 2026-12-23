use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Entity, Global, Window};
use hikari_automation::{
    AutomationMacroExecutor, MacroRunSummary, MacroSelector, SharedLuaTrust, is_builtin_script,
};
use hikari_document::DocumentSession;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionEntity,
    ServiceRegistryGlobal, SharedSessionHandle, WorkspaceHandle, command_window,
    commit_pending_edits, lua_trust,
};
use serde_json::{Value, json};

use crate::template_panel::register_template_panel;
use crate::template_state::set_up_template_editor;

pub const COMMAND_AUTOMATION_RUN_MACRO: &str = "automation.run_macro";
pub const COMMAND_KARAOKE_APPLY_TEMPLATE: &str = "karaoke.apply_template";

/// Global runtime backing `automation.run_macro` and `karaoke.apply_template` shell commands.
pub struct AutomationCommandsGlobal {
    pub executor: Arc<AutomationMacroExecutor>,
    pub default_templater: Option<PathBuf>,
}

impl Global for AutomationCommandsGlobal {}

fn summary_to_json(summary: &MacroRunSummary) -> Value {
    json!({
        "macro": summary.macro_name,
        "lines_before": summary.lines_before,
        "lines_after": summary.lines_after,
        "revision": summary.revision,
        "generated_fx_lines": summary.generated_fx_lines,
    })
}

fn document_for(
    command_id: &str,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Entity<DocumentSessionEntity>, CommandError> {
    command_window(window, cx)
        .zip(cx.try_global::<WorkspaceHandle>())
        .and_then(|(window, workspace)| workspace.0.read(cx).active_session_in(window))
        .ok_or_else(|| CommandError::Execution(format!("{command_id} requires an active document")))
}

fn is_templater(script: &str, default_templater: Option<&Path>) -> bool {
    is_builtin_script(script)
        || default_templater.is_some_and(|templater| {
            match (Path::new(script).canonicalize(), templater.canonicalize()) {
                (Ok(script), Ok(templater)) => script == templater,
                _ => Path::new(script) == templater,
            }
        })
}

fn check_templater_may_run(
    trust: &SharedLuaTrust,
    session: &DocumentSession,
) -> Result<(), CommandError> {
    if trust.borrow().templater_may_run_with_draft(session) {
        Ok(())
    } else {
        Err(CommandError::Execution(
            "the document's templates hold Lua code that the user hasn't allowed to run".to_owned(),
        ))
    }
}

fn apply_template(
    executor: &AutomationMacroExecutor,
    script: &Path,
    trust: &SharedLuaTrust,
    session: &mut DocumentSession,
) -> Result<MacroRunSummary, CommandError> {
    check_templater_may_run(trust, session)?;
    executor
        .apply_karaoke_template(script, session)
        .map_err(|err| CommandError::Execution(err.to_string()))
}

fn dispatch_run_macro(
    args: &Value,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let script = args
        .get("script")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CommandError::Execution("missing required `script` path".to_owned()))?;
    let macro_name = args
        .get("macro")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let macro_index = args
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok());
    let selector = match (macro_name, macro_index) {
        (Some(name), _) => MacroSelector::Name(name),
        (None, Some(idx)) => MacroSelector::Index(idx),
        (None, None) => MacroSelector::First,
    };

    let (executor, runs_templater) = cx
        .try_global::<AutomationCommandsGlobal>()
        .map(|g| {
            (
                Arc::clone(&g.executor),
                is_templater(script, g.default_templater.as_deref()),
            )
        })
        .ok_or_else(|| {
            CommandError::Execution("automation commands runtime is not installed".to_owned())
        })?;
    commit_pending_edits(cx);
    let session = document_for(COMMAND_AUTOMATION_RUN_MACRO, window, cx)?;
    let trust = lua_trust(cx);
    if runs_templater {
        check_templater_may_run(&trust, session.read(cx).session())?;
    }
    let summary = session
        .update(cx, |entity, cx| {
            entity.update_session(cx, |doc_session| {
                executor.run_macro(Path::new(script), selector, doc_session)
            })
        })
        .map_err(|err| CommandError::Execution(err.to_string()))?;
    Ok(summary_to_json(&summary))
}

fn dispatch_apply_template(
    args: &Value,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let (executor, default_templater) = cx
        .try_global::<AutomationCommandsGlobal>()
        .map(|g| (Arc::clone(&g.executor), g.default_templater.clone()))
        .ok_or_else(|| {
            CommandError::Execution("automation commands runtime is not installed".to_owned())
        })?;
    let script_path = match args
        .get("script")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(path) => PathBuf::from(path),
        None => default_templater.ok_or_else(|| {
            CommandError::Execution(
                "missing `script` path and no default karaoke templater configured".to_owned(),
            )
        })?,
    };
    commit_pending_edits(cx);
    let session = document_for(COMMAND_KARAOKE_APPLY_TEMPLATE, window, cx)?;
    let trust = lua_trust(cx);
    let summary = session.update(cx, |entity, cx| {
        entity.update_session(cx, |doc_session| {
            apply_template(&executor, &script_path, &trust, doc_session)
        })
    })?;
    Ok(summary_to_json(&summary))
}

/// Installs [`AutomationCommandsGlobal`] wired to [`ServiceRegistryGlobal`] font/outline seams and
/// registers `automation.run_macro` and `karaoke.apply_template` on [`CommandRegistry`].
pub fn register_automation_commands(
    helper_path: PathBuf,
    shared_include: PathBuf,
    default_templater: Option<PathBuf>,
    cx: &mut App,
) {
    let (text_measure, glyph_outlines) = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|services| {
            (
                Some(Arc::clone(services.text_measure())),
                Some(Arc::clone(services.glyph_outlines())),
            )
        })
        .unwrap_or((None, None));
    set_up_template_editor(helper_path.clone(), shared_include.clone(), cx);
    register_template_panel(cx);
    let executor = Arc::new(
        AutomationMacroExecutor::new(helper_path, shared_include)
            .with_text_measure(text_measure)
            .with_glyph_outlines(glyph_outlines),
    );
    let executor_on_quit = Arc::clone(&executor);
    cx.set_global(AutomationCommandsGlobal {
        executor,
        default_templater,
    });
    cx.on_app_quit(move |_cx| {
        executor_on_quit.shutdown();
        async {}
    })
    .detach();

    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(COMMAND_AUTOMATION_RUN_MACRO, |args, window, cx| {
            dispatch_run_macro(args, window.as_deref(), cx)
        });
        registry.register_handler(COMMAND_KARAOKE_APPLY_TEMPLATE, |args, window, cx| {
            dispatch_apply_template(args, window.as_deref(), cx)
        });
        let active_doc = |cx: &App| {
            let has_doc = cx
                .try_global::<SharedSessionHandle>()
                .and_then(|handle| handle.0.read(cx).active_session())
                .is_some();
            if has_doc {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        };
        registry.set_availability(COMMAND_AUTOMATION_RUN_MACRO, active_doc);
        registry.set_availability(COMMAND_KARAOKE_APPLY_TEMPLATE, active_doc);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;

    fn song(template: &str) -> DocumentSession {
        DocumentSession::from_loaded(load_ass(
            format!(
                "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                 Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{template}\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\k50}}ki{{\\k50}}ra\n"
            )
            .as_bytes(),
        ))
    }

    #[test]
    fn the_apply_command_runs_lua_only_in_a_trusted_document() {
        let executor = AutomationMacroExecutor::new("no-helper", "no-include");
        let script = Path::new("no-templater.lua");
        let trust = SharedLuaTrust::default();
        let refused = |session: &mut DocumentSession| {
            let CommandError::Execution(why) =
                apply_template(&executor, script, &trust, session).unwrap_err()
            else {
                panic!("not an execution error");
            };
            why.contains("hasn't allowed")
        };

        assert!(!refused(&mut song("{\\fad(100,100)}")));
        let mut lua = song("{\\frz!syl.i!}");
        assert!(refused(&mut lua));
        trust.borrow_mut().trust(&lua);
        assert!(!refused(&mut lua));
        assert!(refused(&mut song("{\\frz!syl.i!}")));
    }
}
