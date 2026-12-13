use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_automation::{AutomationMacroExecutor, MacroRunSummary, MacroSelector};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, ServiceRegistryGlobal, SharedSessionHandle,
};
use serde_json::{Value, json};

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

fn active_session(
    command_id: &str,
    cx: &App,
) -> Result<gpui::Entity<hikari_shell::DocumentSessionEntity>, CommandError> {
    cx.try_global::<SharedSessionHandle>()
        .and_then(|handle| handle.0.read(cx).active_session())
        .ok_or_else(|| CommandError::Execution(format!("{command_id} requires an active document")))
}

fn dispatch_run_macro(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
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

    let executor = cx
        .try_global::<AutomationCommandsGlobal>()
        .map(|g| Arc::clone(&g.executor))
        .ok_or_else(|| {
            CommandError::Execution("automation commands runtime is not installed".to_owned())
        })?;
    let session = active_session(COMMAND_AUTOMATION_RUN_MACRO, cx)?;
    let summary = session
        .update(cx, |entity, cx| {
            entity.update_session(cx, |doc_session| {
                executor.run_macro(Path::new(script), selector, doc_session)
            })
        })
        .map_err(|err| CommandError::Execution(err.to_string()))?;
    Ok(summary_to_json(&summary))
}

fn dispatch_apply_template(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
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
    let session = active_session(COMMAND_KARAOKE_APPLY_TEMPLATE, cx)?;
    let summary = session
        .update(cx, |entity, cx| {
            entity.update_session(cx, |doc_session| {
                executor.apply_karaoke_template(&script_path, doc_session)
            })
        })
        .map_err(|err| CommandError::Execution(err.to_string()))?;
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
        registry.register_handler(COMMAND_AUTOMATION_RUN_MACRO, |args, _window, cx| {
            dispatch_run_macro(args, cx)
        });
        registry.register_handler(COMMAND_KARAOKE_APPLY_TEMPLATE, |args, _window, cx| {
            dispatch_apply_template(args, cx)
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
