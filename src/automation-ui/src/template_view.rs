use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, HighlightStyle, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, ScrollHandle, SharedString, Size, StyledText,
    Subscription, TextRun, UnderlineStyle, Window, accesskit, anchored, canvas, deferred, div,
    fill, point, prelude::*, px, size,
};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp, TextDecoration,
    Textarea, TextareaState,
};
use hikari_automation::TemplateKind;
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_document::DocumentSession;
use hikari_editor_core::SyntaxRun;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, HkTooltip as _, ProgressBar, ScrollBar, SpinBox,
    SpinBoxEvent, TEXT_AREA_WRAP_ROOM, TextField, control_focus, control_scope, focus_as_tab,
    focus_outline, icon_element, padded_text_area, pressable, rgba, room_below_text, tab_focused,
    with_opacity,
};
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuSpec, GuideSurface, HeaderTool, HeaderTools,
    I18nEntity, I18nHandle, LineLoop, LocaleDirectionExt as _, LuaTrustBar, MenuItem,
    PanelDescriptor, PanelRegistration, TextMenu, active_shell_window, active_theme,
    context_menu_for, guide_url, header_row, program_direction, shell_window_of, show_context_menu,
};
use hikari_subtitle::LineId;
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use hikari_theme::{Colour, ResolvedTheme, SyntaxRole};
use serde_json::{Value, json};

use crate::template_editor::{
    PANEL_TEMPLATE_EDITOR, TEMPLATE_EDITOR_FOLD_WIDTH, TemplateEditorController, TemplateListRow,
};
use crate::template_presets::{EffectParts, TemplateCompletion};
use crate::template_state::{TemplateEditor, TemplateEditorEvent, TemplateRunProgress};

const SMALLER: TypeRole = TypeRole::pixels_less(1.0, 10.0, FontWeight::NORMAL);
const KEYCAP: TypeRole = TypeRole::pixels_less(2.0, 10.0, FontWeight::BOLD);
const MIN_SIZE: (f32, f32) = (360.0, 260.0);
const LIST_WIDTH: f32 = 220.0;
const NARROW_LIST_WIDTH: f32 = 150.0;
const HEADER_HEIGHT: f32 = 32.0;
const TEXT_MIN_HEIGHT: f32 = 64.0;
const TEXT_MAX_ROWS: usize = 100_000;
const COMPLETION_ROW: f32 = 26.0;
const COMPLETION_ROWS: f32 = 8.0;
const ROWS_BEFORE_MEASURED: usize = 40;
const TIP_DELAY: Duration = Duration::from_millis(600);
const LAYER_LIMIT: i64 = 10_000_000;
const TRUST_GUIDE_PANEL: &str = "NodeGraph";

const NEW_TEMPLATE: &str = "template-editor.new";
const NEW_FROM_PRESET: &str = "template-editor.preset";
const GALLERY: &str = "GRID_TEMPLATE_GALLERY";
const DELETE_TEMPLATE: &str = "template-editor.delete";

const NEW_ROWS: [(&str, &str); 9] = [
    ("template syl", "template-editor-template-for-each-syllable"),
    ("template line", "template-editor-template-for-each-line"),
    (
        "template pre-line",
        "template-editor-template-before-each-line",
    ),
    (
        "template char",
        "template-editor-template-for-each-character",
    ),
    (
        "template furi",
        "template-editor-template-for-each-furigana-syllable",
    ),
    ("code once", "template-editor-code-run-once"),
    ("code line", "template-editor-code-for-each-line"),
    ("code syl", "template-editor-code-for-each-syllable"),
    (
        "code furi",
        "template-editor-code-for-each-furigana-syllable",
    ),
];

const TEMPLATE_CLASSES: [(&str, &str); 5] = [
    ("pre-line", "template-editor-line-before-its-syllables"),
    ("line", "template-editor-line-15bb50bf"),
    ("syl", "template-editor-syllable"),
    ("char", "template-editor-character"),
    ("furi", "template-editor-furigana-syllable"),
];
const CODE_CLASSES: [(&str, &str); 4] = [
    ("once", "template-editor-once"),
    ("line", "template-editor-line-15bb50bf"),
    ("syl", "template-editor-syllable"),
    ("furi", "template-editor-furigana-syllable"),
];

const EVERY_STYLE: &str = "template-editor-every-style-not-only";
const TEMPLATE_MODIFIERS: [(&str, &str); 6] = [
    ("noblank", "template-editor-skip-blank-syllables"),
    ("keeptags", "template-editor-keep-the-line-s-override"),
    ("all", EVERY_STYLE),
    ("loop 2", "template-editor-repeat"),
    ("fx name", "template-editor-only-syllables-marked-with-an"),
    ("notext", "template-editor-no-text-tags-only"),
];
const CODE_MODIFIERS: [(&str, &str); 3] = [
    ("noblank", "template-editor-skip-blank-syllables"),
    ("all", EVERY_STYLE),
    ("loop 2", "template-editor-repeat"),
];

fn with_text<R>(cx: &App, f: impl FnOnce(&I18nEntity) -> R) -> Option<R> {
    cx.try_global::<I18nHandle>().map(|h| f(h.0.read(cx)))
}

fn tr(cx: &App, id: &str) -> SharedString {
    with_text(cx, |i18n| i18n.get(id).into_owned())
        .unwrap_or_else(|| id.to_owned())
        .into()
}

fn format(cx: &App, id: &str, args: &FluentArgs) -> SharedString {
    with_text(cx, |i18n| i18n.runtime().format(id, args))
        .unwrap_or_else(|| id.to_owned())
        .into()
}

fn tr_args(cx: &App, id: &str, args: &[&str]) -> SharedString {
    let mut fluent = FluentArgs::new();
    for (i, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), FluentValue::from(*arg));
    }
    format(cx, id, &fluent)
}

fn tr_count(cx: &App, id: &str, count: usize, args: &[&str]) -> SharedString {
    let mut fluent = FluentArgs::new();
    fluent.set("count", FluentValue::from(count));
    for (i, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), FluentValue::from(*arg));
    }
    format(cx, id, &fluent)
}

fn milliseconds(cx: &App, seconds: f64) -> SharedString {
    let ms = seconds * 1000.0;
    if ms >= 1000.0 {
        return tr_args(cx, "template-editor-s", &[&format!("{seconds:.2}")]);
    }
    let shown = if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    };
    tr_args(cx, "template-editor-ms", &[&shown])
}

fn karaoke_lines(cx: &App, count: usize) -> SharedString {
    tr_count(cx, "template-editor-karaoke-lines", count, &[])
}

fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at)
}

fn byte_range(text: &str, chars: (usize, usize)) -> Range<usize> {
    byte_at(text, chars.0)..byte_at(text, chars.1)
}

/// The first line of a Lua message without the chunk names it carries (`[string "…"]:1: `).
fn without_chunk_names(message: &str) -> String {
    let mut rest = message.lines().next().unwrap_or("");
    let mut out = String::new();
    while let Some(at) = rest.find("[string \"") {
        let tail = &rest[at..];
        let name_end = tail.find("\"]:").map(|end| end + 3);
        let after = name_end.and_then(|end| {
            let digits = tail[end..].bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && tail[end + digits..].starts_with(": ")).then_some(end + digits + 2)
        });
        let Some(after) = after else {
            break;
        };
        out.push_str(&rest[..at]);
        rest = &tail[after..];
    }
    out + rest
}

/// `runs` in their theme colours, with a wavy line under `problem`.
fn text_marks(
    runs: &[SyntaxRun],
    problem: Option<Range<usize>>,
    len: usize,
    theme: &ResolvedTheme,
) -> Vec<TextDecoration> {
    let problem = problem.unwrap_or(0..0);
    let underline = UnderlineStyle {
        thickness: px(1.0),
        color: Some(theme.roles.danger().to_hsla()),
        wavy: true,
    };
    let mut cuts: Vec<usize> = runs.iter().flat_map(|run| [run.start, run.end]).collect();
    cuts.extend([0, len, problem.start, problem.end]);
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|cut| {
            let (start, end) = (cut[0], cut[1]);
            let color = runs
                .iter()
                .find(|run| run.start <= start && end <= run.end)
                .and_then(|run| theme.content.syntax[run.role as usize])
                .map(|colour| colour.to_hsla());
            let wrong = problem.start <= start && end <= problem.end;
            (color.is_some() || wrong).then(|| {
                TextDecoration::new(
                    start..end,
                    HighlightStyle {
                        color,
                        underline: wrong.then_some(underline),
                        ..HighlightStyle::default()
                    },
                )
            })
        })
        .collect()
}

fn text_width(window: &Window, cx: &App, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let ui = UiFont::current(cx);
    let run = TextRun {
        len: text.len(),
        font: gpui::font(ui.family),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text.to_owned()), ui.size, &[run], None);
    f32::from(line.width).ceil()
}

#[derive(Debug, Clone, Copy, Default)]
struct PreviewPlace {
    top: Pixels,
    row: Pixels,
}

impl PreviewPlace {
    fn rows_in_view(self, count: usize, scroll: &ScrollHandle) -> Range<usize> {
        if self.row <= px(0.0) {
            return 0..count.min(ROWS_BEFORE_MEASURED);
        }
        let top = -scroll.offset().y - self.top;
        let bottom = top + scroll.bounds().size.height;
        let first = ((top / self.row).floor().max(0.0) as usize).min(count);
        let last = ((bottom / self.row).ceil().max(0.0) as usize).min(count);
        first..last.max(first)
    }
}

type Anchor = Rc<Cell<Option<Bounds<Pixels>>>>;

fn record(anchor: &Anchor) -> impl IntoElement {
    let anchor = Rc::clone(anchor);
    canvas(
        move |bounds, _, _| anchor.set(Some(bounds)),
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A line of text cut off with an ellipsis where its place ends.
fn line_of(text: impl Into<SharedString>, colour: Colour) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(rgba(colour))
        .child(text.into())
}

fn paragraph(text: impl Into<SharedString>, colour: Colour) -> Div {
    div().w_full().text_color(rgba(colour)).child(text.into())
}

fn rule(c: &ControlColours) -> Div {
    div().w_full().h(px(1.0)).flex_shrink_0().bg(rgba(c.line))
}

fn key_cap(key: impl Into<SharedString>, c: &ControlColours, cx: &App) -> Div {
    let ui = UiFont::current(cx);
    let height = f32::from(ui.mono_role_line_height(KEYCAP, cx)) + 2.0;
    div()
        .flex_shrink_0()
        .h(px(height))
        .min_w(px(height))
        .px(px(2.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(2.0))
        .border_1()
        .border_color(rgba(c.muted))
        .text_color(rgba(c.text))
        .mono_role(KEYCAP, cx)
        .child(key.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    New,
    NewTemplate,
    Presets,
}

struct Completion {
    entries: Vec<TemplateCompletion>,
    chosen: usize,
}

impl Completion {
    fn variables(&self) -> bool {
        self.entries
            .first()
            .is_some_and(|entry| entry.name.starts_with('$'))
    }
}

/// Everything one frame draws, read from the controller and the document at once.
struct Shown {
    available: bool,
    editable: bool,
    trusted: bool,
    templates: usize,
    codes: usize,
    karaoke: usize,
    rows: Vec<TemplateListRow>,
    current: Option<LineId>,
    current_number: usize,
    is_code: bool,
    effect: String,
    parts: EffectParts,
    karaok: bool,
    style: String,
    styles: Vec<String>,
    text: String,
    problem: String,
    problem_range: Option<(usize, usize)>,
    outcome_range: Option<(usize, usize)>,
    source: Option<LineId>,
    source_unknown: bool,
    source_number: usize,
    source_style: String,
    source_text: String,
    has_preview: bool,
    preview_kept: bool,
    preview_pending: bool,
    preview_ms: f64,
    preview_count: usize,
    progress: Option<TemplateRunProgress>,
}

impl Shown {
    fn read(editor: &TemplateEditor, session: &DocumentSession, cx: &App) -> Self {
        let c = editor.controller();
        let effect = c.effect(session);
        Self {
            available: c.available(),
            editable: c.editable(),
            trusted: c.trusted(session),
            templates: c.template_count(session),
            codes: c.code_count(session),
            karaoke: c.karaoke_count(session),
            rows: c.templates(session),
            current: c.current(),
            current_number: c.current_number(session),
            is_code: c.current_is_code(session),
            parts: c.effect_parts(&effect, session),
            effect,
            karaok: c.karaok_mode(session),
            style: c.style(session),
            styles: c.styles(session),
            text: c.text(session),
            problem: c.problem(),
            problem_range: c.problem_range(session),
            outcome_range: c.outcome_range(session),
            source: c.source(),
            source_unknown: c.source_unknown(),
            source_number: editor.source_number(cx),
            source_style: c.source_style(session),
            source_text: c.source_text(session),
            has_preview: c.has_preview(),
            preview_kept: c.preview_kept(),
            preview_pending: c.preview_pending(session),
            preview_ms: c.preview_ms(),
            preview_count: c.preview_count(),
            progress: editor.run_progress(),
        }
    }

    fn asks_for_trust(&self) -> bool {
        self.available && !self.trusted && self.templates > 0
    }
}

struct Picker {
    focus: FocusHandle,
    back: Option<FocusHandle>,
}

struct PickerRow {
    id: String,
    text: SharedString,
    keyword: &'static str,
    on: bool,
    radio: bool,
}

/// The Template editor panel (`TemplateEditor.qml`): the file's karaoke templates, the chosen
/// one's fields and text, and a preview of all of them on one karaoke line.
pub struct TemplateEditorView {
    editor: Entity<TemplateEditor>,
    focus: FocusHandle,
    header: HeaderTools,
    list_focus: FocusHandle,
    effect: Entity<InputState>,
    layer: Entity<SpinBox>,
    text: Entity<TextareaState>,
    editable: bool,
    completion: Option<Completion>,
    inserted: Option<String>,
    cursor: usize,
    picker: Option<Picker>,
    menu: Option<OpenMenu>,
    preview_unfolded: bool,
    line_loop: LineLoop,
    size: Rc<Cell<Size<Pixels>>>,
    effect_at: Anchor,
    new_at: Anchor,
    new_template_at: Anchor,
    presets_at: Anchor,
    failing_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    list_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    completion_scroll: ScrollHandle,
    preview_place: Rc<Cell<PreviewPlace>>,
    _menu_closed: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for TemplateEditorView {}

impl TemplateEditorView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = TemplateEditor::of(window, cx);
        let effect = cx.new(|cx| InputState::new(window, cx));
        let layer = cx.new(|cx| SpinBox::new(0, -LAYER_LIMIT, LAYER_LIMIT, window, cx));
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, TEXT_MAX_ROWS));
        let mut subscriptions = vec![
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &TemplateEditorEvent, window, cx| {
                    if *event == TemplateEditorEvent::Changed {
                        this.load(window, cx);
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(&effect, |this, state, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let effect = state.read(cx).value().to_string();
                    this.edit(cx, |c, session| c.set_effect(effect, session));
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    this.edit(cx, TemplateEditorController::commit);
                }
                InputEvent::Focus => {}
            }),
            cx.subscribe(&layer, |this, _, event: &SpinBoxEvent, cx| {
                let SpinBoxEvent::Changed(layer) = *event;
                this.edit(cx, |c, session| {
                    if c.current().is_some() && c.layer(session) != layer {
                        c.set_layer(layer, session);
                    }
                });
            }),
            cx.subscribe(&text, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.text_edited(cx),
                InputEvent::Blur => {
                    this.completion = None;
                    this.edit(cx, TemplateEditorController::commit);
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::PressEnter { .. } => {}
            }),
            cx.observe(&text, |this, text, cx| {
                let cursor = text.read(cx).cursor();
                if cursor != this.cursor {
                    this.cursor = cursor;
                    if this.completion.is_some() {
                        this.complete(cx);
                    }
                }
            }),
        ];
        let shell = shell_window_of(window.window_handle().window_id(), cx)
            .unwrap_or_else(|| active_shell_window(cx));
        let line_loop = LineLoop::new(shell);
        subscriptions.extend(line_loop.redraw_on_change(cx));
        let mut this = Self {
            editor,
            focus: cx.focus_handle(),
            header: HeaderTools::default(),
            list_focus: cx.focus_handle().tab_stop(true),
            effect,
            layer,
            text,
            editable: true,
            completion: None,
            inserted: None,
            cursor: 0,
            picker: None,
            menu: None,
            preview_unfolded: false,
            line_loop,
            size: Rc::default(),
            effect_at: Rc::default(),
            new_at: Rc::default(),
            new_template_at: Rc::default(),
            presets_at: Rc::default(),
            failing_at: Rc::default(),
            list_scroll: ScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
            completion_scroll: ScrollHandle::new(),
            preview_place: Rc::default(),
            _menu_closed: None,
            _subscriptions: subscriptions,
        };
        this.load(window, cx);
        this
    }

    fn edit<R>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TemplateEditorController, &mut DocumentSession) -> R,
    ) -> Option<R> {
        self.editor.update(cx, |editor, cx| editor.edit(cx, f))
    }

    fn read<R>(
        &self,
        cx: &App,
        f: impl FnOnce(&TemplateEditorController, &DocumentSession) -> R,
    ) -> Option<R> {
        let editor = self.editor.read(cx);
        Some(f(editor.controller(), editor.session(cx)?))
    }

    /// Shows what the controller holds in the fields, keeping the caret where it was.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (effect, layer, text) = self
            .read(cx, |c, s| (c.effect(s), c.layer(s), c.text(s)))
            .unwrap_or_default();
        if self.effect.read(cx).value() != effect.as_str() {
            self.effect
                .update(cx, |state, cx| state.set_value(effect, window, cx));
        }
        if self.layer.read(cx).value() != layer {
            self.layer
                .update(cx, |spin, cx| spin.set_value(layer, window, cx));
        }
        if self.text.read(cx).value() != text.as_str() {
            self.text.update(cx, |state, cx| {
                let old = state.value();
                let at = old[..state.cursor()].chars().count();
                let at = byte_at(&text, at);
                state.set_value(text, window, cx);
                state.set_selected_range(at..at, cx);
            });
        }
        let editable = self.read(cx, |c, _| c.editable()).unwrap_or(false);
        if editable != self.editable {
            self.editable = editable;
            self.layer
                .update(cx, |spin, cx| spin.set_disabled(!editable, cx));
        }
        let span = self.source_span(cx);
        self.line_loop.follow(span, cx);
    }

    fn source_span(&self, cx: &App) -> Option<(i64, i64)> {
        self.read(cx, |c, session| {
            c.source()?;
            Some((c.source_start_ms(session), c.source_end_ms(session)))
        })
        .flatten()
    }

    fn text_edited(&mut self, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().to_string();
        self.edit(cx, |c, session| {
            if c.text(session) != text {
                c.set_text(text, session);
            }
        });
        self.complete(cx);
    }

    fn complete(&mut self, cx: &mut Context<Self>) {
        let state = self.text.read(cx);
        let text = state.value().to_string();
        if self.inserted.as_ref() == Some(&text) {
            return;
        }
        self.inserted = None;
        let cursor = text[..state.cursor()].chars().count();
        let entries = self
            .read(cx, |c, session| c.completions(&text, cursor, session))
            .unwrap_or_default();
        self.completion = (!entries.is_empty()).then_some(Completion { entries, chosen: 0 });
        self.completion_scroll.scroll_to_item(0);
        if self.completion.as_ref().is_some_and(Completion::variables) {
            self.edit(cx, |c, session| c.request_values(session));
        }
        cx.notify();
    }

    fn step_completion(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some(completion) = &mut self.completion else {
            return false;
        };
        let count = completion.entries.len() as isize;
        completion.chosen = (completion.chosen as isize + by).rem_euclid(count) as usize;
        self.completion_scroll.scroll_to_item(completion.chosen);
        cx.notify();
        true
    }

    fn insert_completion(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(completion) = self.completion.take() else {
            return false;
        };
        let index = index.unwrap_or(completion.chosen);
        if let Some(entry) = completion.entries.get(index) {
            let (from, to, whole) = {
                let state = self.text.read(cx);
                let text = state.value();
                let (from, to) = (byte_at(&text, entry.from), state.cursor());
                let whole = format!("{}{}{}", &text[..from], entry.insert, &text[to..]);
                (from, to, whole)
            };
            self.inserted = Some(whole);
            let insert = entry.insert.clone();
            self.text.update(cx, |state, cx| {
                state.set_selected_range(from..to, cx);
                state.replace(insert, window, cx);
                state.focus(window, cx);
            });
            self.text_edited(cx);
        }
        cx.notify();
        true
    }

    fn insert_menu_row(&mut self, id: &str, args: &Value, cx: &mut Context<Self>) -> bool {
        match id {
            NEW_TEMPLATE => {
                let effect = args.as_str().unwrap_or_default().to_owned();
                self.edit(cx, |c, session| c.insert_template(&effect, session));
            }
            NEW_FROM_PRESET => {
                let index = args.as_u64().and_then(|i| usize::try_from(i).ok());
                self.edit(cx, |c, session| {
                    index.is_some_and(|index| c.insert_preset(index, session))
                });
            }
            DELETE_TEMPLATE => return self.delete_template(cx),
            _ => return false,
        }
        true
    }

    /// Whether the selected template can be deleted here. In an `.ass` the Grid does that.
    fn can_delete(&self, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        editor.makes_lines_live()
            && self
                .read(cx, |c, _| c.editable() && c.current().is_some())
                .unwrap_or(false)
    }

    fn delete_template(&mut self, cx: &mut Context<Self>) -> bool {
        self.can_delete(cx)
            && self
                .edit(cx, TemplateEditorController::delete_current)
                .unwrap_or(false)
    }

    fn open_row_menu(
        &mut self,
        row: LineId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editor.read(cx).makes_lines_live() {
            return;
        }
        self.edit(cx, |c, session| c.set_current(Some(row), session));
        let delete = MenuItem::literal(DELETE_TEMPLATE, tr(cx, "template-editor-delete"))
            .icon("delete")
            .enabled(self.can_delete(cx));
        let this = cx.weak_entity();
        let menu =
            ContextMenuSpec::new(at, vec![delete.into()]).on_activate(move |id, args, _, cx| {
                this.update(cx, |this, cx| this.insert_menu_row(id, args, cx))
                    .unwrap_or(false)
            });
        show_context_menu(window, cx, menu);
    }

    fn preset_rows(&self, cx: &App) -> Vec<MenuItem> {
        let (presets, usable) = self
            .read(cx, |c, s| (c.presets(), c.karaok_presets_usable(s)))
            .unwrap_or_default();
        presets
            .into_iter()
            .enumerate()
            .map(|(index, preset)| {
                let usable = usable || !preset.kara_ok;
                MenuItem::literal(NEW_FROM_PRESET, preset.title)
                    .args(json!(index))
                    .icon(if preset.kara_ok {
                        "notice-info"
                    } else {
                        "template-editor"
                    })
                    .enabled(usable)
                    .help(if usable {
                        SharedString::from(preset.description)
                    } else {
                        tr(cx, "template-editor-uses-karaok-template-syntax-switch")
                    })
                    .into()
            })
            .collect()
    }

    fn new_rows(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let mut rows: Vec<MenuItem> = NEW_ROWS
            .iter()
            .map(|(effect, text)| {
                let keyword = self
                    .read(cx, |c, session| c.effect_in_mode(effect, session))
                    .unwrap_or_else(|| (*effect).to_owned());
                MenuItem::literal(NEW_TEMPLATE, tr(cx, text))
                    .args(json!(effect))
                    .icon(if effect.starts_with("code") {
                        "run-script"
                    } else {
                        "template-editor"
                    })
                    .detail(keyword)
                    .enabled(true)
                    .into()
            })
            .collect();
        let where_it_goes = if self.editor.read(cx).makes_lines_live() {
            "template-editor-the-new-template-goes-last"
        } else {
            "template-editor-the-new-line-goes-above"
        };
        let note = cx.new(|_| MenuNote(where_it_goes));
        rows.push(MenuItem::Separator);
        rows.extend(self.gallery_args(cx).map(|args| {
            MenuItem::literal(GALLERY, tr(cx, "hss-gallery-open"))
                .args(args)
                .icon("template-editor")
                .enabled(true)
                .into()
        }));
        rows.extend([
            MenuItem::Submenu {
                id: "template-editor-presets".into(),
                label_ftl: "template-editor-from-a-preset-078db356".into(),
                items: self.preset_rows(cx),
                icon: Some("template-editor".into()),
                enabled: None,
                checked: None,
                detail: None,
                needs: &[],
            },
            MenuItem::Separator,
            MenuItem::view(note),
        ]);
        rows
    }

    /// What the template gallery opens with, when it can show this file's karaoke.
    fn gallery_args(&self, cx: &App) -> Option<Value> {
        let commands = cx.try_global::<CommandRegistry>()?;
        let is_live = self.editor.read(cx).makes_lines_live();
        if !is_live || commands.availability(GALLERY, cx) != CommandAvailability::Enabled {
            return None;
        }
        let source = self.read(cx, |c, _| c.source()).flatten();
        Some(json!({ "line": source.map(|line| line.0) }))
    }

    fn open_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.gallery_args(cx) {
            Some(args) => {
                let _ = CommandRegistry::dispatch_global(GALLERY, &args, Some(window), cx);
            }
            None => self.open_menu(OpenMenu::Presets, window, cx),
        }
    }

    fn open_menu(&mut self, menu: OpenMenu, window: &mut Window, cx: &mut Context<Self>) {
        let (anchor, rows) = match menu {
            OpenMenu::New => (self.new_at.get(), self.new_rows(cx)),
            OpenMenu::NewTemplate => (self.new_template_at.get(), self.new_rows(cx)),
            OpenMenu::Presets => (self.presets_at.get(), self.preset_rows(cx)),
        };
        let Some(anchor) = anchor else {
            return;
        };
        let this = cx.weak_entity();
        let spec = ContextMenuSpec::new(anchor.origin, rows)
            .below(anchor)
            .on_activate(move |id, args, _, cx| {
                this.update(cx, |this, cx| this.insert_menu_row(id, args, cx))
                    .unwrap_or(false)
            });
        if show_context_menu(window, cx, spec) {
            self.menu = Some(menu);
            self._menu_closed =
                context_menu_for(window.window_handle().window_id(), cx).map(|host| {
                    cx.observe(&host, |this, host, cx| {
                        if !host.read(cx).is_open() && this.menu.take().is_some() {
                            cx.notify();
                        }
                    })
                });
        }
        cx.notify();
    }

    fn list_width(narrow: bool) -> f32 {
        if narrow {
            NARROW_LIST_WIDTH
        } else {
            LIST_WIDTH
        }
    }

    fn render_unavailable(&self, c: &ControlColours, cx: &App) -> AnyElement {
        div()
            .w_full()
            .p(px(12.0))
            .child(paragraph(
                tr(cx, "template-editor-the-karaoke-templater-runs-on"),
                c.muted,
            ))
            .into_any_element()
    }

    fn render_trust_bar(&self, shown: &Shown, cx: &App) -> AnyElement {
        let asking = if shown.templates == 1 {
            tr(cx, "template-editor-in-this-file-1-template")
        } else {
            tr_args(
                cx,
                "template-editor-in-this-file-templates-run",
                &[&shown.templates.to_string()],
            )
        };
        let editor = self.editor.clone();
        LuaTrustBar::new(
            "template-trust",
            asking,
            move |_, cx| editor.update(cx, TemplateEditor::trust_document),
            |_, cx| {
                cx.open_url(&format!(
                    "{}#lua-trust",
                    guide_url(GuideSurface::Panel, TRUST_GUIDE_PANEL)
                ))
            },
        )
        .into_any_element()
    }

    fn render_applying(
        &self,
        progress: TemplateRunProgress,
        c: &ControlColours,
        cx: &App,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let text = progress.percent.map_or_else(
            || tr(cx, "template-editor-applying-templates-cd254d64"),
            |percent| {
                tr_args(
                    cx,
                    "template-editor-applying-templates-bdfe0949",
                    &[&format!("{percent:.0}")],
                )
            },
        );
        let editor = self.editor.clone();
        let done = progress.percent.unwrap_or(0.0) / 100.0;
        div()
            .w_full()
            .flex_shrink_0()
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .ps_for(dir, px(12.0))
                    .pe_for(dir, px(8.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(line_of(text, c.muted).flex_1())
                    .child(
                        Button::new("template-stop", tr(cx, "template-editor-stop"))
                            .flat()
                            .disabled(progress.stopping)
                            .on_click(move |_, _, cx| {
                                editor.update(cx, TemplateEditor::stop_run);
                            }),
                    ),
            )
            .child(ProgressBar::new("template-progress", Some(done as f32)).height(2.0))
            .into_any_element()
    }

    fn render_outcome(&self, c: &ControlColours, window: &Window, cx: &App) -> Option<AnyElement> {
        let dir = program_direction(cx);
        let outcome = self.editor.read(cx).controller().outcome()?.clone();
        let mut row = div()
            .w_full()
            .flex_shrink_0()
            .ps_for(dir, px(12.0))
            .pe_for(dir, px(8.0))
            .py(px(4.0))
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(8.0))
            .child(div().mt(px(4.0)).children(icon_element(
                "notice-warning",
                16.0,
                c.danger,
                false,
                window,
                cx,
            )))
            .child(
                paragraph(outcome.text, c.text)
                    .flex_1()
                    .min_w_0()
                    .self_center(),
            );
        if let Some(line) = outcome.line {
            let editor = self.editor.clone();
            row = row.child(
                Button::new(
                    "template-show-line",
                    tr(cx, "template-editor-show-the-line"),
                )
                .flat()
                .on_click(move |_, _, cx| {
                    editor.update(cx, |editor, cx| editor.show_line(line, cx));
                }),
            );
        }
        if outcome.run_id > 0 {
            let run_id = outcome.run_id;
            row = row.child(
                Button::new("template-details", tr(cx, "template-editor-details"))
                    .flat()
                    .on_click(move |_, window, cx| {
                        TemplateEditor::show_run(run_id, window, cx);
                    }),
            );
        }
        Some(row.into_any_element())
    }

    fn status_text(&self, shown: &Shown, narrow: bool, cx: &App) -> Option<SharedString> {
        if let Some(applied) = self.editor.read(cx).controller().last_apply() {
            let lines = usize::try_from(applied.lines).unwrap_or_default();
            let from = karaoke_lines(cx, usize::try_from(applied.karaoke_lines).unwrap_or(0));
            return Some(if applied.problems > 0 {
                tr_count(
                    cx,
                    "template-editor-applied-with-problems-lines-from",
                    lines,
                    &[&from],
                )
            } else {
                tr_count(
                    cx,
                    "template-editor-applied-lines-from-in-s",
                    lines,
                    &[&from, &format!("{:.2}", applied.seconds)],
                )
            });
        }
        let mut changed = shown.rows.iter().filter(|row| row.changed);
        let number = changed.next()?.number;
        match changed.count() + 1 {
            _ if narrow => Some(tr(cx, "template-editor-changes-not-applied")),
            1 => Some(tr_args(
                cx,
                "template-editor-line-changed-since-the-last",
                &[&number.to_string()],
            )),
            count => Some(tr_count(
                cx,
                "template-editor-template-lines-changed-since-the",
                count,
                &[],
            )),
        }
    }

    fn render_empty(
        &self,
        shown: &Shown,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .children(icon_element(
                "template-editor",
                24.0,
                c.muted,
                false,
                window,
                cx,
            ))
            .child(line_of(
                tr(cx, "template-editor-no-templates-in-this-file"),
                c.muted,
            ))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(
                        div().relative().child(record(&self.new_template_at)).child(
                            Button::new(
                                "template-new-template",
                                tr(cx, "template-editor-new-template"),
                            )
                            .disabled(!shown.editable)
                            .checked(self.menu == Some(OpenMenu::NewTemplate))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_menu(OpenMenu::NewTemplate, window, cx);
                                },
                            )),
                        ),
                    )
                    .child(
                        div().relative().child(record(&self.presets_at)).child(
                            Button::new(
                                "template-from-preset",
                                tr(cx, "template-editor-from-a-preset-5e9ce4ba"),
                            )
                            .flat()
                            .disabled(!shown.editable)
                            .checked(self.menu == Some(OpenMenu::Presets))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_presets(window, cx)),
                            ),
                        ),
                    ),
            )
            .child(
                paragraph(
                    tr(
                        cx,
                        if self.editor.read(cx).makes_lines_live() {
                            "template-editor-templates-make-effect-lines-live"
                        } else {
                            "template-editor-templates-turn-karaoke-lines-into"
                        },
                    ),
                    c.muted,
                )
                .max_w(px(380.0))
                .text_center(),
            )
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: &TemplateListRow,
        shown: &Shown,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let current = shown.current == Some(row.id);
        let status = if row.problem {
            tr(cx, "template-editor-problem")
        } else if row.seconds < 0.0 {
            SharedString::default()
        } else if row.kind == TemplateKind::Code {
            milliseconds(cx, row.seconds)
        } else {
            let lines = usize::try_from(row.generated).unwrap_or_default();
            format!(
                "{} · {}",
                tr_count(cx, "template-editor-lines", lines, &[]),
                milliseconds(cx, row.seconds)
            )
            .into()
        };
        let number = row.number.to_string();
        let line = tr_args(cx, "template-editor-line-bd5a424b", &[&number]);
        let runs_once = row.kind == TemplateKind::Code
            && self
                .read(cx, |c, session| {
                    c.effect_parts(&row.effect, session).class_name == "once"
                })
                .unwrap_or(false);
        let note = match (runs_once, row.actor.is_empty()) {
            (true, _) => row.actor.clone(),
            (false, true) => row.style.clone(),
            (false, false) => format!("{} · {}", row.style, row.actor),
        };
        let tip: SharedString = if status.is_empty() {
            line
        } else {
            format!("{line} · {status}").into()
        };
        let id = row.id;
        let hover = c.raised;
        div()
            .id(("template-row", index))
            .role(accesskit::Role::ListItem)
            .aria_label(tr_args(
                cx,
                "template-editor-line-baa1bbac",
                &[&number, &row.effect],
            ))
            .aria_description(status)
            .aria_selected(current)
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .rounded(px(4.0))
            .map(|d| {
                if current {
                    d.bg(rgba(c.select))
                } else {
                    d.hover(move |s| s.bg(rgba(hover)))
                }
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        line_of(
                            row.effect.clone(),
                            if row.problem { c.danger } else { c.text },
                        )
                        .flex_1()
                        .text_align_by(&row.effect)
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(!row.problem && row.changed, |d| {
                        d.child(
                            div()
                                .size(px(6.0))
                                .flex_shrink_0()
                                .rounded(px(3.0))
                                .bg(rgba(c.accent)),
                        )
                    }),
            )
            .when(!note.is_empty(), |d| {
                let cell = line_of(note.clone(), c.muted).text_align_by(&note);
                d.child(cell.w_full().mono_role(SMALLER, cx))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit(cx, |c, session| c.set_current(Some(id), session));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_row_menu(id, event.position, window, cx);
                }),
            )
            .hk_tooltip_after(tip, TIP_DELAY)
            .into_any_element()
    }

    fn choose_by_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((rows, current)) = self.read(cx, |c, session| (c.templates(session), c.current()))
        else {
            return false;
        };
        let Some(last) = rows.len().checked_sub(1) else {
            return false;
        };
        let at = rows.iter().position(|row| Some(row.id) == current);
        let next = match (key, at) {
            ("home", _) | ("down", None) => 0,
            ("end", _) | ("up", None) => last,
            ("down", Some(at)) => (at + 1).min(last),
            ("up", Some(at)) => at.saturating_sub(1),
            _ => return false,
        };
        let id = rows[next].id;
        self.edit(cx, |c, session| c.set_current(Some(id), session));
        self.list_scroll.scroll_to_item(next);
        true
    }

    fn render_list(
        &self,
        shown: &Shown,
        narrow: bool,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let ring = tab_focused(&self.list_focus, window, cx);
        let rows: Vec<AnyElement> = shown
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row, shown, c, cx))
            .collect();
        let summary = [
            tr_count(cx, "template-editor-template-lines", shown.templates, &[]),
            tr_count(cx, "template-editor-code-lines", shown.codes, &[]),
            karaoke_lines(cx, shown.karaoke),
        ]
        .join(" · ");
        div()
            .w(px(Self::list_width(narrow)))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("template-list")
                            .role(accesskit::Role::List)
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.list_scroll)
                            .track_focus(&self.list_focus)
                            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                let key = &event.keystroke;
                                let deletes = key.key == "delete" && this.can_delete(cx);
                                if !key.modifiers.modified()
                                    && (deletes && this.delete_template(cx)
                                        || this.choose_by_key(&key.key, cx))
                                {
                                    cx.stop_propagation();
                                }
                            }))
                            .p(px(6.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(rows),
                    )
                    .child(ScrollBar::vertical("template-list-bar", &self.list_scroll))
                    .when(ring, |d| d.child(focus_outline(0.0, -2.0, c))),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .ps_for(dir, px(14.0))
                    .pe_for(dir, px(8.0))
                    .type_role(SMALLER, cx)
                    .text_color(rgba(c.muted))
                    .child(SharedString::from(summary)),
            )
            .child(
                div().p(px(6.0)).flex().flex_row_for(dir).child(
                    div().relative().child(record(&self.new_at)).child(
                        Button::new("template-new", tr(cx, "template-editor-new"))
                            .flat()
                            .icon("add")
                            .disabled(!shown.editable)
                            .checked(self.menu == Some(OpenMenu::New))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_menu(OpenMenu::New, window, cx);
                            })),
                    ),
                ),
            )
            .into_any_element()
    }

    fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            self.close_picker(window, cx);
            return;
        }
        let picker = Picker {
            focus: cx.focus_handle(),
            back: window.focused(cx),
        };
        window.focus(&picker.focus, cx);
        self.picker = Some(picker);
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self.picker.take().and_then(|picker| picker.back) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn render_effect_field(
        &self,
        shown: &Shown,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let ui = UiFont::current(cx);
        let hover = c.hover;
        let choose = tr(cx, "template-editor-choose-what-the-template-runs");
        let button = div()
            .id("template-effect-picker")
            .role(accesskit::Role::Button)
            .aria_label(choose.clone())
            .relative()
            .w(px(22.0))
            .h(px(24.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .text_color(rgba(c.muted))
            .when(self.picker.is_some(), |d| d.bg(rgba(c.pressed)))
            .child("⌄")
            .hk_tooltip(choose);
        let button = if shown.editable {
            let view = cx.entity();
            let (button, ring) = pressable(
                &"template-effect-picker".into(),
                button.hover(move |s| s.bg(rgba(hover))),
                move |window, cx| view.update(cx, |this, cx| this.toggle_picker(window, cx)),
                window,
                cx,
            );
            button.when(ring, |d| d.child(focus_outline(4.0, 0.0, c)))
        } else {
            button
        };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row_for(dir)
            .child(record(&self.effect_at))
            .child(
                div().flex_1().min_w_0().child(
                    TextField::new("template-effect", &self.effect)
                        .aria_label(tr(cx, "template-editor-effect"))
                        .font(ui.mono_family, f32::from(ui.size))
                        .disabled(!shown.editable),
                ),
            )
            .child(button)
            .children(
                self.picker
                    .as_ref()
                    .and_then(|picker| self.render_picker(picker, shown, c, window, cx)),
            )
            .into_any_element()
    }

    fn picker_row(
        row: PickerRow,
        c: &ControlColours,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, FocusHandle) {
        let dir = program_direction(cx);
        let PickerRow {
            id,
            text,
            keyword,
            on,
            radio,
        } = row;
        let id = ElementId::from(SharedString::from(id));
        let hover = c.hover;
        let mark = match (on, radio) {
            (true, true) => "●",
            (true, false) => "✓",
            (false, true) => "○",
            (false, false) => "",
        };
        let element = div()
            .id(id.clone())
            .relative()
            .role(if radio {
                accesskit::Role::RadioButton
            } else {
                accesskit::Role::CheckBox
            })
            .aria_label(text.clone())
            .aria_toggled(on.into())
            .w_full()
            .h(px(28.0))
            .px(px(10.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .hover(move |s| s.bg(rgba(hover)))
            .child(
                div()
                    .w(px(14.0))
                    .flex_shrink_0()
                    .text_center()
                    .text_color(rgba(if on { c.accent } else { c.muted }))
                    .child(mark),
            )
            .child(line_of(text, c.text).flex_1())
            .child(div().mono_font(cx).text_color(rgba(c.muted)).child(keyword));
        let focus = control_focus(&id, None, true, window, cx);
        let (element, ring) = pressable(&id, element, on_press, window, cx);
        let element = element.when(ring, |d| d.child(focus_outline(0.0, -2.0, c)));
        (element.into_any_element(), focus)
    }

    fn render_picker(
        &self,
        picker: &Picker,
        shown: &Shown,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let anchor = self.effect_at.get()?;
        let code = shown.parts.kind == "code";
        let class = match (shown.parts.class_name.as_str(), code) {
            ("", true) => "once",
            ("", false) => "syl",
            (name, _) => name,
        };
        let classes: &[(&'static str, &str)] = if code {
            &CODE_CLASSES
        } else {
            &TEMPLATE_CLASSES
        };
        let modifiers: &[(&'static str, &str)] = if code {
            &CODE_MODIFIERS
        } else {
            &TEMPLATE_MODIFIERS
        };
        let heading = |id: &str, cx: &App| {
            div()
                .px(px(10.0))
                .pb(px(2.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgba(c.muted))
                .child(tr(cx, id))
        };
        let view = cx.entity();
        let mut stops = Vec::new();
        let mut first_stop = 0;
        let mut list = div()
            .py(px(6.0))
            .child(heading("template-editor-runs-for-each", cx));
        for &(name, text) in classes {
            let keyword = match name {
                "pre-line" if shown.karaok => "line",
                "line" if shown.karaok && !code => "lsyl",
                name => name,
            };
            if class == name {
                first_stop = stops.len();
            }
            let view = view.clone();
            let (row, focus) = Self::picker_row(
                PickerRow {
                    id: format!("template-class-{name}"),
                    text: tr(cx, text),
                    keyword,
                    on: class == name,
                    radio: true,
                },
                c,
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.edit(cx, |c, session| {
                            let effect = c.effect_with_class(&c.effect(session), name, session);
                            c.set_effect(effect, session);
                        });
                    });
                },
                window,
                cx,
            );
            stops.push(focus);
            list = list.child(row);
        }
        list = list.child(heading("template-editor-modifiers", cx).pt(px(6.0)));
        for &(word, text) in modifiers {
            let text = if text == EVERY_STYLE {
                tr_args(cx, text, &[&shown.style])
            } else {
                tr(cx, text)
            };
            let on = self
                .read(cx, |c, _| c.has_modifier(&shown.effect, word))
                .unwrap_or(false);
            let keyword = if word == "loop 2" { "loop n" } else { word };
            let view = view.clone();
            let (row, focus) = Self::picker_row(
                PickerRow {
                    id: format!("template-modifier-{word}"),
                    text,
                    keyword,
                    on,
                    radio: false,
                },
                c,
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.edit(cx, |c, session| {
                            let effect =
                                c.effect_with_modifier(&c.effect(session), word, !on, session);
                            c.set_effect(effect, session);
                        });
                    });
                },
                window,
                cx,
            );
            stops.push(focus);
            list = list.child(row);
        }
        let list = list.child(rule(c)).child(
            div()
                .px(px(10.0))
                .pt(px(6.0))
                .type_role(SMALLER, cx)
                .text_color(rgba(c.muted))
                .child(tr(cx, "template-editor-the-effect-text-keeps-the")),
        );
        let popup = popup_surface(c)
            .id("template-effect-popover")
            .track_focus(&picker.focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.modified() {
                    return;
                }
                let at = stops.iter().position(|stop| stop.is_focused(window));
                let last = stops.len() - 1;
                let next = match (key.key.as_str(), at) {
                    ("up" | "down", None) => first_stop,
                    ("up", Some(at)) => at.saturating_sub(1),
                    ("down", Some(at)) => (at + 1).min(last),
                    ("home", _) => 0,
                    ("end", _) => last,
                    _ => return,
                };
                focus_as_tab(&stops[next], window, cx);
                cx.stop_propagation();
            })
            .w(anchor.size.width.max(px(320.0)))
            .on_mouse_down_out(
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if !anchor.contains(&event.position) {
                        this.picker = None;
                        cx.notify();
                    }
                }),
            )
            .child(list);
        Some(popup_at(point(anchor.left(), anchor.bottom() + px(2.0)), popup).into_any_element())
    }

    fn render_fields(
        &self,
        shown: &Shown,
        columns: usize,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let label = |id: &str| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(rgba(c.text))
                .child(tr(cx, id))
        };
        let effect_label = label("template-editor-effect");
        let style_label = label("template-editor-style");
        let layer_label = label("template-editor-layer");
        let editor = self.editor.clone();
        let styles = shown.styles.clone();
        let current = styles.iter().position(|style| *style == shown.style);
        let style = ComboBox::new(
            "template-style",
            styles.iter().cloned().map(SharedString::from).collect(),
            current,
        )
        .display_text(shown.style.clone())
        .aria_label(tr(cx, "template-editor-style"))
        .min_width(0.0)
        .disabled(!shown.editable)
        .on_select(move |index, _, cx| {
            let Some(style) = styles.get(index).cloned() else {
                return;
            };
            editor.update(cx, |editor, cx| {
                editor.edit(cx, |c, session| c.set_style(style, session));
            });
        });
        let layer = div().w(px(80.0)).flex_shrink_0().child(self.layer.clone());
        let effect = self.render_effect_field(shown, c, window, cx);
        let row = || {
            div()
                .w_full()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
        };
        let fields = div().w_full().flex().flex_col().gap(px(6.0));
        match columns {
            2 => {
                let width = [
                    "template-editor-effect",
                    "template-editor-style",
                    "template-editor-layer",
                ]
                .iter()
                .map(|id| text_width(window, cx, &tr(cx, id)))
                .fold(0.0, f32::max);
                fields
                    .child(row().child(effect_label.w(px(width))).child(effect))
                    .child(
                        row()
                            .child(style_label.w(px(width)))
                            .child(div().flex_1().min_w_0().child(style)),
                    )
                    .child(row().child(layer_label.w(px(width))).child(layer))
            }
            4 => fields
                .child(row().child(effect_label))
                .child(row().child(effect))
                .child(
                    row()
                        .child(style_label)
                        .child(div().flex_1().min_w_0().child(style))
                        .child(layer_label)
                        .child(layer),
                ),
            _ => fields.child(
                row()
                    .child(effect_label)
                    .child(effect)
                    .child(style_label)
                    .child(div().w(px(120.0)).flex_shrink_0().child(style))
                    .child(layer_label)
                    .child(layer),
            ),
        }
        .into_any_element()
    }

    fn failing_bounds(&self, range: &Range<usize>, cx: &App) -> Option<Bounds<Pixels>> {
        self.text.read(cx).range_to_bounds(range)
    }

    // MUST KILL: the band is painted from the last frame's text layout, then again if that moved.
    fn render_failing_lines(
        &self,
        range: Range<usize>,
        c: &ControlColours,
        cx: &App,
    ) -> (AnyElement, AnyElement) {
        let band = rgba(with_opacity(c.danger, 0.18));
        let drawn = Rc::clone(&self.failing_at);
        drawn.set(self.failing_bounds(&range, cx));
        let below = Rc::clone(&drawn);
        let text = self.text.clone();
        let under = canvas(
            |_, _, _| {},
            move |frame, _, window, _| {
                if let Some(at) = below.get() {
                    let top = at.top().max(frame.top());
                    let bottom = at.bottom().min(frame.bottom());
                    window.paint_quad(fill(
                        Bounds::new(
                            point(frame.left(), top),
                            size(frame.size.width, (bottom - top).max(px(0.0))),
                        ),
                        band,
                    ));
                }
            },
        );
        let after = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                if text.read(cx).range_to_bounds(&range) != drawn.get() {
                    window.redraw_before_present();
                }
            },
        );
        (
            under.absolute().inset_0().into_any_element(),
            after.absolute().size_0().into_any_element(),
        )
    }

    fn render_text(
        &self,
        shown: &Shown,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let runs = self
            .read(cx, |c, session| c.colour_runs(&shown.text, session))
            .unwrap_or_default();
        let theme = active_theme(cx);
        let marks = text_marks(
            &runs,
            shown
                .problem_range
                .map(|chars| byte_range(&shown.text, chars)),
            shown.text.len(),
            &theme,
        );
        self.text.update(cx, |state, cx| {
            if state.value() == shown.text.as_str() {
                state.set_decorations(marks, cx);
            }
        });
        let focused = self.text.read(cx).focus_handle(cx).is_focused(window);
        let border = if focused {
            c.focus
        } else if shown.problem_range.is_some() {
            c.danger
        } else {
            c.line
        };
        let failing = shown
            .outcome_range
            .map(|chars| self.render_failing_lines(byte_range(&shown.text, chars), c, cx));
        let (under, after) = failing.unzip();
        let ui = UiFont::current(cx);
        let input = padded_text_area(Textarea::new(&self.text))
            .appearance(false)
            .bordered(false)
            .disabled(!shown.editable)
            .aria_label(tr(cx, "template-editor-template-text"))
            .aria_description(shown.problem.clone())
            .font_family(ui.mono_family.clone())
            .text_size(ui.size)
            .line_height(ui.mono_text_line_height(ui.size, cx))
            .text_color(rgba(if shown.editable { c.text } else { c.disabled }));
        let menu = TextMenu::new(&self.text, window, cx);
        let frame = if shown.editable {
            menu.attach(div(), cx)
        } else {
            div()
        };
        frame
            .id("template-text")
            .relative()
            .text_left()
            .flex()
            .flex_col()
            .w_full()
            .min_h(px(TEXT_MIN_HEIGHT))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(border))
            .children(under)
            .child(div().mr(px(-TEXT_AREA_WRAP_ROOM)).child(input))
            .when(shown.editable, |frame| {
                frame.child(room_below_text(&self.text))
            })
            .children(after)
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.step_completion(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.step_completion(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if this.insert_completion(None, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.insert_completion(None, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.completion.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .children(self.render_completion(shown, c, cx))
            .into_any_element()
    }

    fn render_completion(
        &self,
        shown: &Shown,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dir = program_direction(cx);
        let completion = self.completion.as_ref()?;
        let (caret, frame) = {
            let state = self.text.read(cx);
            let cursor = state.cursor();
            (
                state.range_to_bounds(&(cursor..cursor))?,
                state.input_bounds(),
            )
        };
        let width = (self.size.get().width - px(40.0)).clamp(px(280.0), px(420.0));
        let left = (frame.size.width - width).max(px(0.0));
        let at = point(
            (caret.left() - frame.left()).min(left) + frame.left(),
            caret.bottom() + px(2.0),
        );
        let variables = completion.variables();
        let title = if !variables {
            tr(cx, "template-editor-template-functions")
        } else if shown.source.is_none() {
            tr(cx, "template-editor-syllable-variables")
        } else {
            tr_args(
                cx,
                "template-editor-syllable-variables-values-for-line",
                &[&shown.source_number.to_string()],
            )
        };
        let mono = UiFont::mono_family(cx);
        let name_colour = active_theme(cx)
            .content
            .syntax_colour(SyntaxRole::TemplateVariables)
            .unwrap_or(c.text);
        let values = self.editor.read(cx).controller().values();
        let texts: Vec<[SharedString; 3]> = completion
            .entries
            .iter()
            .map(|entry| {
                let value = entry
                    .name
                    .strip_prefix('$')
                    .and_then(|name| values.get(name))
                    .cloned()
                    .unwrap_or_default();
                [
                    entry.name.clone().into(),
                    value.into(),
                    entry.help.clone().into(),
                ]
            })
            .collect();
        let rows: Vec<AnyElement> = texts
            .into_iter()
            .enumerate()
            .map(|(index, [name, value, help])| {
                let chosen = index == completion.chosen;
                let hover = c.raised;
                div()
                    .id(("template-completion", index))
                    .role(accesskit::Role::ListItem)
                    .aria_label(name.clone())
                    .aria_selected(chosen)
                    .w_full()
                    .h(px(COMPLETION_ROW))
                    .flex_shrink_0()
                    .px(px(10.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(10.0))
                    .map(|d| {
                        if chosen {
                            d.bg(rgba(c.select))
                        } else {
                            d.hover(move |s| s.bg(rgba(hover)))
                        }
                    })
                    .child(
                        line_of(name, name_colour)
                            .w(px(90.0))
                            .flex_shrink_0()
                            .text_left()
                            .font_family(mono.clone())
                            .font_weight(FontWeight::BOLD),
                    )
                    .when(variables, |d| {
                        d.child(
                            line_of(value, c.text)
                                .w(px(48.0))
                                .flex_shrink_0()
                                .text_align_for(dir.flipped())
                                .font_weight(FontWeight::BOLD),
                        )
                    })
                    .child(line_of(help, c.muted).flex_1())
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.insert_completion(Some(index), window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let hint = |text: SharedString| {
            div()
                .text_color(rgba(c.muted))
                .whitespace_nowrap()
                .child(text)
        };
        let popup = popup_surface(c)
            .id("template-completions")
            .w(width)
            .text_align_for(dir)
            .on_mouse_down_out(
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if !frame.contains(&event.position) {
                        this.completion = None;
                        cx.notify();
                    }
                }),
            )
            .child(
                line_of(title, c.muted)
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .font_weight(FontWeight::BOLD),
            )
            .child(
                div().relative().child(
                    div()
                        .id("template-completion-list")
                        .role(accesskit::Role::List)
                        .max_h(px(COMPLETION_ROW * COMPLETION_ROWS))
                        .overflow_y_scroll()
                        .track_scroll(&self.completion_scroll)
                        .flex()
                        .flex_col()
                        .children(rows),
                ),
            )
            .child(rule(c))
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(4.0))
                    .pb(px(6.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(key_cap("↑", c, cx))
                    .child(key_cap("↓", c, cx))
                    .child(hint(tr(cx, "template-editor-choose")))
                    .child(key_cap(tr(cx, "template-editor-enter"), c, cx))
                    .child(hint(tr(cx, "template-editor-insert")))
                    .child(key_cap(tr(cx, "template-editor-esc"), c, cx))
                    .child(hint(tr(cx, "template-editor-close"))),
            );
        Some(popup_at(at, popup).into_any_element())
    }

    fn render_problem(
        &self,
        shown: &Shown,
        c: &ControlColours,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let line = tr_args(
            cx,
            if shown.is_code {
                "template-editor-code-line"
            } else {
                "template-editor-template-line"
            },
            &[&shown.current_number.to_string()],
        );
        let said = without_chunk_names(&shown.problem);
        let wrong = shown
            .problem_range
            .map(|chars| shown.text[byte_range(&shown.text, chars)].to_owned())
            .filter(|wrong| !wrong.is_empty());
        let text = match wrong {
            None => SharedString::from(format!("{line}: {said}")),
            Some(wrong) => tr_args(cx, "template-editor-in", &[&line, &wrong, &said]),
        };
        let bold = text.find(line.as_str()).map(|start| {
            (
                start..start + line.len(),
                HighlightStyle::from(FontWeight::BOLD),
            )
        });
        let message = div()
            .id("template-problem-text")
            .flex_1()
            .min_w_0()
            .text_color(rgba(c.text))
            .child(StyledText::new(text).with_highlights(bold));
        let message = if shown.problem.contains('\n') {
            message.hk_tooltip(shown.problem.clone())
        } else {
            message
        };
        div()
            .w_full()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(6.0))
            .children(icon_element("problem", 16.0, c.danger, false, window, cx))
            .child(message)
            .into_any_element()
    }

    fn render_line(
        &self,
        shown: &Shown,
        columns: usize,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let muted = |id: &str| {
            div()
                .max_w_full()
                .text_color(rgba(c.muted))
                .child(tr(cx, id))
        };
        let hint = div()
            .w_full()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .gap(px(4.0))
            .child(key_cap("$", c, cx))
            .child(muted("template-editor-inserts-a-variable"))
            .child(key_cap("!", c, cx))
            .child(muted("template-editor-starts-a-lua-expression-both"));
        div()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.render_fields(shown, columns, c, window, cx))
            .child(self.render_text(shown, c, window, cx))
            .when(!shown.problem.is_empty(), |d| {
                d.child(self.render_problem(shown, c, window, cx))
            })
            .child(hint)
            .into_any_element()
    }

    fn preview_note(&self, shown: &Shown, cx: &App) -> SharedString {
        let number = shown.source_number.to_string();
        if shown.templates == 0 {
            tr(cx, "template-editor-no-templates-yet-add-one")
        } else if shown.asks_for_trust() && shown.source.is_some() {
            tr(cx, "template-editor-nothing-runs-until-you-trust")
        } else if shown.source_unknown {
            tr(cx, "template-editor-these-templates-made-the-active")
        } else if shown.source.is_none() {
            tr(cx, "template-editor-select-a-karaoke-line-to")
        } else if shown.preview_pending {
            tr_args(
                cx,
                "template-editor-running-the-templates-on-line",
                &[&number],
            )
        } else {
            tr_args(cx, "template-editor-no-preview-of-line-the", &[&number])
        }
    }

    fn render_preview(
        &self,
        shown: &Shown,
        narrow: bool,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let folded = narrow && !self.preview_unfolded;
        let (title, note) = if shown.source.is_none() {
            (tr(cx, "template-editor-preview"), String::new())
        } else {
            (
                tr_args(
                    cx,
                    "template-editor-preview-on-line",
                    &[&shown.source_number.to_string()],
                ),
                format!("{} · {}", shown.source_style, shown.source_text),
            )
        };
        let head = div()
            .id("template-preview-head")
            .w_full()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .when(narrow, |d| {
                d.child(div().text_color(rgba(c.muted)).child(if folded {
                    dir.chevron_forward()
                } else {
                    "⌄"
                }))
            })
            .child(line_of(title, c.text).font_weight(FontWeight::BOLD))
            .child(line_of(note.clone(), c.muted).flex_1().text_align_by(&note))
            .when(shown.preview_kept, |d| {
                d.child(
                    line_of(tr(cx, "template-editor-kept-from-the-last-run"), c.warning)
                        .font_weight(FontWeight::BOLD),
                )
            })
            .when(!shown.preview_kept && shown.has_preview, |d| {
                d.child(line_of(
                    format!(
                        "{} · {}",
                        tr_count(cx, "template-editor-lines", shown.preview_count, &[]),
                        milliseconds(cx, shown.preview_ms / 1000.0)
                    ),
                    c.muted,
                ))
            });
        let head = if narrow {
            let view = cx.entity();
            let (head, ring) = pressable(
                &"template-preview-head".into(),
                head.relative()
                    .role(accesskit::Role::Button)
                    .aria_expanded(!folded),
                move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.preview_unfolded = !this.preview_unfolded;
                        cx.notify();
                    });
                },
                window,
                cx,
            );
            head.when(ring, |d| d.child(focus_outline(4.0, 0.0, c)))
        } else {
            head
        };
        let wants_note = shown.source.is_none() || !shown.has_preview || shown.asks_for_trust();
        div()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(head)
            .when(!folded && wants_note, |d| {
                d.child(paragraph(self.preview_note(shown, cx), c.muted))
            })
            .when(!folded && shown.has_preview, |d| {
                d.child(self.preview_table(shown, c, cx))
            })
            .into_any_element()
    }

    fn render_body(
        &self,
        shown: &Shown,
        width: f32,
        c: &ControlColours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dir = program_direction(cx);
        let narrow = width < TEMPLATE_EDITOR_FOLD_WIDTH;
        let columns = match width - Self::list_width(narrow) - 1.0 {
            room if room < 300.0 => 2,
            room if room < 520.0 => 4,
            _ => 6,
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row_for(dir)
            .child(self.render_list(shown, narrow, c, window, cx))
            .child(div().w(px(1.0)).h_full().flex_shrink_0().bg(rgba(c.line)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("template-body")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.body_scroll)
                            .when(shown.current.is_some(), |d| {
                                d.child(self.render_line(shown, columns, c, window, cx))
                                    .child(rule(c))
                            })
                            .child(self.render_preview(shown, narrow, c, window, cx)),
                    )
                    .child(ScrollBar::vertical("template-body-bar", &self.body_scroll)),
            )
            .into_any_element()
    }

    fn header_tools(&self, cx: &mut Context<Self>) -> Vec<HeaderTool> {
        let editor = self.editor.read(cx);
        let c = editor.controller();
        let on_video = c.preview_on_video();
        let (can_apply, has_source) = editor.session(cx).map_or((false, false), |session| {
            (c.can_apply(session), c.source().is_some())
        });
        let lines_come_live = editor.makes_lines_live();
        let looping = self.line_loop.is_looping(cx);
        let view = cx.weak_entity();
        let does = |act: fn(&mut Self, &mut Context<Self>)| {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, act);
            }
        };
        let mut tools = vec![
            HeaderTool::new(
                "template-on-video",
                tr(cx, "template-editor-preview-on-the-video"),
                does(|this, cx| {
                    this.edit(cx, |c, _| c.set_preview_on_video(!c.preview_on_video()));
                }),
            )
            .icon("show")
            .checked(on_video),
            HeaderTool::new(
                "template-loop",
                tr(cx, "template-editor-loop-the-line"),
                does(|this, cx| {
                    if this.line_loop.is_looping(cx) {
                        this.line_loop.stop(cx);
                    } else if let Some(span) = this.source_span(cx) {
                        this.line_loop.start(span, cx);
                    }
                    cx.notify();
                }),
            )
            .icon("loop")
            .checked(looping)
            .enabled(self.line_loop.has_video(cx) && has_source),
            HeaderTool::new(
                "template-apply",
                tr(cx, "template-editor-apply-templates"),
                does(|this, cx| {
                    this.editor.update(cx, |editor, cx| editor.apply(false, cx));
                }),
            )
            .enabled(can_apply),
        ];
        if lines_come_live {
            tools.pop();
        }
        tools
    }

    fn render_toolbar(&self, tools: &[HeaderTool], cx: &App) -> AnyElement {
        let row = header_row(cx).children(tools.iter().take(2).map(HeaderTool::button));
        let Some(apply) = tools.get(2) else {
            return row.into_any_element();
        };
        let dir = program_direction(cx);
        let run = Rc::clone(&apply.run);
        let button = Button::new(apply.id.clone(), apply.text.clone())
            .primary()
            .aria_label(apply.text.clone())
            .disabled(!apply.enabled)
            .on_click(move |_, window, cx| run(window, cx));
        let hint = div()
            .id("template-apply-hint")
            .ms_for(dir, px(6.0))
            .child(button);
        let has_problems = self.editor.read(cx).controller().has_problems();
        let hint = if !apply.enabled && has_problems {
            hint.hk_tooltip_after(tr(cx, "template-editor-apply-is-off-while-a"), TIP_DELAY)
        } else {
            hint
        };
        row.child(hint).into_any_element()
    }
}

fn popup_surface(c: &ControlColours) -> Div {
    div()
        .occlude()
        .bg(rgba(c.panel))
        .rounded(px(4.0))
        .border_1()
        .border_color(rgba(c.line))
        .text_color(rgba(c.text))
}

fn popup_at(at: Point<Pixels>, popup: impl IntoElement) -> impl IntoElement {
    deferred(
        anchored()
            .position(at)
            .snap_to_window_with_margin(px(4.0))
            .child(div().child(popup).child(hikari_shell::covers_web_views())),
    )
    .with_priority(1)
}

impl TemplateEditorView {
    fn preview_table(&self, shown: &Shown, c: &ControlColours, cx: &App) -> AnyElement {
        let dir = program_direction(cx);
        let cells = |layer: AnyElement, start: AnyElement, end: AnyElement, text: AnyElement| {
            div()
                .w_full()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .ms_for(dir, px(8.0))
                        .w(px(16.0))
                        .flex_shrink_0()
                        .child(layer),
                )
                .child(div().w(px(72.0)).flex_shrink_0().child(start))
                .child(div().w(px(72.0)).flex_shrink_0().child(end))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ms_for(dir.flipped(), px(8.0))
                        .child(text),
                )
        };
        let heading = |id: &str| line_of(tr(cx, id), c.muted).into_any_element();
        let value = |text: String| line_of(text, c.text).into_any_element();
        let place = self.preview_place.get();
        let range = place.rows_in_view(shown.preview_count, &self.body_scroll);
        let (first, drawn) = (range.start, range.len());
        let above = place.row * first as f32;
        let below = place.row * (shown.preview_count - range.end) as f32;
        let rows = self
            .editor
            .read(cx)
            .controller()
            .preview_rows(range)
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let index = first + index;
                let text = line_of(row.text.clone(), c.muted)
                    .mono_font(cx)
                    .text_align_by(&row.text)
                    .into_any_element();
                div()
                    .id(("template-preview-row", index))
                    .role(accesskit::Role::ListItem)
                    .aria_label(format!("{} {} {}", row.start, row.end, row.text))
                    .relative()
                    .w_full()
                    .py(px(3.0))
                    .when(row.own, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.0))
                                .bg(rgba(c.accent)),
                        )
                    })
                    .child(cells(
                        value(row.layer.to_string()),
                        value(row.start.clone()),
                        value(row.end.clone()),
                        text,
                    ))
            });
        div()
            .w_full()
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .child(
                div()
                    .id("template-preview-list")
                    .role(accesskit::Role::List)
                    .w_full()
                    .when(shown.preview_kept, |d| d.opacity(0.6))
                    .child(cells(
                        heading("template-editor-l"),
                        heading("template-editor-start"),
                        heading("template-editor-end"),
                        heading("template-editor-text-4c8f9839"),
                    ))
                    .child(div().h(above))
                    .child(
                        div()
                            .relative()
                            .child(self.record_preview_place(above, drawn))
                            .children(rows),
                    )
                    .child(div().h(below)),
            )
            .into_any_element()
    }

    fn record_preview_place(&self, above: Pixels, drawn: usize) -> impl IntoElement {
        let kept = Rc::clone(&self.preview_place);
        let scroll = self.body_scroll.clone();
        canvas(
            move |bounds, window, _| {
                let old = kept.get();
                let top = bounds.top() - above - scroll.bounds().top() - scroll.offset().y;
                let row = if drawn == 0 {
                    old.row
                } else {
                    bounds.size.height * (drawn as f32).recip()
                };
                if (top - old.top).abs() > px(0.5) || (row - old.row).abs() > px(0.5) {
                    kept.set(PreviewPlace { top, row });
                    window.redraw_before_present();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// The note under the rows of the New menu.
struct MenuNote(&'static str);

impl Render for MenuNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        div()
            .w(px(300.0))
            .px(px(12.0))
            .pt(px(2.0))
            .pb(px(6.0))
            .type_role(SMALLER, cx)
            .text_color(rgba(c.muted))
            .child(tr(cx, self.0))
    }
}

impl Focusable for TemplateEditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for TemplateEditorView {
    fn panel_name(&self) -> &'static str {
        PANEL_TEMPLATE_EDITOR
    }

    fn min_size(&self, _cx: &App) -> Option<Size<Pixels>> {
        Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1)))
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.set_shown(active, cx));
    }

    fn on_removed(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.set_shown(false, cx));
    }
}

impl Panel for TemplateEditorView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr(cx, "template-editor-template-editor")
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let tools = self.header_tools(cx);
        let row = self.render_toolbar(&tools, cx);
        self.header
            .fit(PANEL_TEMPLATE_EDITOR, tools, row, window, cx)
    }
}

impl Render for TemplateEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        let c = ControlColours::active(cx);
        let measured = Rc::clone(&self.size);
        let width = f32::from(measured.get().width);
        let shown = {
            let editor = self.editor.read(cx);
            editor
                .session(cx)
                .map(|session| Shown::read(editor, session, cx))
        };
        let mut root = control_scope(div())
            .id("template-editor")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .text_align_for(dir)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.picker.is_some() {
                    this.close_picker(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        if measured.replace(bounds.size).width != bounds.size.width {
                            window.redraw_before_present();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        let Some(shown) = shown.filter(|shown| shown.available) else {
            return root.child(self.render_unavailable(&c, cx));
        };
        if shown.asks_for_trust() {
            root = root.child(self.render_trust_bar(&shown, cx));
        }
        let narrow = width < TEMPLATE_EDITOR_FOLD_WIDTH;
        let status = shown
            .progress
            .map(|progress| self.render_applying(progress, &c, cx))
            .or_else(|| self.render_outcome(&c, window, cx))
            .or_else(|| {
                self.status_text(&shown, narrow, cx).map(|text| {
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .ps_for(dir, px(12.0))
                        .pe_for(dir, px(8.0))
                        .py(px(4.0))
                        .child(paragraph(text, c.muted).line_clamp(2))
                        .into_any_element()
                })
            });
        if let Some(status) = status {
            root = root.child(status).child(rule(&c));
        }
        if shown.templates + shown.codes == 0 {
            root.child(self.render_empty(&shown, &c, window, cx))
        } else {
            root.child(self.render_body(&shown, width, &c, window, cx))
        }
    }
}

/// The Template editor panel.
pub struct TemplateEditorRegistration;

impl PanelRegistration for TemplateEditorRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut descriptor =
            PanelDescriptor::new(PANEL_TEMPLATE_EDITOR, "template-editor-template-editor");
        descriptor.preferred_placement = DockPlacement::Center;
        descriptor.icon = Some("template-editor".into());
        descriptor
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let view = cx.new(|cx| TemplateEditorView::new(window, cx));
        DockPanelEntry::new(meta, view)
    }
}
