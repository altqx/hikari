use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::App;
use hikari_ai::plugin_tools::{PluginToolAnswer, PluginToolEntry, PluginTools, plugin_tool_name};
use hikari_ai::{ApiError, api_errors};
use hikari_api::registry::errors;
use hikari_plugin_runtime::process::RunRefusal;
use hikari_plugins_ui::{
    AiToolRefusal, ManagedPluginSnapshot, PluginRuntimeGlobal, on_plugins_changed, run_ai_tool,
};
use serde_json::Value;

use super::PluginMcpUser;

/// Offers the AI tools of the running plugins to the Agent and runs what it calls.
pub(super) fn install(cx: &mut App) {
    let Some(user) = cx.try_global::<PluginMcpUser>() else {
        return;
    };
    let tools = user.0.plugin_tools().clone();
    let (calls, mut called) = unbounded();
    tools.set_run(Arc::new(move |tool, arguments, answer| {
        if let Err(closed) = calls.unbounded_send((tool, arguments, answer)) {
            let (tool, _, answer) = closed.into_inner();
            answer(Err(isnt_running(&tool)));
        }
    }));
    cx.spawn(async move |cx| {
        while let Some((tool, arguments, answer)) = called.next().await {
            cx.update(|cx| run(tool, arguments, answer, cx));
        }
    })
    .detach();
    offer(&tools, cx);
    if let Some(watch) = on_plugins_changed(cx, move |cx| offer(&tools, cx)) {
        watch.detach();
    }
}

fn offer(tools: &PluginTools, cx: &App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() else {
        return;
    };
    tools.set_tools(rt.with_state(|st| {
        let mut running: Vec<_> = st.plugins.values().filter(|p| st.runs(p)).collect();
        running.sort_by_cached_key(|plugin| plugin.name.to_lowercase());
        running.into_iter().flat_map(entries).collect()
    }));
}

fn entries(plugin: &ManagedPluginSnapshot) -> impl Iterator<Item = PluginToolEntry> {
    let declared = plugin.manifest.ai_tools.iter();
    declared.map(|tool| PluginToolEntry {
        plugin: plugin.id.clone(),
        plugin_name: plugin.name.clone(),
        english_plugin_name: plugin.manifest.english_name.clone(),
        command: tool.command.clone(),
        name: plugin_tool_name(&plugin.id, &tool.command),
        description: tool.description.clone(),
        parameters: tool.parameters.clone(),
        result: tool.result.clone(),
        declared_read_only: tool.read,
        trusted: plugin.trust_tool_marks,
    })
}

fn isnt_running(tool: &PluginToolEntry) -> ApiError {
    let message = format!("{} isn't running.", tool.plugin_name);
    ApiError::new(api_errors::UNAVAILABLE, message)
}

fn refusal(tool: &PluginToolEntry, why: AiToolRefusal) -> ApiError {
    let plugin = &tool.plugin_name;
    match why {
        AiToolRefusal::NotOn => ApiError::new(api_errors::NOT_FOUND, format!("{plugin} isn't on.")),
        AiToolRefusal::Unmet(reason) => ApiError::new(
            api_errors::REFUSED,
            format!("{} can't run now: {reason}", tool.command),
        ),
        AiToolRefusal::Run(RunRefusal::QueueFull) => {
            ApiError::new(errors::BUSY, format!("{plugin} can't take more work now."))
        }
        AiToolRefusal::Run(RunRefusal::Held | RunRefusal::NotRunning) => isnt_running(tool),
    }
}

fn run(tool: PluginToolEntry, arguments: Value, answer: PluginToolAnswer, cx: &mut App) {
    let answer = Rc::new(Cell::new(Some(answer)));
    let (later, name) = (answer.clone(), tool.plugin_name.clone());
    let done = move |result: Result<Value, String>, _: &mut App| {
        if let Some(answer) = later.take() {
            answer(result.map_err(|error| {
                ApiError::new(api_errors::UNAVAILABLE, format!("{name}: {error}"))
            }));
        }
    };
    let started = run_ai_tool(
        &tool.plugin,
        &tool.command,
        arguments,
        tool.read_only(),
        Box::new(done),
        cx,
    );
    if let Err(why) = started
        && let Some(answer) = answer.take()
    {
        answer(Err(refusal(&tool, why)));
    }
}
