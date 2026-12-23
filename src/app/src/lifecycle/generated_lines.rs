//! Bake, Reroll and Remove for the generated Lines of an open `.hss`, and the Bake bar.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, BorrowAppContext as _, Entity, FocusHandle, Global, Keystroke, SharedString, Window,
};
use hikari_document::{Command, CommandRefusal, DocumentId, Selection, SubtitleDocument};
use hikari_hss::{CURRENT_ENGINE, HssBlock};
use hikari_hss_generate::uses_chance;
use hikari_hss_session::{
    Baked, GeneratedEditError, GeneratedView, HssBinding, bake, bake_all, remove_effects, reroll,
    reroll_all, update_rules,
};
use hikari_panel_grid::context_menu::{
    BAKE_GENERATED as BAKE, EDIT_EFFECT as EDIT, GeneratorKind, REMOVE_EFFECT as REMOVE,
    REROLL_GENERATED as REROLL,
};
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandError, CommandRegistry, DocumentSessionEntity,
    InlineBarAction, InlineBarSeverity, InlineBarSpec, LogNoticeRequest, LogSeverity,
    PushButtonKind, ToastButton, ToastHandle, ToastLevel, WorkspaceHandle, command_window,
    escape_is_free, generated_lines, inline_bar_order, post_notice, register_inline_bar_source,
    shell_window_of,
};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use super::dialog_window::{tr, tr_args, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};

const BAKE_ALL: &str = "GLOBAL_BAKE_ALL_GENERATED_LINES";
const REROLL_ALL: &str = "GLOBAL_REROLL_ALL_GENERATED_LINES";
const UPDATE_RULES: &str = "GLOBAL_UPDATE_GENERATED_LINE_RULES";
const ASK_BAKE: &str = "hss.generated.ask_bake";
const BAKE_ASKED: &str = "hss.generated.bake_asked";
const CLOSE_BAR: &str = "hss.generated.close_bar";

/// The key press that a generated Line refused.
#[derive(Clone)]
struct Asked {
    document: DocumentId,
    source: LineId,
    index: Option<usize>,
    then: Then,
    focus: Option<FocusHandle>,
}

#[derive(Clone)]
enum Then {
    Run(String),
    Press(Keystroke),
    Nothing,
}

#[derive(Default)]
struct BakeBars(HashMap<WindowId, Asked>);

impl Global for BakeBars {}

pub(super) struct Open {
    pub(super) id: DocumentId,
    pub(super) session: Entity<DocumentSessionEntity>,
}

pub(super) fn open_in(window: Option<&Window>, cx: &mut App) -> Result<Open, CommandError> {
    let shell = command_window(window, cx);
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let open = shell.zip(workspace).and_then(|(shell, workspace)| {
        let id = workspace.active_in(shell)?;
        let session = workspace.session_entity(id)?;
        Some(Open { id, session })
    });
    open.ok_or_else(|| CommandError::Execution("no active document".into()))
}

fn sources_in(open: &Open, cx: &App) -> Vec<LineId> {
    let session = open.session.read(cx);
    let Some(binding) = HssBinding::of(session.document()) else {
        return Vec::new();
    };
    let view = generated_lines(open.id, cx).unwrap_or_default();
    let is_source = |line: &LineId| {
        binding
            .hss_id(*line)
            .is_some_and(|id| view.sources.contains_key(&id))
            || !binding.generator_blocks(*line).is_empty()
    };
    let selection = session.selection();
    let active = selection
        .active
        .filter(|line| !selection.selected.contains(line));
    let lines = selection.selected.iter().copied().chain(active);
    lines.filter(is_source).collect()
}

/// The sources with a block that `wanted` takes.
fn sources_with(open: &Open, cx: &App, wanted: impl Fn(&HssBlock) -> bool) -> Vec<LineId> {
    let mut sources = sources_in(open, cx);
    if let Some(binding) = HssBinding::of(open.session.read(cx).document()) {
        let has = |line: &LineId| binding.generator_blocks(*line).into_iter().any(&wanted);
        sources.retain(has);
    }
    sources
}

fn is_effect(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Effect(_) | HssBlock::Motion(_))
}

/// The command that opens the tool of the active Line's block, which shows the block's settings.
fn editor_of(open: &Open, cx: &App) -> Option<(&'static str, Value)> {
    let session = open.session.read(cx);
    let binding = HssBinding::of(session.document())?;
    let blocks = binding.generator_blocks(session.selection().active?);
    let kind = blocks.into_iter().find_map(GeneratorKind::of)?;
    match kind {
        GeneratorKind::Gradient => Some(("VIDEO_TOOL_GRADIENT", Value::Null)),
        GeneratorKind::Layers => Some(("GLOBAL_BLUR_AND_GLOW_LAYERS", Value::Null)),
        GeneratorKind::Motion => Some(("GLOBAL_APPLY_MOTION_DATA", json!({ "edit": true }))),
        GeneratorKind::Graph => Some(("GLOBAL_NODE_EFFECTS", Value::Null)),
        GeneratorKind::Frames | GeneratorKind::Template => None,
    }
}

/// Runs `edit` as one undo step called `name`.
pub(super) fn change<T>(
    open: &Open,
    name: &str,
    cx: &mut App,
    edit: impl FnOnce(&mut SubtitleDocument) -> Result<T, GeneratedEditError>,
) -> Option<T> {
    let name = tr(cx, name);
    let mut done = None;
    let run = open.session.update(cx, |session, cx| {
        let revision = session.session().revision();
        let touches = Default::default();
        let command = Command::new(name.as_bytes().to_vec(), revision, touches, true, |doc| {
            let result = edit(doc);
            let is_done = result.is_ok();
            done = Some(result);
            is_done
        });
        session.run(command, cx)
    });
    match (done, run) {
        (Some(Ok(done)), Ok(())) => Some(done),
        (Some(Err(why)), _) => {
            tell_refused(open, &why, cx);
            None
        }
        (_, Err(CommandRefusal::ReadOnly | CommandRefusal::Protected)) => {
            tell_refused(open, &GeneratedEditError::ReadOnly, cx);
            None
        }
        (_, _) => None,
    }
}

fn tell_refused(open: &Open, why: &GeneratedEditError, cx: &mut App) {
    let row = |line: LineId, cx: &App| {
        let row = open.session.read(cx).document().row(line);
        [("line", row.map_or(0, |row| row + 1).to_string())]
    };
    let text = match why {
        GeneratedEditError::Included(line) => {
            tr_args(cx, "hss-generated-included", &row(*line, cx))
        }
        GeneratedEditError::NothingGenerated(line) => {
            tr_args(cx, "hss-generated-nothing", &row(*line, cx))
        }
        GeneratedEditError::NotMade(_) => tr(cx, "hss-generated-not-ready"),
        GeneratedEditError::ReadOnly | GeneratedEditError::NotHss => {
            tr(cx, "hss-generated-read-only")
        }
        GeneratedEditError::Id(_) => tr(cx, "hss-generated-no-seed"),
    };
    let title = tr(cx, "hss-generated-lines");
    let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, text);
    notice.window = crate::document_commands::window_of(open.id, cx);
    post_notice(cx, notice);
}

fn view_of(open: &Open, cx: &App) -> GeneratedView {
    generated_lines(open.id, cx).unwrap_or_default()
}

fn bake_lines(open: &Open, sources: &[LineId], cx: &mut App) -> Option<Baked> {
    let view = view_of(open, cx);
    change(open, "hss-generated-bake", cx, |doc| {
        bake(doc, &view, sources)
    })
}

fn bake_every_line(open: &Open, cx: &mut App) -> usize {
    let view = view_of(open, cx);
    let baked = change(open, "hss-generated-bake-all", cx, |doc| {
        bake_all(doc, &view)
    });
    let Some(baked) = baked else {
        return 0;
    };
    tell_baked(open, &baked, cx);
    baked.line_count()
}

fn tell_baked(open: &Open, baked: &Baked, cx: &mut App) {
    let counted = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let title = tr_count(cx, "hss-baked-lines", counted(baked.line_count()), &[]);
    let text = match baked.left {
        0 => SharedString::default(),
        left => tr_count(cx, "hss-baked-left", counted(left), &[]),
    };
    tell_with_undo(open, title, text, cx);
}

/// Says that the last undo step was done, with a button that takes it back.
pub(super) fn tell_with_undo(open: &Open, title: SharedString, text: SharedString, cx: &mut App) {
    let toasts = cx.try_global::<ToastHandle>();
    let Some(toasts) = toasts.map(|toasts| toasts.0.clone()) else {
        return;
    };
    let step = open.session.read(cx).session().history_cursor();
    let session = open.session.downgrade();
    let undo = ToastButton::new(
        "hss-generated-undo",
        Some(Arc::new(move |cx: &mut App| {
            let _ = session.update(cx, |session, cx| {
                if session.session().history_cursor() == step {
                    session.undo(cx);
                }
            });
        })),
    );
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Success, title, text, vec![undo], cx);
    });
}

fn ask_to_update_rules(open: Open, cx: &mut App) {
    let question = Message {
        id: "hssUpdateRules",
        severity: Severity::Info,
        title: tr(cx, "hss-update-rules-title"),
        text: tr(cx, "hss-update-rules-text"),
        detail: Vec::new(),
        accept: tr(cx, "hss-update-rules"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Accept,
        destructive: false,
    };
    let answered = move |update: bool, cx: &mut App| {
        if update {
            change(&open, "hss-update-rules-title", cx, update_rules);
        }
    };
    ask(question, Box::new(answered), cx);
}

fn asked_in(window: WindowId, cx: &App) -> Option<&Asked> {
    let asked = cx.try_global::<BakeBars>()?.0.get(&window)?;
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session_entity(asked.document)?.read(cx);
    let is_there = workspace.active_in(window) == Some(asked.document)
        && session.selection().active == Some(asked.source);
    is_there.then_some(asked)
}

fn bake_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    if asked_in(window, cx).is_none() {
        return Vec::new();
    }
    vec![InlineBarSpec {
        key: "hss-bake-bar".into(),
        severity: InlineBarSeverity::Info,
        icon_role: Some("bake".into()),
        text: tr(cx, "hss-bake-bar").to_string(),
        progress: None,
        actions: vec![InlineBarAction {
            icon_role: None,
            label: tr(cx, "hss-generated-bake").to_string(),
            kind: PushButtonKind::Primary,
            enabled: true,
            command: BarCommand::new(BAKE_ASKED),
        }],
        close: Some(BarCommand::new(CLOSE_BAR)),
    }]
}

fn then_of(args: &Value) -> Then {
    let named = |key| args.get(key).and_then(Value::as_str);
    if let Some(command) = named("then") {
        return Then::Run(command.to_owned());
    }
    match named("key").map(Keystroke::parse) {
        Some(Ok(key)) => Then::Press(Keystroke {
            key_char: named("text").map(str::to_owned),
            ..key
        }),
        _ => Then::Nothing,
    }
}

fn ask_bake(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let open = open_in(window.as_deref(), cx)?;
    let Some(shell) = command_window(window.as_deref(), cx) else {
        return Ok(json!({ "asked": false }));
    };
    let line = args.get("line").and_then(Value::as_u64).map(LineId);
    let source = line.ok_or_else(|| CommandError::Execution("no line".into()))?;
    let asked = Asked {
        document: open.id,
        source,
        index: args
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok()),
        then: then_of(args),
        focus: window.and_then(|window| window.focused(cx)),
    };
    cx.default_global::<BakeBars>().0.insert(shell, asked);
    cx.refresh_windows();
    Ok(json!({ "asked": true }))
}

fn close_bar(window: WindowId, cx: &mut App) -> Option<Asked> {
    let asked = cx.default_global::<BakeBars>().0.remove(&window);
    cx.refresh_windows();
    asked
}

fn bake_asked(window: Option<&mut Window>, cx: &mut App) -> Result<Value, CommandError> {
    let open = open_in(window.as_deref(), cx)?;
    let shell = command_window(window.as_deref(), cx);
    let Some(asked) = shell.and_then(|shell| close_bar(shell, cx)) else {
        return Ok(json!({ "baked": 0 }));
    };
    if asked.document != open.id {
        return Ok(json!({ "baked": 0 }));
    }
    let Some(baked) = bake_lines(&open, &[asked.source], cx) else {
        return Ok(json!({ "baked": 0 }));
    };
    let lines = baked.lines_of(asked.source);
    if let Some(&line) = lines.get(asked.index.unwrap_or(0)) {
        open.session.update(cx, |session, cx| {
            session.set_selection(Selection::single(line), cx);
        });
    }
    if let Some(window) = window {
        if let Some(focus) = &asked.focus {
            window.focus(focus, cx);
        }
        window.defer(cx, move |window, cx| match asked.then {
            Then::Run(command) => {
                let _ = CommandRegistry::dispatch_global(&command, &Value::Null, Some(window), cx);
            }
            Then::Press(key) => {
                window.dispatch_keystroke(key, cx);
            }
            Then::Nothing => {}
        });
    }
    Ok(json!({ "baked": baked.line_count() }))
}

fn close_bar_on_escape(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let is_escape = event.keystroke.key == "escape" && !event.keystroke.modifiers.modified();
        if !is_escape {
            return;
        }
        let shell = shell_window_of(window.window_handle().window_id(), cx);
        if let Some(shell) = shell
            && asked_in(shell, cx).is_some()
            && escape_is_free(&event.context_stack, window, cx)
        {
            close_bar(shell, cx);
            cx.stop_propagation();
        }
    })
    .detach();
}

pub(super) fn active_open(cx: &App) -> Option<Open> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = workspace.active_document()?;
    let session = workspace.session_entity(id)?;
    Some(Open { id, session })
}

/// The open `.hss`, unless it can't be edited.
pub(super) fn editable(cx: &App) -> Result<Open, CommandAvailability> {
    let Some(open) = active_open(cx) else {
        return Err(CommandAvailability::Disabled(None));
    };
    match HssBinding::of(open.session.read(cx).document()) {
        None => Err(CommandAvailability::Disabled(Some("hss-only-in-hss"))),
        Some(binding) if !binding.read_only().is_empty() => Err(CommandAvailability::Disabled(
            Some("hss-generated-read-only"),
        )),
        Some(_) => Ok(open),
    }
}

pub(super) fn enabled_if(is_enabled: bool, otherwise: &'static str) -> CommandAvailability {
    if is_enabled {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some(otherwise))
    }
}

fn on_sources(cx: &App, has_some: impl FnOnce(&Open) -> bool) -> CommandAvailability {
    match editable(cx) {
        Ok(open) => enabled_if(has_some(&open), "hss-generated-none-selected"),
        Err(unavailable) => unavailable,
    }
}

fn on_all(cx: &App) -> CommandAvailability {
    match editable(cx) {
        Ok(open) => {
            let binding = HssBinding::of(open.session.read(cx).document());
            let makes_lines = binding.is_some_and(HssBinding::makes_lines);
            enabled_if(makes_lines, "hss-generated-none")
        }
        Err(unavailable) => unavailable,
    }
}

fn on_rules(cx: &App) -> CommandAvailability {
    match editable(cx) {
        Ok(open) => {
            let binding = HssBinding::of(open.session.read(cx).document());
            let is_older =
                binding.is_some_and(|binding| binding.hss().header.engine < CURRENT_ENGINE);
            enabled_if(is_older, "hss-rules-are-newest")
        }
        Err(unavailable) => unavailable,
    }
}

pub(super) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(BAKE, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            let sources = sources_in(&open, cx);
            let baked = bake_lines(&open, &sources, cx);
            Ok(json!({ "baked": baked.map_or(0, |baked| baked.line_count()) }))
        });
        reg.register_handler(REROLL, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            let sources = sources_with(&open, cx, uses_chance);
            let done = change(&open, "hss-generated-reroll", cx, |doc| {
                reroll(doc, &sources)
            });
            Ok(json!({ "applied": done.is_some() }))
        });
        reg.register_handler(REMOVE, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            let sources = sources_with(&open, cx, is_effect);
            let removed = change(&open, "hss-generated-remove", cx, |doc| {
                remove_effects(doc, &sources)
            });
            Ok(json!({ "removed": removed.unwrap_or(0) }))
        });
        reg.register_handler(EDIT, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            match editor_of(&open, cx) {
                Some((tool, args)) => CommandRegistry::dispatch_global(tool, &args, window, cx),
                None => Ok(Value::Null),
            }
        });
        reg.register_handler(BAKE_ALL, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            Ok(json!({ "baked": bake_every_line(&open, cx) }))
        });
        reg.register_handler(REROLL_ALL, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            let done = change(&open, "hss-generated-reroll-all", cx, reroll_all);
            Ok(json!({ "applied": done.is_some() }))
        });
        reg.register_handler(UPDATE_RULES, |_, window, cx| {
            let open = open_in(window.as_deref(), cx)?;
            ask_to_update_rules(open, cx);
            Ok(json!({ "question": true }))
        });
        reg.register_handler(ASK_BAKE, ask_bake);
        reg.register_handler(BAKE_ASKED, |_, window, cx| bake_asked(window, cx));
        reg.register_handler(CLOSE_BAR, |_, window, cx| {
            if let Some(shell) = command_window(window.as_deref(), cx) {
                close_bar(shell, cx);
            }
            Ok(Value::Null)
        });
        reg.set_availability(BAKE, |cx| {
            on_sources(cx, |open| !sources_in(open, cx).is_empty())
        });
        reg.set_availability(REROLL, |cx| {
            on_sources(cx, |open| !sources_with(open, cx, uses_chance).is_empty())
        });
        reg.set_availability(REMOVE, |cx| {
            on_sources(cx, |open| !sources_with(open, cx, is_effect).is_empty())
        });
        reg.set_availability(EDIT, |cx| {
            on_sources(cx, |open| editor_of(open, cx).is_some())
        });
        for command in [BAKE_ALL, REROLL_ALL] {
            reg.set_availability(command, on_all);
        }
        reg.set_availability(UPDATE_RULES, on_rules);
    });
    register_inline_bar_source(inline_bar_order::BAKE, bake_bar, cx);
    close_bar_on_escape(cx);
}
