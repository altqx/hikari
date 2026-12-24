use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EntityId, FocusHandle,
    Focusable, IntoElement, MouseButton, Pixels, Render, Rgba, SharedString, Stateful,
    Subscription, Task, Window, div, prelude::*, px, rgb,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_document::DocumentSession;
use hikari_hss::EffectKind;
use hikari_hss_generate::{layer_items, layer_options};
use hikari_hss_session::{
    EffectRefusal, HssBinding, HssEditError, apply_effect, check_effect, effect_of,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{
    CheckBox, ControlColours, FieldAlign, Segment, SegmentedButtons, drawn_button, rgba,
};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, CommandRegistry, DialogContent,
    DialogWindowSpec, I18nHandle, LocaleDirectionExt as _, Modality, PreviewSource, SettingsHandle,
    TagColour, ToastHandle, ToastLevel, VideoChange, WorkspaceHandle, colour_to_rgba, dialog_body,
    dialog_text_size, hide_from_video, open_dialog_window, show_on_video,
};
use hikari_subtitle::LineId;
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    GlowLayer, LayerOptions, LayerPlan, LayerProblem, MAX_BUILT_LINES, MAX_GLOWS, MAX_SHADOW_STEPS,
    UnderBorder, apply_layer_plan, build_layer_stacks, decode_colour, plan_layers,
};
use serde_json::{Map, Value, json};

use crate::commands::shell_for;
use crate::dialog_kit::{
    DialogHandle, TextBoxes, check_box, flipping, icon_push_button, push_button,
};
use crate::grid_lines::ShownLines;
use crate::host::{commit_typed_text, editable_session_entity};
use crate::typeset_commands::when_editing;
use crate::views::translate;
use crate::widgets::{BoundsCell, Palette, bounds_probe, column, icon, row, tip_builder};
use crate::window_tools::{ToolDialog, dialog_opened, open_dialog, set_view_in, shell_of, view_in};

const FIELD_WIDTH: f32 = 56.0;
const SHORT_FIELD_WIDTH: f32 = 48.0;

fn format(cx: &App, id: &str, count: Option<i64>, args: &[(&'static str, String)]) -> String {
    let mut fa = FluentArgs::new();
    if let Some(n) = count {
        fa.set("count", n);
    }
    for (k, v) in args {
        fa.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &fa))
        .unwrap_or_else(|| id.to_owned())
}

fn json_text(value: Option<&Value>, fallback: &str) -> String {
    match value {
        None | Some(Value::Null) => fallback.to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(_) => fallback.to_owned(),
    }
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok()
}

fn colour_of(text: &str) -> Option<hikari_visual_tools::Colour> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut c = decode_colour(text.as_bytes());
    c.a = 0;
    Some(c)
}

fn alpha_of(text: &str, fallback: i32) -> i32 {
    i32::from_str_radix(text.trim(), 16).map_or(fallback, |a| a.clamp(0, 255))
}

fn rgb_of(ass: &str) -> Option<(u8, u8, u8)> {
    let s = ass.trim();
    let s = s.strip_prefix('&').unwrap_or(s);
    let s = s.strip_prefix('H').unwrap_or(s);
    let digits: String = s
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .take(8)
        .collect();
    let v = u32::from_str_radix(&digits, 16).ok()?;
    Some((
        (v & 0xFF) as u8,
        ((v >> 8) & 0xFF) as u8,
        ((v >> 16) & 0xFF) as u8,
    ))
}

fn ass_text((r, g, b): (u8, u8, u8)) -> String {
    format!("&H{b:02X}{g:02X}{r:02X}&")
}

fn rgba_of((r, g, b): (u8, u8, u8)) -> Rgba {
    rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
}

#[derive(Clone, Debug, PartialEq)]
struct GlowRow {
    blur: String,
    border: String,
    colour: String,
    alpha: String,
}

impl Default for GlowRow {
    fn default() -> Self {
        Self {
            blur: "3".to_owned(),
            border: "+0".to_owned(),
            colour: String::new(),
            alpha: "80".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Form {
    glow: bool,
    glows: Vec<GlowRow>,
    border: bool,
    under_transparent: bool,
    border_blur: String,
    fade_fix: bool,
    fade_ms: String,
    second: bool,
    second_width: String,
    second_colour: String,
    shadow: bool,
    steps: String,
    near_colour: String,
    far_colour: String,
    near_alpha: String,
    far_alpha: String,
    default_blur: String,
}

impl Form {
    fn from_json(o: &Map<String, Value>) -> Self {
        let text = |key: &str, fallback: &str| json_text(o.get(key), fallback);
        let glows: Vec<GlowRow> = match o.get("glows") {
            Some(Value::Array(rows)) if !rows.is_empty() => rows
                .iter()
                .take(MAX_GLOWS)
                .map(|g| {
                    let field = |key: &str, fallback: &str| json_text(g.get(key), fallback);
                    GlowRow {
                        blur: field("blur", "3"),
                        border: field("border", "+0"),
                        colour: field("colour", ""),
                        alpha: field("alpha", "80"),
                    }
                })
                .collect(),
            _ => vec![GlowRow::default()],
        };
        Self {
            glow: o.get("glow") != Some(&Value::Bool(false)),
            glows,
            border: o.get("border") != Some(&Value::Bool(false)),
            under_transparent: o.get("under").and_then(Value::as_str) == Some("transparent"),
            border_blur: text("borderBlur", ""),
            fade_fix: o.get("fadeFix") != Some(&Value::Bool(false)),
            fade_ms: text("fadeMs", "45"),
            second: o.get("secondBorder") == Some(&Value::Bool(true)),
            second_width: text("secondWidth", "2"),
            second_colour: text("secondColour", ""),
            shadow: o.get("shadow") == Some(&Value::Bool(true)),
            steps: text("steps", ""),
            near_colour: text("nearColour", ""),
            far_colour: text("farColour", ""),
            near_alpha: text("nearAlpha", "00"),
            far_alpha: text("farAlpha", "A0"),
            default_blur: text("defaultBlur", "0.6"),
        }
    }

    fn remembered(cx: &App) -> Self {
        let raw = cx
            .try_global::<SettingsHandle>()
            .map(|h| {
                h.0.read(cx)
                    .text(ids::TYPESETTING_LAYER_OPTIONS, WindowId(0))
            })
            .unwrap_or_default();
        match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => Self::from_json(&map),
            _ => Self::from_json(&Map::new()),
        }
    }

    fn of_options(options: &LayerOptions) -> Self {
        match serde_json::from_str::<Value>(&options.to_settings_json()) {
            Ok(Value::Object(map)) => Self::from_json(&map),
            _ => Self::from_json(&Map::new()),
        }
    }

    /// The settings of the layers the active Line of a `.hss` has, or of the first selected one.
    fn of_selected_block(shell: WindowId, cx: &App) -> Option<Self> {
        let entity = editable_session_entity(shell, cx)?;
        let session = entity.read(cx).session();
        let selection = session.selection();
        let active = selection
            .active
            .filter(|id| selection.selected.contains(id));
        let line = active.or_else(|| selection.selected.first().copied())?;
        let block = effect_of(session.document(), line, &EffectKind::Layers)?;
        Some(Self::of_options(&layer_options(&block.items).ok()?))
    }

    fn to_json(&self) -> Value {
        let glows: Vec<Value> = self
            .glows
            .iter()
            .map(|g| {
                json!({
                    "blur": g.blur,
                    "border": g.border,
                    "colour": g.colour,
                    "alpha": g.alpha,
                })
            })
            .collect();
        json!({
            "glow": self.glow,
            "glows": glows,
            "border": self.border,
            "under": if self.under_transparent { "transparent" } else { "border" },
            "borderBlur": self.border_blur,
            "fadeFix": self.fade_fix,
            "fadeMs": self.fade_ms,
            "secondBorder": self.second,
            "secondWidth": self.second_width,
            "secondColour": self.second_colour,
            "shadow": self.shadow,
            "steps": self.steps,
            "nearColour": self.near_colour,
            "farColour": self.far_colour,
            "nearAlpha": self.near_alpha,
            "farAlpha": self.far_alpha,
            "defaultBlur": self.default_blur,
        })
    }

    fn options(&self) -> LayerOptions {
        let mut out = LayerOptions::default();
        let real = |text: &str, fallback: f64| number(text).unwrap_or(fallback);
        out.glow = self.glow;
        out.glows = self
            .glows
            .iter()
            .map(|g| {
                let d = GlowLayer::default();
                GlowLayer {
                    blur: real(&g.blur, d.blur),
                    border: real(&g.border, d.border),
                    colour: colour_of(&g.colour),
                    alpha: alpha_of(&g.alpha, d.alpha),
                }
            })
            .collect();
        out.border = self.border;
        out.under = if self.under_transparent {
            UnderBorder::Transparent
        } else {
            UnderBorder::BorderColour
        };
        out.border_blur = number(&self.border_blur);
        out.fade_fix = self.fade_fix;
        out.fade_ms = real(&self.fade_ms, f64::from(out.fade_ms)) as i32;
        out.second_border = self.second;
        out.second_width = real(&self.second_width, out.second_width);
        out.second_colour = colour_of(&self.second_colour);
        out.shadow = self.shadow;
        if let Some(steps) = number(&self.steps) {
            out.steps = Some(steps as i32);
        }
        out.near_colour = colour_of(&self.near_colour);
        out.far_colour = colour_of(&self.far_colour);
        out.near_alpha = alpha_of(&self.near_alpha, out.near_alpha);
        out.far_alpha = alpha_of(&self.far_alpha, out.far_alpha);
        out.default_blur = real(&self.default_blur, out.default_blur);
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusKind {
    Idle,
    Ok,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
struct Status {
    kind: StatusKind,
    text: String,
    can_apply: bool,
}

impl Status {
    fn new(kind: StatusKind, text: String, can_apply: bool) -> Self {
        Self {
            kind,
            text,
            can_apply,
        }
    }
}

fn problem_text(problem: LayerProblem, cx: &App) -> String {
    match problem {
        LayerProblem::NothingOn => translate(cx, "layers-turn-on-glow-border-or").to_string(),
        LayerProblem::NoLines => translate(cx, "layers-select-the-lines-to-build").to_string(),
        LayerProblem::TooManyGlows => format(
            cx,
            "layers-at-most-glow-layer-s",
            Some(MAX_GLOWS as i64),
            &[],
        ),
        LayerProblem::TooManySteps => format(
            cx,
            "layers-a-shadow-can-have-at",
            Some(i64::from(MAX_SHADOW_STEPS)),
            &[],
        ),
        LayerProblem::TooManyLines => format(
            cx,
            "layers-that-builds-more-than-line",
            Some(MAX_BUILT_LINES as i64),
            &[],
        ),
    }
}

fn refusal_text(refusal: &EffectRefusal, cx: &App) -> String {
    let id = match refusal {
        EffectRefusal::OtherGenerator(_) => "hss-effect-other-generator",
        EffectRefusal::NotALine(_) => "hss-effect-not-a-line",
        EffectRefusal::Id(_) => "hss-effect-not-saved",
    };
    translate(cx, id).to_string()
}

fn planned_lines(plan: &LayerPlan) -> Vec<LineId> {
    plan.sources.iter().map(|source| source.id).collect()
}

fn plan_text(plan: &LayerPlan, cx: &App) -> String {
    let mut text = match plan.sources.as_slice() {
        [] => translate(cx, "layers-nothing-to-build-for-the").to_string(),
        [s] => format!(
            "{} {}",
            format(
                cx,
                "layers-builds-line-s-under-line",
                Some(plan.built as i64),
                &[("arg1", s.row.to_string())],
            ),
            format(
                cx,
                "layers-it-moves-up-from-layer",
                None,
                &[
                    ("arg1", s.layer.to_string()),
                    ("arg2", s.new_layer.to_string())
                ],
            ),
        ),
        _ => format!(
            "{} {}",
            format(
                cx,
                "layers-builds-line-s-under-the",
                Some(plan.built as i64),
                &[],
            ),
            translate(cx, "layers-each-moves-up-by-the"),
        ),
    };
    if plan.skipped_border > 0 {
        text.push(' ');
        text.push_str(&format(
            cx,
            "layers-line-s-have-no-border",
            Some(plan.skipped_border as i64),
            &[],
        ));
    }
    if plan.skipped_shadow > 0 {
        text.push(' ');
        text.push_str(&format(
            cx,
            "layers-line-s-have-a-shadow",
            Some(plan.skipped_shadow as i64),
            &[],
        ));
    }
    text
}

fn check_layers(shell: WindowId, o: &LayerOptions, cx: &App) -> Status {
    let Some(entity) = editable_session_entity(shell, cx) else {
        return Status::new(StatusKind::Idle, String::new(), false);
    };
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    let session = entity.read(cx).session();
    match plan_layers(
        session.document(),
        &session.selection().selected,
        o,
        Some(&shown),
    ) {
        Err(problem) => Status::new(StatusKind::Error, problem_text(problem, cx), false),
        Ok(plan) if plan.sources.is_empty() => {
            Status::new(StatusKind::Error, plan_text(&plan, cx), false)
        }
        Ok(plan)
            if let Err(refusal) = check_effect(
                session.document(),
                &planned_lines(&plan),
                &EffectKind::Layers,
            ) =>
        {
            Status::new(StatusKind::Error, refusal_text(&refusal, cx), false)
        }
        Ok(plan) => match plan.covered.first() {
            Some(c) => Status::new(
                StatusKind::Warning,
                format(
                    cx,
                    "layers-line-layer-is-shown-with",
                    None,
                    &[
                        ("arg1", c.row.to_string()),
                        ("arg2", c.layer.to_string()),
                        ("arg3", c.source_row.to_string()),
                    ],
                ),
                true,
            ),
            None => Status::new(StatusKind::Ok, plan_text(&plan, cx), true),
        },
    }
}

fn preview_change(shell: WindowId, o: LayerOptions, session: &DocumentSession) -> VideoChange {
    let selected = session.selection().selected.clone();
    Rc::new(move |document, cx| {
        let filter = ShownLines::now(shell, cx);
        let shown = |id| filter.contains(id);
        let mut changed = document.clone();
        if let Ok(plan) = plan_layers(document, &selected, &o, Some(&shown)) {
            let _ = apply_layer_plan(&mut changed, &plan);
        }
        changed
    })
}

enum BuildFailure {
    Problem(LayerProblem),
    Empty(LayerPlan),
    Effect(EffectRefusal),
    Refused,
}

fn build_layers_now(shell: WindowId, o: &LayerOptions, cx: &mut App) -> Result<usize, String> {
    let Some(entity) = editable_session_entity(shell, cx) else {
        return Err(translate(cx, "layers-the-layers-can-t-be").to_string());
    };
    let filter = ShownLines::now(shell, cx);
    let result = entity.update(cx, |doc, dcx| {
        doc.update_session(dcx, |session| -> Result<usize, BuildFailure> {
            let shown = |id| filter.contains(id);
            let plan = plan_layers(
                session.document(),
                &session.selection().selected,
                o,
                Some(&shown),
            )
            .map_err(BuildFailure::Problem)?;
            if plan.sources.is_empty() {
                return Err(BuildFailure::Empty(plan));
            }
            if HssBinding::of(session.document()).is_some() {
                let items = layer_items(o);
                let lines = planned_lines(&plan);
                let name = "Blur and glow layers";
                return apply_effect(session, name, &lines, &EffectKind::Layers, &items)
                    .map(|()| plan.built)
                    .map_err(|why| match why {
                        HssEditError::Edit(refusal) => BuildFailure::Effect(refusal),
                        _ => BuildFailure::Refused,
                    });
            }
            let before = session.document().lines().count();
            build_layer_stacks(session, o, Some(&shown)).map_err(|_| BuildFailure::Refused)?;
            Ok(session.document().lines().count().saturating_sub(before))
        })
    });
    result.map_err(|failure| match failure {
        BuildFailure::Problem(p) => problem_text(p, cx),
        BuildFailure::Empty(plan) => plan_text(&plan, cx),
        BuildFailure::Effect(refusal) => refusal_text(&refusal, cx),
        BuildFailure::Refused => translate(cx, "layers-the-layers-can-t-be").to_string(),
    })
}

fn save_options(form: &Form, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let text = form.to_json().to_string();
    let _ = settings.update(cx, |s, scx| {
        s.set(
            ids::TYPESETTING_LAYER_OPTIONS,
            SettingValue::Text(text),
            scx,
        )
    });
}

fn repeat_blur_and_glow(shell: WindowId, cx: &mut App) -> (bool, String) {
    let raw = cx
        .try_global::<SettingsHandle>()
        .map(|h| {
            h.0.read(cx)
                .text(ids::TYPESETTING_LAYER_OPTIONS, WindowId(0))
        })
        .unwrap_or_default();
    let Ok(Value::Object(saved)) = serde_json::from_str::<Value>(&raw) else {
        return (
            false,
            translate(cx, "layers-build-layers-once-from-blur").to_string(),
        );
    };
    match build_layers_now(shell, &Form::from_json(&saved).options(), cx) {
        Ok(built) => (
            true,
            format(cx, "layers-built-layer-line-s", Some(built as i64), &[]),
        ),
        Err(failure) => (false, failure),
    }
}

pub(crate) fn toast(ok: bool, text: String, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let level = if ok {
            ToastLevel::Info
        } else {
            ToastLevel::Warning
        };
        toasts.update(cx, |t, cx| {
            t.push(level, text, None, cx);
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FieldId {
    GlowBlur(usize),
    GlowBorder(usize),
    GlowAlpha(usize),
    BorderBlur,
    FadeMs,
    SecondWidth,
    Steps,
    NearAlpha,
    FarAlpha,
    DefaultBlur,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColourTarget {
    Glow(usize),
    Second,
    Near,
    Far,
}

struct Spec {
    width: f32,
    placeholder: Option<SharedString>,
    enabled: bool,
    name: SharedString,
}

struct ColourEdit {
    target: ColourTarget,
    before: String,
    ended: bool,
}

type StatusKey = (String, u64, BTreeSet<LineId>);

/// qt-final `BlurAndGlowLayersDialog`: builds glow, border and shadow layer stacks under the selected lines.
pub struct BlurGlowWindow {
    shell: WindowId,
    focus: FocusHandle,
    build_focus: FocusHandle,
    handle: DialogHandle,
    form: Form,
    document: Option<EntityId>,
    failure: String,
    preview: bool,
    preview_shown: bool,
    closing: bool,
    fields: TextBoxes<FieldId, Self>,
    colour: Option<ColourEdit>,
    picker: Option<Entity<ColourPopover>>,
    status: Option<(StatusKey, Status)>,
    preview_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BlurGlowWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn active_document(shell: WindowId, cx: &App) -> Option<EntityId> {
    editable_session_entity(shell, cx).map(|e| e.entity_id())
}

impl BlurGlowWindow {
    fn new(shell: WindowId, handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, move |this, _, cx| {
                if this.document != active_document(shell, cx) {
                    this.reject(cx);
                    return;
                }
                this.changed(cx);
            }));
        }
        if let Some(session) = editable_session_entity(shell, cx) {
            subscriptions.push(cx.observe(&session, |this, _, cx| this.changed(cx)));
        }
        subscriptions.push(cx.on_release(|this, cx| {
            if this.preview_shown {
                hide_from_video(PreviewSource::Layers(this.shell), cx);
            }
        }));
        let form = Form::of_selected_block(shell, cx);
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            build_focus: cx.focus_handle().tab_stop(true),
            handle,
            form: form.unwrap_or_else(|| Form::remembered(cx)),
            document: active_document(shell, cx),
            failure: String::new(),
            preview: true,
            preview_shown: false,
            closing: false,
            fields: TextBoxes::new(|this, field, text, cx| {
                if let Some(value) = this.field_mut(field)
                    && *value != text
                {
                    *value = text;
                    this.edited(cx);
                }
            }),
            colour: None,
            picker: None,
            status: None,
            preview_task: None,
            _subscriptions: subscriptions,
        };
        this.schedule_preview(cx);
        this
    }

    fn show_selected_block(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = Form::of_selected_block(self.shell, cx) {
            self.drop_colour_edit(cx);
            self.form = form;
            self.edited(cx);
        }
    }

    fn status(&mut self, cx: &App) -> Status {
        let session = editable_session_entity(self.shell, cx);
        let key = (
            self.form.to_json().to_string(),
            session
                .as_ref()
                .map_or(0, |e| e.read(cx).session().revision()),
            session
                .as_ref()
                .map(|e| e.read(cx).session().selection().selected.clone())
                .unwrap_or_default(),
        );
        if let Some((cached, status)) = &self.status
            && *cached == key
        {
            return status.clone();
        }
        let status = check_layers(self.shell, &self.form.options(), cx);
        self.status = Some((key, status.clone()));
        status
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.schedule_preview(cx);
        cx.notify();
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.failure.clear();
        self.changed(cx);
    }

    fn schedule_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let _ = this.update(cx, |w, cx| w.run_preview(cx));
        }));
    }

    fn run_preview(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if self.preview
            && self.status(cx).can_apply
            && let Some(session) = editable_session_entity(self.shell, cx)
        {
            let change =
                preview_change(self.shell, self.form.options(), session.read(cx).session());
            show_on_video(PreviewSource::Layers(self.shell), &session, change, cx);
            self.preview_shown = true;
            return;
        }
        if self.preview_shown {
            self.preview_shown = false;
            hide_from_video(PreviewSource::Layers(self.shell), cx);
        }
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        self.preview_task = None;
        if self.preview_shown {
            self.preview_shown = false;
            hide_from_video(PreviewSource::Layers(self.shell), cx);
        }
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn build(&mut self, cx: &mut Context<Self>) {
        if !self.status(cx).can_apply || self.document != active_document(self.shell, cx) {
            return;
        }
        self.preview_task = None;
        let held = self.preview_shown;
        if held {
            self.preview_shown = false;
            hide_from_video(PreviewSource::Layers(self.shell), cx);
        }
        match build_layers_now(self.shell, &self.form.options(), cx) {
            Ok(_) => {
                save_options(&self.form, cx);
                self.accept(cx);
            }
            Err(failure) => {
                self.failure = failure;
                if held {
                    self.run_preview(cx);
                }
                cx.notify();
            }
        }
    }

    fn field_text(&self, field: FieldId) -> Option<&String> {
        let f = &self.form;
        Some(match field {
            FieldId::GlowBlur(i) => &f.glows.get(i)?.blur,
            FieldId::GlowBorder(i) => &f.glows.get(i)?.border,
            FieldId::GlowAlpha(i) => &f.glows.get(i)?.alpha,
            FieldId::BorderBlur => &f.border_blur,
            FieldId::FadeMs => &f.fade_ms,
            FieldId::SecondWidth => &f.second_width,
            FieldId::Steps => &f.steps,
            FieldId::NearAlpha => &f.near_alpha,
            FieldId::FarAlpha => &f.far_alpha,
            FieldId::DefaultBlur => &f.default_blur,
        })
    }

    fn field_mut(&mut self, field: FieldId) -> Option<&mut String> {
        let f = &mut self.form;
        Some(match field {
            FieldId::GlowBlur(i) => &mut f.glows.get_mut(i)?.blur,
            FieldId::GlowBorder(i) => &mut f.glows.get_mut(i)?.border,
            FieldId::GlowAlpha(i) => &mut f.glows.get_mut(i)?.alpha,
            FieldId::BorderBlur => &mut f.border_blur,
            FieldId::FadeMs => &mut f.fade_ms,
            FieldId::SecondWidth => &mut f.second_width,
            FieldId::Steps => &mut f.steps,
            FieldId::NearAlpha => &mut f.near_alpha,
            FieldId::FarAlpha => &mut f.far_alpha,
            FieldId::DefaultBlur => &mut f.default_blur,
        })
    }

    fn colour_text(&self, target: ColourTarget) -> String {
        match target {
            ColourTarget::Glow(i) => self
                .form
                .glows
                .get(i)
                .map(|g| g.colour.clone())
                .unwrap_or_default(),
            ColourTarget::Second => self.form.second_colour.clone(),
            ColourTarget::Near => self.form.near_colour.clone(),
            ColourTarget::Far => self.form.far_colour.clone(),
        }
    }

    fn set_colour(&mut self, target: ColourTarget, value: String, cx: &mut Context<Self>) {
        match target {
            ColourTarget::Glow(i) => {
                if let Some(g) = self.form.glows.get_mut(i) {
                    g.colour = value;
                }
            }
            ColourTarget::Second => self.form.second_colour = value,
            ColourTarget::Near => self.form.near_colour = value,
            ColourTarget::Far => self.form.far_colour = value,
        }
        self.changed(cx);
    }

    fn colour_title(target: ColourTarget, cx: &App) -> SharedString {
        match target {
            ColourTarget::Glow(row) => format(
                cx,
                "layers-glow-colour",
                None,
                &[("arg1", (row + 1).to_string())],
            )
            .into(),
            ColourTarget::Second => translate(cx, "layers-second-border-colour"),
            ColourTarget::Near => translate(cx, "layers-nearest-copy-colour"),
            ColourTarget::Far => translate(cx, "layers-farthest-copy-colour"),
        }
    }

    fn picker(&mut self, cx: &mut Context<Self>) -> Option<Entity<ColourPopover>> {
        if self.picker.is_none() {
            let i18n = cx.try_global::<I18nHandle>()?.0.clone();
            let settings = cx.try_global::<SettingsHandle>()?.0.clone();
            let picker = cx.new(|cx| ColourPopover::installed(i18n, settings, WindowId(0), cx));
            self._subscriptions
                .push(cx.subscribe(&picker, |this, _, event, cx| this.picked(event, cx)));
            self.picker = Some(picker);
        }
        self.picker.clone()
    }

    fn open_colour(
        &mut self,
        target: ColourTarget,
        anchor: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.picker(cx) else {
            return;
        };
        self.keep_open_colour(&picker, cx);
        let before = self.colour_text(target);
        let (r, g, b) = rgb_of(&before).unwrap_or((255, 255, 255));
        self.colour = Some(ColourEdit {
            target,
            before,
            ended: false,
        });
        let options = ColourPickerOptions {
            title: Self::colour_title(target, cx),
            has_alpha: false,
            can_clear: true,
            anchor: Some(anchor),
            ..Default::default()
        };
        picker.update(cx, |picker, cx| {
            picker.open_with(TagColour::rgb(r, g, b), options, cx);
        });
        cx.notify();
    }

    fn keep_open_colour(&mut self, picker: &Entity<ColourPopover>, cx: &mut Context<Self>) {
        let unreported = picker.update(cx, |picker, cx| picker.accept_for_reopen(cx));
        if let Some((edit, c)) = self.colour.take().zip(unreported) {
            self.set_colour(edit.target, ass_text((c.r, c.g, c.b)), cx);
        }
    }

    fn picked(&mut self, event: &ColourPopoverEvent, cx: &mut Context<Self>) {
        let Some(edit) = self.colour.as_mut() else {
            return;
        };
        let target = edit.target;
        match event {
            ColourPopoverEvent::Preview(c) => {
                self.set_colour(target, ass_text((c.r, c.g, c.b)), cx);
            }
            ColourPopoverEvent::Accept(_) => {
                edit.ended = true;
                cx.notify();
            }
            ColourPopoverEvent::Clear => {
                self.colour = None;
                self.set_colour(target, String::new(), cx);
            }
            ColourPopoverEvent::Cancel => {
                let before = std::mem::take(&mut edit.before);
                self.colour = None;
                self.set_colour(target, before, cx);
            }
            ColourPopoverEvent::StartScreenSample => {}
        }
    }

    fn colouring(&self, target: ColourTarget) -> bool {
        self.colour
            .as_ref()
            .is_some_and(|c| c.target == target && !c.ended)
    }

    fn drop_colour_edit(&mut self, cx: &mut Context<Self>) {
        self.colour = None;
        if let Some(picker) = &self.picker {
            picker.update(cx, |picker, cx| picker.accept(cx));
        }
    }

    fn field(
        &mut self,
        field: FieldId,
        id: impl Into<gpui::ElementId>,
        spec: Spec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let text = self.field_text(field).cloned().unwrap_or_default();
        let shown = self.fields.show(
            field,
            id,
            &text,
            spec.placeholder.unwrap_or_default(),
            window,
            cx,
        );
        div().w(px(spec.width)).flex_none().child(
            shown
                .align(FieldAlign::Right)
                .aria_label(spec.name)
                .disabled(!spec.enabled),
        )
    }

    fn swatch(
        &self,
        target: ColourTarget,
        id: impl Into<gpui::ElementId>,
        enabled: bool,
        tip: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let p = Palette::of(cx);
        let colour = self.colour_text(target);
        let inner = match (colour.is_empty(), rgb_of(&colour)) {
            (false, Some(rgb)) => div().size_full().rounded(px(3.0)).bg(rgba_of(rgb)),
            _ => div()
                .size_full()
                .rounded(px(3.0))
                .bg(p.field)
                .flex()
                .items_center()
                .justify_center()
                .text_size(dialog_text_size(10.0, cx))
                .text_color(p.muted)
                .child(translate(cx, "layers-line")),
        };
        let open = self.colouring(target);
        let bounds = BoundsCell::default();
        let press = {
            let bounds = bounds.clone();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if !this.colouring(target) {
                    let anchor = bounds.get();
                    // MUST KILL: opening at once would hand the last swatch's queued Preview to this one
                    cx.defer_in(window, move |this, _, cx| {
                        this.open_colour(target, anchor, cx);
                    });
                }
            }
        };
        let (face, focused) = if enabled {
            let press = press.clone();
            let by_key = cx.listener(move |this, event: &ClickEvent, window, cx| {
                if matches!(event, ClickEvent::Keyboard(_)) {
                    press(this, window, cx);
                }
            });
            drawn_button(id, tip.clone(), by_key, window, cx)
        } else {
            (div().id(id).a11y_button(tip.clone()), false)
        };
        let inner_edge = if focused {
            rgba(ControlColours::active(cx).focus)
        } else {
            p.line
        };
        let mut el = face
            .flex_none()
            .w(px(34.0))
            .h(px(24.0))
            .p(px(3.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if open {
                p.accent
            } else if enabled {
                p.control
            } else {
                p.line
            })
            .bg(p.raised)
            .relative()
            .tooltip(tip_builder(tip))
            .child(inner.border_1().border_color(inner_edge))
            .child(bounds_probe(bounds.clone(), None));
        if !enabled {
            el = el.opacity(0.5);
        } else {
            el = el.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    press(this, window, cx);
                    cx.stop_propagation();
                }),
            );
        }
        el
    }

    fn section_head(
        id: &'static str,
        title: SharedString,
        summary: SharedString,
        on: bool,
        p: &Palette,
        cx: &Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> gpui::Div {
        row(8.0, p.dir)
            .w_full()
            .mt(px(4.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(dialog_text_size(13.0, cx))
                    .child(title.clone()),
            )
            .child(if on {
                div().flex_1()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(dialog_text_size(12.0, cx))
                    .text_color(p.muted)
                    .child(summary)
            })
            .child(
                CheckBox::switch(id, "")
                    .aria_label(title)
                    .checked(on)
                    .on_toggle(flipping(cx, move |this: &mut Self, cx| {
                        toggle(this);
                        this.edited(cx);
                    })),
            )
    }
}

impl Render for BlurGlowWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let status = self.status(cx);
        let t = |cx: &App, id: &'static str| translate(cx, id);
        let label = |text: SharedString| {
            div()
                .text_size(dialog_text_size(12.0, cx))
                .text_color(p.muted)
                .child(text)
        };
        let hint = |text: SharedString| {
            div()
                .text_size(dialog_text_size(12.0, cx))
                .text_color(p.muted)
                .child(text)
        };
        let rule = || div().h(px(1.0)).w_full().bg(p.line);
        let chevron = |window: &mut Window, cx: &App| {
            icon("chevron-right", 12.0, p.roles.muted(), window, cx)
        };

        let dir = p.dir;
        let mut body = column(8.0, dir);

        body = body.child(Self::section_head(
            "layers-glow-on",
            t(cx, "layers-glow"),
            t(cx, "layers-blurred-copies-under-each-line"),
            self.form.glow,
            &p,
            cx,
            |this| this.form.glow = !this.form.glow,
        ));
        if self.form.glow {
            let count = self.form.glows.len();
            let head = |id: &'static str, cx: &App| {
                column(6.0, dir).child(label(t(cx, id)).h(px(17.0)).whitespace_nowrap())
            };
            let mut blurs = head("layers-blur", cx);
            let mut borders = head("layers-border", cx);
            let mut colours = head("layers-colour", cx);
            let mut alphas = head("layers-alpha", cx);
            let mut removes = column(6.0, dir).child(div().h(px(17.0)));
            for row in 0..count {
                let numbered = |id: &'static str, cx: &App| -> SharedString {
                    format(cx, id, None, &[("arg1", (row + 1).to_string())]).into()
                };
                let field = |id: &'static str, cx: &App| Spec {
                    width: FIELD_WIDTH,
                    placeholder: None,
                    enabled: true,
                    name: numbered(id, cx),
                };
                blurs = blurs.child(self.field(
                    FieldId::GlowBlur(row),
                    ("layers-glow-blur", row),
                    field("layers-glow-blur", cx),
                    window,
                    cx,
                ));
                borders = borders.child(self.field(
                    FieldId::GlowBorder(row),
                    ("layers-glow-border", row),
                    field("layers-glow-border-added-to-the", cx),
                    window,
                    cx,
                ));
                let tip = if self.form.glows[row].colour.is_empty() {
                    "layers-glow-colour-the-line-s"
                } else {
                    "layers-glow-colour"
                };
                colours = colours.child(self.swatch(
                    ColourTarget::Glow(row),
                    ("layers-glow-colour", row),
                    true,
                    numbered(tip, cx),
                    window,
                    cx,
                ));
                alphas = alphas.child(self.field(
                    FieldId::GlowAlpha(row),
                    ("layers-glow-alpha", row),
                    field("layers-glow-alpha-hex", cx),
                    window,
                    cx,
                ));
                removes = removes.child(
                    div().h(px(24.0)).flex().items_center().child(
                        icon_push_button(
                            ("layers-glow-remove", row),
                            "remove",
                            numbered("layers-remove-glow", cx),
                        )
                        .disabled(count < 2)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.form.glows.len() > 1 && row < this.form.glows.len() {
                                this.form.glows.remove(row);
                                this.drop_colour_edit(cx);
                                this.edited(cx);
                            }
                        })),
                    ),
                );
            }
            body = body.child(
                row(10.0, dir)
                    .items_start()
                    .ms_for(dir, px(2.0))
                    .child(blurs)
                    .child(borders)
                    .child(colours)
                    .child(alphas)
                    .child(removes),
            );
            let can_add = count < MAX_GLOWS;
            let add = icon_push_button("layers-add-glow", "add", t(cx, "layers-add-a-glow-layer"))
                .disabled(!can_add)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.form.glows.len() < MAX_GLOWS {
                        this.form.glows.push(GlowRow::default());
                        this.edited(cx);
                    }
                }));
            body = body.child(div().ms_for(dir, px(-4.0)).child(add));
        }

        body = body.child(rule());
        body = body.child(Self::section_head(
            "layers-border-on",
            t(cx, "layers-border"),
            t(cx, "layers-the-border-on-its-own"),
            self.form.border,
            &p,
            cx,
            |this| this.form.border = !this.form.border,
        ));
        if self.form.border {
            let view = cx.weak_entity();
            let under = SegmentedButtons::new(
                "layers-under",
                vec![
                    Segment::new(t(cx, "layers-border-colour")),
                    Segment::new(t(cx, "layers-transparent"))
                        .tip(t(cx, "layers-a-thin-fill-coloured-border")),
                ],
                usize::from(self.form.under_transparent),
            )
            .aria_label(t(cx, "layers-under-the-border"))
            .on_activate(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.form.under_transparent = index == 1;
                    this.edited(cx);
                });
            });
            let under = div()
                .h(px(24.0))
                .w(px(under.least_width(window)))
                .child(under);
            let blur_field = self.field(
                FieldId::BorderBlur,
                "layers-border-blur",
                Spec {
                    width: FIELD_WIDTH,
                    placeholder: Some(t(cx, "layers-line-s")),
                    enabled: true,
                    name: t(cx, "layers-border-blur"),
                },
                window,
                cx,
            );
            body = body.child(
                row(10.0, dir)
                    .items_start()
                    .child(
                        column(8.0, dir)
                            .child(
                                div()
                                    .h(px(24.0))
                                    .flex()
                                    .items_center()
                                    .child(t(cx, "layers-under-the-border")),
                            )
                            .child(
                                div()
                                    .h(px(24.0))
                                    .flex()
                                    .items_center()
                                    .child(t(cx, "layers-border-blur")),
                            ),
                    )
                    .child(
                        column(8.0, dir).child(under).child(
                            row(6.0, dir)
                                .h(px(24.0))
                                .child(blur_field)
                                .child(hint(t(cx, "layers-the-fill-keeps-the-line"))),
                        ),
                    ),
            );
            let fade_on = self.form.fade_fix;
            body = body.child(
                row(6.0, dir)
                    .child(check_box(
                        "layers-fade-fix",
                        t(cx, "layers-hide-the-fill-under-the"),
                        fade_on,
                        cx,
                        |this: &mut Self, cx| {
                            this.form.fade_fix = !this.form.fade_fix;
                            this.edited(cx);
                        },
                    ))
                    .child(self.field(
                        FieldId::FadeMs,
                        "layers-fade-ms",
                        Spec {
                            width: SHORT_FIELD_WIDTH,
                            placeholder: None,
                            enabled: fade_on,
                            name: t(cx, "layers-fade-transition-ms"),
                        },
                        window,
                        cx,
                    ))
                    .child(t(cx, "layers-ms")),
            );
            let second_on = self.form.second;
            let second_tip = if self.form.second_colour.is_empty() {
                t(cx, "layers-second-border-colour-the-line")
            } else {
                t(cx, "layers-second-border-colour")
            };
            body = body.child(
                row(6.0, dir)
                    .child(check_box(
                        "layers-second-border",
                        t(cx, "layers-second-border"),
                        second_on,
                        cx,
                        |this: &mut Self, cx| {
                            this.form.second = !this.form.second;
                            this.edited(cx);
                        },
                    ))
                    .child(self.field(
                        FieldId::SecondWidth,
                        "layers-second-width",
                        Spec {
                            width: SHORT_FIELD_WIDTH,
                            placeholder: None,
                            enabled: second_on,
                            name: t(cx, "layers-second-border-width"),
                        },
                        window,
                        cx,
                    ))
                    .child(self.swatch(
                        ColourTarget::Second,
                        "layers-second-colour",
                        second_on,
                        second_tip,
                        window,
                        cx,
                    )),
            );
        }

        body = body.child(rule());
        body = body.child(Self::section_head(
            "layers-shadow-on",
            t(cx, "layers-shadow"),
            t(cx, "layers-a-3d-shadow-of-stacked"),
            self.form.shadow,
            &p,
            cx,
            |this| this.form.shadow = !this.form.shadow,
        ));
        if self.form.shadow {
            let near_tip = if self.form.near_colour.is_empty() {
                t(cx, "layers-nearest-copy-the-line-s")
            } else {
                t(cx, "layers-nearest-copy-colour")
            };
            let far_tip = if self.form.far_colour.is_empty() {
                t(cx, "layers-farthest-copy-the-line-s")
            } else {
                t(cx, "layers-farthest-copy-colour")
            };
            let steps = self.field(
                FieldId::Steps,
                "layers-steps",
                Spec {
                    width: FIELD_WIDTH,
                    placeholder: Some(t(cx, "layers-auto")),
                    enabled: true,
                    name: t(cx, "layers-steps"),
                },
                window,
                cx,
            );
            let near = self.swatch(
                ColourTarget::Near,
                "layers-near-colour",
                true,
                near_tip,
                window,
                cx,
            );
            let far = self.swatch(
                ColourTarget::Far,
                "layers-far-colour",
                true,
                far_tip,
                window,
                cx,
            );
            let near_alpha = self.field(
                FieldId::NearAlpha,
                "layers-near-alpha",
                Spec {
                    width: FIELD_WIDTH,
                    placeholder: None,
                    enabled: true,
                    name: t(cx, "layers-nearest-copy-alpha-hex"),
                },
                window,
                cx,
            );
            let far_alpha = self.field(
                FieldId::FarAlpha,
                "layers-far-alpha",
                Spec {
                    width: FIELD_WIDTH,
                    placeholder: None,
                    enabled: true,
                    name: t(cx, "layers-farthest-copy-alpha-hex"),
                },
                window,
                cx,
            );
            let line = || row(6.0, dir).h(px(24.0));
            body = body.child(
                row(10.0, dir)
                    .items_start()
                    .child(
                        column(8.0, dir)
                            .child(line().child(t(cx, "layers-steps")))
                            .child(line().child(t(cx, "layers-colour")))
                            .child(line().child(t(cx, "layers-alpha"))),
                    )
                    .child(
                        column(8.0, dir)
                            .child(
                                line()
                                    .child(steps)
                                    .child(hint(t(cx, "layers-auto-one-a-pixel-of"))),
                            )
                            .child(line().child(near).children(chevron(window, cx)).child(far))
                            .child(
                                line()
                                    .child(near_alpha)
                                    .children(chevron(window, cx))
                                    .child(far_alpha),
                            ),
                    ),
            );
        }

        body = body.child(rule());
        body = body.child(
            row(6.0, dir)
                .child(t(cx, "layers-blur-where-a-line-has"))
                .child(self.field(
                    FieldId::DefaultBlur,
                    "layers-default-blur",
                    Spec {
                        width: FIELD_WIDTH,
                        placeholder: None,
                        enabled: true,
                        name: t(cx, "layers-blur-where-a-line-has"),
                    },
                    window,
                    cx,
                )),
        );

        let (kind, text) = if self.failure.is_empty() {
            (status.kind, status.text.clone())
        } else {
            (StatusKind::Error, self.failure.clone())
        };
        let tint = match kind {
            StatusKind::Error => p.roles.danger(),
            StatusKind::Warning => p.roles.warning(),
            StatusKind::Idle | StatusKind::Ok => p.roles.text(),
        };
        let role = match kind {
            StatusKind::Error => "notice-error",
            StatusKind::Warning => "notice-warning",
            StatusKind::Idle | StatusKind::Ok => "notice-info",
        };
        body = body.child(
            row(6.0, dir)
                .items_start()
                .w_full()
                .mt(px(4.0))
                .min_h(px(34.0))
                .child(
                    div()
                        .mt(px(1.0))
                        .children(icon(role, 14.0, tint, window, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(dialog_text_size(12.0, cx))
                        .text_color(colour_to_rgba(tint))
                        .child(SharedString::from(text)),
                ),
        );

        let root = div()
            .id("blur-and-glow-layers")
            .track_focus(&self.focus)
            .child(dialog_body(470.0, body));
        root.children(self.picker.clone())
    }
}

impl DialogContent for BlurGlowWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let preview = check_box(
            "layers-preview",
            translate(cx, "layers-preview-on-video"),
            self.preview,
            cx,
            |this: &mut Self, cx| {
                this.preview = !this.preview;
                this.changed(cx);
            },
        );
        vec![preview.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_apply = self.status(cx).can_apply;
        let build = push_button(
            "layers-build",
            translate(cx, "layers-build-layers"),
            true,
            can_apply,
        )
        .track_focus(&self.build_focus);
        let build = if can_apply {
            build.on_click(cx.listener(|this, _, _, cx| this.build(cx)))
        } else {
            build
        };
        let cancel = push_button("layers-cancel", translate(cx, "layers-cancel"), false, true)
            .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![build.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens the "Blur and glow layers" dialog, or raises it when it is already open.
pub(crate) fn open_blur_and_glow(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if let Some(open) = open_dialog(shell, ToolDialog::BlurAndGlow, cx) {
        if let Some(view) = view_in::<BlurGlowWindow>(shell, cx) {
            view.update(cx, |this, cx| this.show_selected_block(cx));
        }
        open.raise(cx);
        return true;
    }
    let handle: DialogHandle = Rc::default();
    commit_typed_text(shell, cx);
    let view = cx.new(|cx| BlurGlowWindow::new(shell, handle.clone(), cx));
    set_view_in(shell, view.downgrade(), cx);
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::titled("blurAndGlowLayers", "layers-blur-and-glow-layers");
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.default_button = Some(view.read(cx).build_focus.clone());
    if !view.update(cx, |this, cx| this.status(cx).can_apply) {
        spec.initial_focus = Some(view.read(cx).focus.clone());
    }
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.build(cx));
        }
    }));
    spec.on_reject = Some(Rc::new(move |_, cx| {
        hide_from_video(PreviewSource::Layers(shell), cx);
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::BlurAndGlow, opened, cx);
    true
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler("GLOBAL_BLUR_AND_GLOW_LAYERS", |_args, window, cx| {
        let opened = window.is_some_and(|w| open_blur_and_glow(w, cx));
        Ok(json!({ "opened": opened }))
    });
    reg.register_handler("GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT", |_args, window, cx| {
        let shell = shell_for("GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT", window.as_deref(), cx)?;
        let (ok, text) = repeat_blur_and_glow(shell, cx);
        toast(ok, text.clone(), cx);
        Ok(json!({ "ok": ok, "text": text }))
    });
    for id in [
        "GLOBAL_BLUR_AND_GLOW_LAYERS",
        "GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT",
    ] {
        reg.set_availability(id, when_editing);
    }
}
