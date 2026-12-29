//! Bake, Reroll and Remove for the generated Lines of an open `.hss`, and the Bake bar.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{
    App, BorrowAppContext as _, Entity, FocusHandle, Global, Keystroke, SharedString, Subscription,
    Window,
};
use hikari_document::{Command, CommandRefusal, DocumentId, Selection, SubtitleDocument};
use hikari_editor::{EDITOR_PANEL_NAME, EditorFocusField};
use hikari_editor_core::{EditorTextRole, LineEditorState};
use hikari_hss::{CURRENT_ENGINE, HssBlock};
use hikari_hss_generate::uses_chance;
use hikari_hss_session::{
    Baked, GeneratedEditError, GeneratedView, HssBinding, SourceState, bake, bake_all,
    remove_effects, reroll, reroll_all, syllable_of_line, update_rules,
};
use hikari_panel_grid::context_menu::{
    BAKE_GENERATED as BAKE, EDIT_EFFECT as EDIT, GeneratorKind, REMOVE_EFFECT as REMOVE,
    REROLL_GENERATED as REROLL,
};
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandError, CommandRegistry, DocumentSessionEntity,
    GeneratedLinesChanged, GeneratedLinesReady, GeneratedLinesStore, InlineBarAction,
    InlineBarSeverity, InlineBarSpec, LogNoticeRequest, LogSeverity, PanelAction, PushButtonKind,
    ToastButton, ToastHandle, ToastLevel, WorkspaceHandle, command_window, current_generated_lines,
    escape_is_free, generated_lines, inline_bar_order, post_notice, register_inline_bar_source,
    request_panel, shell_window_of,
};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::assistant_wiring::line_editor;
use crate::generated_lines::{is_being_made, typed_source};

use super::change_generated::offered_after;
use super::dialog_window::{tr, tr_args, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};

const BAKE_ALL: &str = "GLOBAL_BAKE_ALL_GENERATED_LINES";
const REROLL_ALL: &str = "GLOBAL_REROLL_ALL_GENERATED_LINES";
const UPDATE_RULES: &str = "GLOBAL_UPDATE_GENERATED_LINE_RULES";
const ASK_BAKE: &str = "hss.generated.ask_bake";
const BAKE_ASKED: &str = "hss.generated.bake_asked";
const CLOSE_BAR: &str = "hss.generated.close_bar";
const EDIT_SOURCE: &str = "hss.generated.edit_source";

/// The key press that a generated Line refused.
#[derive(Clone)]
struct Asked {
    document: DocumentId,
    source: LineId,
    index: Option<usize>,
    then: Then,
    args: Value,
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

#[derive(Clone)]
pub(super) struct Open {
    pub id: DocumentId,
    pub session: Entity<DocumentSessionEntity>,
}

impl Open {
    pub fn of(id: DocumentId, cx: &App) -> Option<Self> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let session = workspace.session_entity(id)?;
        Some(Self { id, session })
    }
}

pub(super) fn open_in(window: Option<&Window>, cx: &mut App) -> Result<Open, CommandError> {
    let shell = command_window(window, cx);
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let active = shell
        .zip(workspace)
        .and_then(|(shell, workspace)| workspace.active_in(shell));
    let open = active.and_then(|id| Open::of(id, cx));
    open.ok_or_else(|| CommandError::Execution("no active document".into()))
}

/// The first `most` chosen sources, those with a block that `wanted` takes.
fn find_sources(
    open: &Open,
    cx: &App,
    most: usize,
    wanted: Option<fn(&HssBlock) -> bool>,
) -> Vec<LineId> {
    let selection = open.session.read(cx).session().selection();
    let active = selection
        .active
        .filter(|line| !selection.selected.contains(line));
    let lines = selection.selected.iter().copied().chain(active);
    sources_among(lines, open, cx, most, wanted)
}

fn sources_among(
    lines: impl Iterator<Item = LineId>,
    open: &Open,
    cx: &App,
    most: usize,
    wanted: Option<fn(&HssBlock) -> bool>,
) -> Vec<LineId> {
    let session = open.session.read(cx);
    let binding = HssBinding::of(session.document()).filter(|binding| binding.makes_lines());
    let Some(binding) = binding else {
        return Vec::new();
    };
    let view = generated_lines(open.id, cx).unwrap_or_default();
    let makers = binding.line_makers(session.document());
    let is_source = |line: &LineId| match wanted {
        Some(wanted) => makers.run_for(*line).into_iter().any(wanted),
        None => {
            let id = binding.hss_id(*line);
            id.is_some_and(|id| view.sources.contains_key(&id)) || !makers.of(*line).is_empty()
        }
    };
    lines.filter(is_source).take(most).collect()
}

fn sources_in(open: &Open, cx: &App) -> Vec<LineId> {
    find_sources(open, cx, usize::MAX, None)
}

fn sources_with(open: &Open, cx: &App, wanted: fn(&HssBlock) -> bool) -> Vec<LineId> {
    find_sources(open, cx, usize::MAX, Some(wanted))
}

fn has_source(open: &Open, cx: &App, wanted: Option<fn(&HssBlock) -> bool>) -> bool {
    !find_sources(open, cx, 1, wanted).is_empty()
}

fn is_effect(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Effect(_) | HssBlock::Motion(_))
}

/// The command that opens the tool of the active Line's block, which shows the block's settings.
fn editor_of(open: &Open, cx: &App) -> Option<(&'static str, Value)> {
    let session = open.session.read(cx);
    let binding = HssBinding::of(session.document())?;
    let makers = binding.line_makers(session.document());
    let blocks = makers.of(session.selection().active?);
    let kind = blocks.into_iter().find_map(GeneratorKind::of)?;
    match kind {
        GeneratorKind::Gradient => Some(("VIDEO_TOOL_GRADIENT", Value::Null)),
        GeneratorKind::Layers => Some(("GLOBAL_BLUR_AND_GLOW_LAYERS", Value::Null)),
        GeneratorKind::Motion => Some(("GLOBAL_APPLY_MOTION_DATA", json!({ "edit": true }))),
        GeneratorKind::Graph => Some(("GLOBAL_NODE_EFFECTS", Value::Null)),
        GeneratorKind::Template => Some(("app.hss.edit_template", Value::Null)),
        GeneratorKind::Frames => None,
    }
}

/// Runs `edit` as one undo step called `name`.
pub(super) fn change<T>(
    open: &Open,
    name: &str,
    cx: &mut App,
    edit: impl FnOnce(&mut SubtitleDocument) -> Result<T, GeneratedEditError>,
) -> Option<T> {
    change_or_tell(open, name, cx, tell_refused, edit)
}

pub(super) fn change_or_tell<T>(
    open: &Open,
    name: &str,
    cx: &mut App,
    tell: fn(&Open, &GeneratedEditError, &mut App),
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
            tell(open, &why, cx);
            None
        }
        (_, Err(CommandRefusal::ReadOnly | CommandRefusal::Protected)) => {
            tell(open, &GeneratedEditError::ReadOnly, cx);
            None
        }
        (_, _) => None,
    }
}

pub(super) fn tell_refused(open: &Open, why: &GeneratedEditError, cx: &mut App) {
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
        GeneratedEditError::NothingToBake => tr(cx, "hss-generated-nothing-to-bake"),
        GeneratedEditError::NotMade(_) => tr(cx, "hss-generated-not-ready"),
        GeneratedEditError::ReadOnly | GeneratedEditError::NotHss => {
            tr(cx, "hss-generated-read-only")
        }
        GeneratedEditError::Id(_) => tr(cx, "hss-generated-no-seed"),
        GeneratedEditError::NoPlace(_) => tr(cx, "hss-change-no-place"),
    };
    tell(open, text, cx);
}

fn tell(open: &Open, text: gpui::SharedString, cx: &mut App) {
    let title = tr(cx, "hss-generated-lines");
    let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, text);
    notice.window = crate::document_commands::window_of(open.id, cx);
    post_notice(cx, notice);
}

pub(super) fn revision_of(open: &Open, cx: &App) -> u64 {
    open.session.read(cx).session().revision()
}

fn view_of(open: &Open, cx: &App) -> GeneratedView {
    let mut view = generated_lines(open.id, cx).unwrap_or_default();
    if let Some(typed) = typed_source(open.id, cx) {
        let making = SourceState::Making { expected: None };
        Arc::make_mut(&mut view.sources).insert(typed, making);
    }
    view
}

fn view_to_bake(open: &Open, cx: &App) -> GeneratedView {
    let is_typed_in = open.session.read(cx).session().draft_line().is_some();
    let current = current_generated_lines(open.id, cx).filter(|_| !is_typed_in);
    current.unwrap_or_else(|| view_of(open, cx).outdated())
}

type Bake = Box<dyn FnOnce(&Open, &mut App) -> usize>;

/// The bakes that were asked for while the Lines of a document's last edit were still being made.
struct WaitingBakes {
    revision: u64,
    bakes: VecDeque<Bake>,
    _until_made: [Subscription; 2],
}

#[derive(Default)]
struct WaitingByDocument(HashMap<DocumentId, WaitingBakes>);

impl Global for WaitingByDocument {}

/// Bakes once the generated Lines are those of the document as it is now.
fn bake_when_made(open: &Open, bake: Bake, cx: &mut App) -> Value {
    open.session.update(cx, |session, cx| {
        session.commit_pending_edits(cx);
        session.commit_draft(cx);
    });
    if is_being_made(open.id, cx) {
        wait_to_bake(open, VecDeque::from([bake]), cx);
    } else if current_generated_lines(open.id, cx).is_some() {
        return json!({ "baked": bake(open, cx) });
    } else {
        bake_after_changes(open.clone(), VecDeque::from([bake]), cx);
    }
    json!({ "waiting": true })
}

fn bake_after_changes(open: Open, bakes: VecDeque<Bake>, cx: &mut App) {
    cx.defer(move |cx| {
        if is_being_made(open.id, cx) {
            wait_to_bake(&open, bakes, cx);
        } else {
            bake_in_turn(open, bakes, cx);
        }
    });
}

fn bake_in_turn(open: Open, mut bakes: VecDeque<Bake>, cx: &mut App) {
    if let Some(bake) = bakes.pop_front() {
        bake(&open, cx);
    }
    if !bakes.is_empty() {
        bake_after_changes(open, bakes, cx);
    }
}

fn wait_to_bake(open: &Open, bakes: VecDeque<Bake>, cx: &mut App) {
    let (document, revision) = (open.id, revision_of(open, cx));
    let waiting = &mut cx.default_global::<WaitingByDocument>().0;
    if let Some(waiting) = waiting.get_mut(&document)
        && waiting.revision == revision
    {
        waiting.bakes.extend(bakes);
        return;
    }
    let store = GeneratedLinesStore::global(cx);
    let ready = cx.subscribe(&store, move |_, event: &GeneratedLinesReady, cx| {
        if event.document == document {
            stop_waiting(document, cx);
        }
    });
    let changed = cx.subscribe(&store, move |_, event: &GeneratedLinesChanged, cx| {
        if event.document == document && !is_being_made(document, cx) {
            stop_waiting(document, cx);
        }
    });
    let waiting = WaitingBakes {
        revision,
        bakes,
        _until_made: [ready, changed],
    };
    let all = &mut cx.default_global::<WaitingByDocument>().0;
    if all.insert(document, waiting).is_some() {
        tell(open, tr(cx, "hss-generated-not-ready"), cx);
    }
}

fn stop_waiting(document: DocumentId, cx: &mut App) {
    let all = &mut cx.default_global::<WaitingByDocument>().0;
    let waiting = all.remove(&document);
    let (Some(waiting), Some(open)) = (waiting, Open::of(document, cx)) else {
        return;
    };
    if revision_of(&open, cx) == waiting.revision {
        bake_in_turn(open, waiting.bakes, cx);
    } else {
        tell(&open, tr(cx, "hss-generated-not-ready"), cx);
    }
}

fn bake_lines(open: &Open, sources: &[LineId], cx: &mut App) -> Option<Baked> {
    let not_baked = sources_among(sources.iter().copied(), open, cx, usize::MAX, None);
    if not_baked.is_empty() && !sources.is_empty() {
        return None;
    }
    let view = view_to_bake(open, cx);
    change(open, "hss-generated-bake", cx, |doc| {
        bake(doc, &view, &not_baked)
    })
}

fn bake_every_line(open: &Open, cx: &mut App) -> usize {
    let view = view_to_bake(open, cx);
    let baked = change(open, "hss-generated-bake-all", cx, |doc| {
        bake_all(doc, &view)
    });
    let Some(baked) = baked else {
        return 0;
    };
    let left = (baked.left > 0).then(|| tr_count(cx, "hss-baked-left", counted(baked.left), &[]));
    tell_baked(open, &baked, left, cx);
    baked.line_count()
}

pub(super) fn counted(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

pub(super) fn tell_baked(open: &Open, baked: &Baked, left: Option<SharedString>, cx: &mut App) {
    let title = tr_count(cx, "hss-baked-lines", counted(baked.line_count()), &[]);
    tell_with_undo(open, title, left.unwrap_or_default(), cx);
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

fn active_session_of(asked: &Asked, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace.session_entity(asked.document)
}

fn asked_in(window: WindowId, cx: &App) -> Option<&Asked> {
    let asked = cx.try_global::<BakeBars>()?.0.get(&window)?;
    let session = active_session_of(asked, cx)?.read(cx);
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let is_there = workspace.active_in(window) == Some(asked.document)
        && session.selection().active == Some(asked.source);
    is_there.then_some(asked)
}

fn bake_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(asked) = asked_in(window, cx) else {
        return Vec::new();
    };
    let session = active_session_of(asked, cx);
    let row = session.and_then(|session| session.read(cx).document().row(asked.source));
    let line = [("line", row.map_or(0, |row| row + 1).to_string())];
    let button = |label, kind, command| InlineBarAction {
        icon_role: None,
        label,
        kind,
        enabled: true,
        command,
    };
    let secondary = PushButtonKind::Normal;
    let mut actions = vec![button(
        tr_args(cx, "hss-bake-bar-edit", &line).to_string(),
        PushButtonKind::Primary,
        BarCommand::with_args(EDIT_SOURCE, asked.args.clone()),
    )];
    let commands = cx.try_global::<CommandRegistry>();
    let (change, text) = offered_after(&asked.args);
    if asked.index.is_some() && commands.is_some_and(|all| all.descriptor(change).is_some()) {
        actions.push(button(
            tr(cx, text).to_string(),
            secondary,
            BarCommand::with_args(change, asked.args.clone()),
        ));
    }
    actions.push(button(
        tr(cx, "hss-bake-bar-bake").to_string(),
        secondary,
        BarCommand::new(BAKE_ASKED),
    ));
    vec![InlineBarSpec {
        key: "hss-bake-bar".into(),
        severity: InlineBarSeverity::Info,
        icon_role: Some("bake".into()),
        text: tr_args(cx, "hss-bake-bar", &line).to_string(),
        progress: None,
        actions,
        close: Some(BarCommand::new(CLOSE_BAR)),
    }]
}

fn then_of(args: &Value, cx: &App) -> Then {
    let named = |key: &str| args.get(key).and_then(Value::as_str);
    if let Some(command) = named("then") {
        return Then::Run(command.to_owned());
    }
    let system = cx.platform_info().os;
    match named("key").map(|key| Keystroke::parse_with_os(key, system)) {
        Some(Ok(key)) => Then::Press(Keystroke {
            key_char: named("text").map(str::to_owned),
            ..key
        }),
        _ => Then::Nothing,
    }
}

pub(super) fn index_in(args: &Value) -> Option<usize> {
    let index = args.get("index").and_then(Value::as_u64)?;
    usize::try_from(index).ok()
}

pub(super) fn line_in(args: &Value) -> Result<LineId, CommandError> {
    let line = args.get("line").and_then(Value::as_u64).map(LineId);
    line.ok_or_else(|| CommandError::Execution("no line".into()))
}

/// The text of the karaoke that a generated Line is made from, and where its syllable starts in it.
fn syllable_in(open: &Open, source: LineId, index: usize, cx: &App) -> Option<(String, usize)> {
    let view = view_of(open, cx);
    let document = open.session.read(cx).document();
    let syllable = syllable_of_line(document, &view, source, index)?;
    let karaoke = HssBinding::of(document)?.karaoke_block(source)?;
    let (text, starts) = karaoke.source_text_and_starts();
    Some((text, *starts.get(syllable)?))
}

/// Where the Line editor shows a place in `text`, in UTF-16, while it still has that text.
fn shown_caret(editor: &LineEditorState, (text, at): &(String, usize)) -> Option<usize> {
    let role = EditorTextRole::Original;
    (editor.stored_text(role) == text).then(|| editor.shown_place(role, &text[..*at]))
}

/// Makes the source of a generated Line the active Line, ready to type in. For karaoke the caret goes to the syllable
/// that the Line is made for.
fn edit_source(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let open = open_in(window.as_deref(), cx)?;
    let source = line_in(args)?;
    let syllable = index_in(args).and_then(|index| syllable_in(&open, source, index, cx));
    let shell = command_window(window.as_deref(), cx);
    open.session.update(cx, |session, cx| {
        session.set_selection(Selection::single(source), cx);
    });
    let Some(shell) = shell else {
        return Ok(json!({ "line": source.0 }));
    };
    close_bar(shell, cx);
    request_panel(EDITOR_PANEL_NAME, PanelAction::Show, cx);
    let editor = crate::panels::dock(shell, cx).and_then(|dock| line_editor(&dock, cx));
    if let (Some(editor), Some(window)) = (editor, window) {
        window.defer(cx, move |window, cx| {
            editor.update(cx, |editor, cx| {
                editor.focus_field(EditorFocusField::LineText, Some(window), cx);
                let place = syllable.and_then(|place| shown_caret(editor.state(), &place));
                if let Some(caret) = place {
                    editor.original_input().clone().update(cx, |input, cx| {
                        input.select_utf16(caret, caret, Some(window), cx);
                    });
                }
            });
        });
    }
    Ok(json!({ "line": source.0 }))
}

fn ask_bake(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if args.get("key").and_then(Value::as_str) == Some("enter") {
        return edit_source(args, window, cx);
    }
    let open = open_in(window.as_deref(), cx)?;
    let Some(shell) = command_window(window.as_deref(), cx) else {
        return Ok(json!({ "asked": false }));
    };
    let source = line_in(args)?;
    let asked = Asked {
        document: open.id,
        source,
        index: index_in(args),
        then: then_of(args, cx),
        args: args.clone(),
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

pub(super) fn close_bar_in(window: Option<&Window>, cx: &mut App) {
    if let Some(shell) = command_window(window, cx) {
        close_bar(shell, cx);
    }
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
    let window = window.map(|window| window.window_handle());
    let bake = move |open: &Open, cx: &mut App| {
        let Some(baked) = bake_lines(open, &[asked.source], cx) else {
            return 0;
        };
        let lines = baked.lines_of(asked.source);
        if let Some(&line) = lines.get(asked.index.unwrap_or(0)) {
            open.session.update(cx, |session, cx| {
                session.set_selection(Selection::single(line), cx);
            });
        }
        if let Some(window) = window {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| go_on(asked, window, cx));
            });
        }
        baked.line_count()
    };
    Ok(bake_when_made(&open, Box::new(bake), cx))
}

/// Does what the user was doing when the bar asked.
fn go_on(asked: Asked, window: &mut Window, cx: &mut App) {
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
    Open::of(workspace.active_document()?, cx)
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

pub(super) fn on_sources(cx: &App, has_some: impl FnOnce(&Open) -> bool) -> CommandAvailability {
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
            let bake = move |open: &Open, cx: &mut App| {
                let baked = bake_lines(open, &sources, cx);
                baked.map_or(0, |baked| baked.line_count())
            };
            Ok(bake_when_made(&open, Box::new(bake), cx))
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
            Ok(bake_when_made(&open, Box::new(bake_every_line), cx))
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
        super::change_generated::register(reg);
        reg.register_handler(ASK_BAKE, ask_bake);
        reg.register_handler(EDIT_SOURCE, edit_source);
        reg.register_handler(BAKE_ASKED, |_, window, cx| bake_asked(window, cx));
        reg.register_handler(CLOSE_BAR, |_, window, cx| {
            close_bar_in(window.as_deref(), cx);
            Ok(Value::Null)
        });
        reg.set_availability(BAKE, |cx| on_sources(cx, |open| has_source(open, cx, None)));
        reg.set_availability(REROLL, |cx| {
            on_sources(cx, |open| has_source(open, cx, Some(uses_chance)))
        });
        reg.set_availability(REMOVE, |cx| {
            on_sources(cx, |open| has_source(open, cx, Some(is_effect)))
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::Duration;

    use gpui::TestAppContext;
    use hikari_hss::GeneratedAssLine;
    use hikari_shell::inline_bars;

    use super::*;
    use crate::background_save::tests::Desk;

    const SOURCE: &str = "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> Mine\n\n\
        [effect bbbbbbbb] gradient\nsource: aaaaaaaa\n";

    fn made(text: &str) -> GeneratedAssLine {
        GeneratedAssLine {
            comment: false,
            layer: 0,
            start: Default::default(),
            end: Default::default(),
            style: "Default".to_owned(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: String::new(),
            text: text.to_owned(),
            extradata: Vec::new(),
            place: None,
        }
    }

    fn run(command: &str, args: Value, cx: &mut App) -> Value {
        CommandRegistry::dispatch_global(command, &args, None, cx).unwrap()
    }

    fn open_file(desk: &Desk, name: &str, text: &str, cx: &mut App) -> Open {
        let file = desk.folder.join(name);
        fs::write(&file, text).unwrap();
        run("document.open_sync", json!({ "file": file }), cx);
        active_open(cx).unwrap()
    }

    fn choose_all(open: &Open, cx: &mut App) {
        open.session.update(cx, |session, cx| {
            let lines = session.document().lines().map(|line| line.id);
            let selected = lines.collect();
            let active = session.document().lines().next().map(|line| line.id);
            session.set_selection(
                Selection {
                    selected,
                    active,
                    ..Selection::default()
                },
                cx,
            );
        });
    }

    #[gpui::test]
    fn a_bake_right_after_an_edit_waits_for_the_new_lines(cx: &mut TestAppContext) {
        const TWO: &str = "HikariSub Source 1\n\n[style Sign]\nfont: 50 Arial\n\n\
            @aaaaaaaa 0:01.000 0:02.000\nstyle: Sign\n> old\n\n\
            @cccccccc 0:03.000 0:04.000\nstyle: Sign\n> Plain\n\n\
            [effect bbbbbbbb] gradient\nsource: aaaaaaaa\nmode: by-char\n\
            tag: 1c &H000000FF &H00FF0000\n";
        let settle = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        };
        let (_desk, open) = cx.update(|cx| {
            let desk = Desk::new("bake-waits", cx);
            crate::generated_lines::install(cx);
            let open = open_file(&desk, "ep.hss", TWO, cx);
            choose_all(&open, cx);
            (desk, open)
        });
        settle(cx);
        let asked = cx.update(|cx| {
            assert!(current_generated_lines(open.id, cx).is_some());
            open.session.update(cx, |session, cx| {
                let line = session.document().lines().next().unwrap().id;
                session.edit_draft_text(line, b"new".to_vec(), cx);
            });
            run(BAKE, Value::Null, cx)
        });
        assert_eq!(asked, json!({ "waiting": true }));
        settle(cx);
        cx.update(|cx| {
            let document = open.session.read(cx).document();
            let texts = document.lines().map(|line| {
                let text = String::from_utf8_lossy(&line.text);
                (
                    line.comment,
                    text.replace(|it: char| !it.is_alphabetic(), ""),
                )
            });
            let texts: Vec<_> = texts.collect();
            assert_eq!(texts[0], (true, "new".to_owned()));
            assert!(texts.len() > 2, "{texts:?}");
            assert!(texts.iter().all(|(_, text)| !text.contains("old")));
        });
    }

    #[gpui::test]
    fn each_bake_asked_for_while_lines_are_made_is_done(cx: &mut TestAppContext) {
        const TWO: &str = "HikariSub Source 1\n\n[style Sign]\nfont: 50 Arial\n\n\
            @aaaaaaaa 0:01.000 0:02.000\nstyle: Sign\n> first\n\n\
            @cccccccc 0:03.000 0:04.000\nstyle: Sign\n> second\n\n\
            [effect bbbbbbbb] gradient\nsource: aaaaaaaa\nmode: by-char\n\
            tag: 1c &H000000FF &H00FF0000\n\n\
            [effect dddddddd] gradient\nsource: cccccccc\nmode: by-char\n\
            tag: 1c &H000000FF &H00FF0000\n";
        let settle = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        };
        let (_desk, open) = cx.update(|cx| {
            let desk = Desk::new("bake-queue", cx);
            crate::generated_lines::install(cx);
            let open = open_file(&desk, "ep.hss", TWO, cx);
            (desk, open)
        });
        settle(cx);
        let sources = cx.update(|cx| {
            let document = open.session.read(cx).document();
            let sources: Vec<LineId> = document.lines().map(|line| line.id).collect();
            open.session.update(cx, |session, cx| {
                session.edit_draft_text(sources[0], b"new".to_vec(), cx);
            });
            for source in [sources[0], sources[1], sources[0]] {
                open.session.update(cx, |session, cx| {
                    session.set_selection(Selection::single(source), cx);
                });
                assert_eq!(run(BAKE, Value::Null, cx), json!({ "waiting": true }));
            }
            sources
        });
        for _ in 0..sources.len() {
            settle(cx);
        }
        cx.update(|cx| {
            let document = open.session.read(cx).document();
            let lines: Vec<_> = document
                .lines()
                .map(|line| (line.id, line.comment))
                .collect();
            let [source_a, (_, false), source_b, (_, false)] = lines[..] else {
                panic!("one generated Line after each source: {lines:?}");
            };
            assert_eq!(
                [source_a, source_b],
                [(sources[0], true), (sources[1], true)]
            );
        });
    }

    #[gpui::test]
    fn only_a_file_whose_blocks_make_lines_offers_bake(cx: &mut TestAppContext) {
        const PLAIN: &str = "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> a\n\n\
            @cccccccc 0:03.000 0:04.000\nstyle: Default\n> b\n";
        cx.update(|cx| {
            let desk = Desk::new("bake-offers", cx);
            for (name, blocks, sources) in [
                ("plain.hss", "", 0),
                (
                    "one.hss",
                    "\n[effect bbbbbbbb] gradient\nsource: cccccccc\n",
                    1,
                ),
                ("all.hss", "\n[graph dddddddd] Glow\nbody:\n  {}\n", 2),
            ] {
                let open = open_file(&desk, name, &format!("{PLAIN}{blocks}"), cx);
                choose_all(&open, cx);
                assert_eq!(sources_in(&open, cx).len(), sources, "{name}");
                let offered = cx.global::<CommandRegistry>().availability(BAKE, cx);
                assert_eq!(
                    offered == CommandAvailability::Enabled,
                    sources > 0,
                    "{name}"
                );
            }
        });
    }

    #[gpui::test]
    fn the_caret_goes_to_the_syllable_as_the_line_editor_shows_it(cx: &mut TestAppContext) {
        const SONG: &str = "HikariSub Source 1\n\n[karaoke kkkkkkkk] 0:07 0:10\nstyle: Default\n\
            ~ 0 hi\n~ 80 ka\n~ 160 ri\n\n[graph gggggggg] Turn\nstyle: Default\nbody:\n  {}\n";
        cx.update(|cx| {
            let desk = Desk::new("syllable-caret", cx);
            let open = open_file(&desk, "ep.hss", SONG, cx);
            choose_all(&open, cx);
            let session = open.session.read(cx).session();
            let song = session.document().lines().next().unwrap().id;
            let binding = HssBinding::of(session.document()).unwrap();
            let (text, starts) = binding
                .karaoke_block(song)
                .unwrap()
                .source_text_and_starts();
            for show_tags in [true, false] {
                let mut editor = LineEditorState::new();
                editor.reload_from_session(session);
                editor.set_show_tags(show_tags, session);
                assert_eq!(editor.text(), "hi|ka|ri");
                let carets = starts
                    .iter()
                    .map(|at| shown_caret(&editor, &(text.clone(), *at)));
                assert_eq!(carets.collect::<Vec<_>>(), [Some(0), Some(3), Some(6)]);
            }
        });
    }

    fn shown_bars(cx: &App) -> Vec<String> {
        let bars = inline_bars(WindowId(0), cx).into_iter();
        bars.map(|bar| bar.key).collect()
    }

    #[gpui::test]
    fn the_bake_bar_bakes_the_source_and_makes_the_asked_line_active(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("bake-bar", cx);
            let open = open_file(&desk, "ep.hss", SOURCE, cx);
            let source = open.session.read(cx).document().lines().next().unwrap().id;
            let id = {
                let binding = HssBinding::of(open.session.read(cx).document()).unwrap();
                binding.hss_id(source).unwrap()
            };
            let view = GeneratedView {
                lines: Arc::new(BTreeMap::from([(id.clone(), vec![made("a"), made("b")])])),
                sources: Arc::new(BTreeMap::from([(id, SourceState::Ready)])),
                ..GeneratedView::default()
            };
            let store = GeneratedLinesStore::global(cx);
            let revision = revision_of(&open, cx);
            store.update(cx, |store, cx| {
                store.finish(open.id, view.clone(), revision, cx);
            });
            open.session.update(cx, |session, cx| {
                session.set_selection(Selection::single(source), cx);
            });

            let asked = json!({ "line": source.0, "index": 1, "then": "GLOBAL_NONE" });
            run(ASK_BAKE, asked.clone(), cx);
            assert_eq!(
                shown_bars(cx).first().map(String::as_str),
                Some("hss-bake-bar")
            );
            let labels = |cx: &App| -> Vec<String> {
                let bar = inline_bars(WindowId(0), cx).remove(0);
                bar.actions.into_iter().map(|action| action.label).collect()
            };
            assert_eq!(
                labels(cx),
                [
                    "Edit line 1",
                    "Change only this line",
                    "Bake into ordinary lines"
                ]
            );
            for deletes in [
                json!({ "line": source.0, "index": 1, "key": "delete" }),
                json!({ "line": source.0, "index": 1, "then": "GLOBAL_REMOVE_LINES" }),
            ] {
                run(ASK_BAKE, deletes, cx);
                assert_eq!(labels(cx)[1], "Leave only this line out");
            }
            run(CLOSE_BAR, Value::Null, cx);
            assert!(!shown_bars(cx).contains(&"hss-bake-bar".to_owned()));

            run(
                ASK_BAKE,
                json!({ "line": source.0, "index": 1, "key": "enter" }),
                cx,
            );
            assert!(!shown_bars(cx).contains(&"hss-bake-bar".to_owned()));

            run(ASK_BAKE, asked, cx);
            assert_eq!(run(BAKE_ASKED, Value::Null, cx), json!({ "baked": 2 }));
            let texts = |open: &Open, cx: &App| -> Vec<(String, bool)> {
                let document = open.session.read(cx).document();
                let text = |line: &[u8]| String::from_utf8_lossy(line).into_owned();
                document
                    .lines()
                    .map(|line| (text(&line.text), line.comment))
                    .collect()
            };
            let baked = [("Mine", true), ("a", false), ("b", false)];
            let baked = baked.map(|(text, comment)| (text.to_owned(), comment));
            assert_eq!(texts(&open, cx), baked);
            let session = open.session.read(cx);
            let active = session.document().line(session.selection().active.unwrap());
            assert_eq!(active.unwrap().text, b"b");
            assert!(shown_bars(cx).is_empty());

            assert!(open.session.update(cx, |session, cx| session.undo(cx)));
            assert_eq!(texts(&open, cx), [("Mine".to_owned(), false)]);
            assert_eq!(sources_in(&open, cx), [source]);
        });
    }
}
