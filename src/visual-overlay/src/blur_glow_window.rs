use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, EntityId, FocusHandle, Focusable, Global,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Rgba,
    SharedString, Stateful, Subscription, Task, Window, anchored, deferred, div, point, prelude::*,
    px, rgb,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_i18n::FluentArgs;
use hikari_seams::VideoPreviewOverride;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle,
    MediaSessionHandle, Modality, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle,
    colour_to_rgba, open_dialog_window,
};
use hikari_subtitle::LineId;
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    GlowLayer, LayerOptions, LayerPlan, LayerProblem, MAX_BUILT_LINES, MAX_GLOWS, MAX_SHADOW_STEPS,
    UnderBorder, apply_layer_plan, build_layer_stacks, decode_colour, plan_layers,
};
use serde_json::{Map, Value, json};

use crate::controller::VisualToolsHandle;
use crate::dialog_kit::{DialogHandle, check_box, push_button};
use crate::host::editable_session_entity;
use crate::views::translate;
use crate::widgets::{Palette, icon, tip_builder, tool_button};

const FIELD_WIDTH: f32 = 56.0;
const SHORT_FIELD_WIDTH: f32 = 48.0;

static PREVIEW_REVISION: AtomicU64 = AtomicU64::new(1 << 48);

const PALETTE: [((u8, u8, u8), &str); 16] = [
    ((255, 255, 255), "colours-white"),
    ((192, 192, 192), "colours-light-grey"),
    ((128, 128, 128), "colours-grey"),
    ((64, 64, 64), "colours-dark-grey"),
    ((0, 0, 0), "colours-black"),
    ((255, 0, 0), "colours-red"),
    ((0, 255, 0), "colours-green"),
    ((0, 0, 255), "colours-blue"),
    ((255, 255, 0), "colours-yellow"),
    ((0, 255, 255), "colours-cyan"),
    ((255, 0, 255), "colours-magenta"),
    ((255, 128, 0), "colours-orange"),
    ((128, 255, 0), "colours-lime"),
    ((0, 255, 128), "colours-spring-green"),
    ((0, 128, 255), "colours-azure"),
    ((128, 0, 255), "colours-violet"),
];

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

fn html_text((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_html(text: &str) -> Option<(u8, u8, u8)> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(t, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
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

fn hidden_lines(cx: &App) -> Option<BTreeSet<LineId>> {
    cx.try_global::<VisualToolsHandle>()
        .and_then(|h| h.0.read(cx).hidden_lines().cloned())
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

fn check_layers(o: &LayerOptions, cx: &App) -> Status {
    let Some(entity) = editable_session_entity(cx) else {
        return Status::new(StatusKind::Idle, String::new(), false);
    };
    let hidden = hidden_lines(cx);
    let shown = |id: LineId| hidden.as_ref().is_none_or(|h| !h.contains(&id));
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

fn preview_bytes(o: &LayerOptions, cx: &App) -> Option<Vec<u8>> {
    let entity = editable_session_entity(cx)?;
    let hidden = hidden_lines(cx);
    let shown = |id: LineId| hidden.as_ref().is_none_or(|h| !h.contains(&id));
    let session = entity.read(cx).session();
    let plan = plan_layers(
        session.document(),
        &session.selection().selected,
        o,
        Some(&shown),
    )
    .ok()
    .filter(|p| !p.sources.is_empty())?;
    let mut doc = session.document().clone();
    if !apply_layer_plan(&mut doc, &plan) {
        return None;
    }
    let hide_original = cx.try_global::<SettingsHandle>().is_some_and(|h| {
        h.0.read(cx)
            .boolean(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, WindowId(0))
    });
    Some(encode_ass(
        doc.parts(),
        SaveOptions {
            renderer: true,
            hide_original_on_video: hide_original,
        },
    ))
}

fn set_preview(bytes: Vec<u8>, cx: &mut App) {
    let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let revision = PREVIEW_REVISION.fetch_add(1, Ordering::Relaxed);
    media.update(cx, |m, mcx| {
        m.set_preview_override(
            VideoPreviewOverride::active(Arc::from(bytes), revision),
            mcx,
        );
    });
}

fn clear_preview(cx: &mut App) {
    let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
        return;
    };
    media.update(cx, |m, mcx| {
        m.set_preview_override(VideoPreviewOverride::inactive(), mcx);
    });
}

enum BuildFailure {
    Problem(LayerProblem),
    Empty(LayerPlan),
    Refused,
}

fn build_layers_now(o: &LayerOptions, cx: &mut App) -> Result<usize, String> {
    let Some(entity) = editable_session_entity(cx) else {
        return Err(translate(cx, "layers-the-layers-can-t-be").to_string());
    };
    let hidden = hidden_lines(cx);
    let result = entity.update(cx, |doc, dcx| {
        doc.update_session(dcx, |session| -> Result<usize, BuildFailure> {
            let shown = |id: LineId| hidden.as_ref().is_none_or(|h| !h.contains(&id));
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
            let before = session.document().lines().count();
            build_layer_stacks(session, o, Some(&shown)).map_err(|_| BuildFailure::Refused)?;
            Ok(session.document().lines().count().saturating_sub(before))
        })
    });
    result.map_err(|failure| match failure {
        BuildFailure::Problem(p) => problem_text(p, cx),
        BuildFailure::Empty(plan) => plan_text(&plan, cx),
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

fn repeat_blur_and_glow(cx: &mut App) -> (bool, String) {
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
    match build_layers_now(&Form::from_json(&saved).options(), cx) {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    Hex,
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
    hex: String,
    at: Point<Pixels>,
}

type StatusKey = (String, u64, BTreeSet<LineId>);

/// qt-final `BlurAndGlowLayersDialog`: builds glow, border and shadow layer stacks under the selected lines.
pub struct BlurGlowWindow {
    focus: FocusHandle,
    build_focus: FocusHandle,
    handle: DialogHandle,
    form: Form,
    document: Option<EntityId>,
    failure: String,
    preview: bool,
    preview_shown: bool,
    closing: bool,
    editing: Option<(FieldId, usize)>,
    colour: Option<ColourEdit>,
    status: Option<(StatusKey, Status)>,
    preview_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for BlurGlowWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

struct OpenBlurGlow(DialogWindowHandle);

impl Global for OpenBlurGlow {}

fn active_document(cx: &App) -> Option<EntityId> {
    editable_session_entity(cx).map(|e| e.entity_id())
}

impl BlurGlowWindow {
    fn new(handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, |this, _, cx| {
                if this.document != active_document(cx) {
                    this.reject(cx);
                    return;
                }
                this.changed(cx);
            }));
        }
        if let Some(session) = editable_session_entity(cx) {
            subscriptions.push(cx.observe(&session, |this, _, cx| this.changed(cx)));
        }
        subscriptions.push(cx.on_release(|this, cx| {
            if this.preview_shown {
                clear_preview(cx);
            }
        }));
        let mut this = Self {
            focus: cx.focus_handle(),
            build_focus: cx.focus_handle().tab_stop(true),
            handle,
            form: Form::remembered(cx),
            document: active_document(cx),
            failure: String::new(),
            preview: true,
            preview_shown: false,
            closing: false,
            editing: None,
            colour: None,
            status: None,
            preview_task: None,
            _subscriptions: subscriptions,
        };
        this.schedule_preview(cx);
        this
    }

    fn status(&mut self, cx: &App) -> Status {
        let session = editable_session_entity(cx);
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
        let status = check_layers(&self.form.options(), cx);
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
            && let Some(bytes) = preview_bytes(&self.form.options(), cx)
        {
            set_preview(bytes, cx);
            self.preview_shown = true;
            return;
        }
        if self.preview_shown {
            self.preview_shown = false;
            clear_preview(cx);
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
            clear_preview(cx);
        }
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn build(&mut self, cx: &mut Context<Self>) {
        if !self.status(cx).can_apply || self.document != active_document(cx) {
            return;
        }
        self.preview_task = None;
        let held = self.preview_shown;
        if held {
            self.preview_shown = false;
            clear_preview(cx);
        }
        match build_layers_now(&self.form.options(), cx) {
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
            FieldId::Hex => &self.colour.as_ref()?.hex,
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
            FieldId::Hex => &mut self.colour.as_mut()?.hex,
        })
    }

    fn begin_edit(&mut self, field: FieldId, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.field_text(field).map_or(0, |t| t.chars().count());
        self.editing = Some((field, caret));
        window.focus(&self.focus, cx);
        cx.notify();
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

    fn open_colour(&mut self, target: ColourTarget, at: Point<Pixels>, cx: &mut Context<Self>) {
        let before = self.colour_text(target);
        let hex = html_text(rgb_of(&before).unwrap_or((255, 255, 255)));
        self.editing = None;
        self.colour = Some(ColourEdit {
            target,
            before,
            hex,
            at: point(at.x - px(12.0), at.y + px(16.0)),
        });
        cx.notify();
    }

    fn pick_colour(&mut self, rgb: (u8, u8, u8), cx: &mut Context<Self>) {
        let Some(edit) = self.colour.as_mut() else {
            return;
        };
        edit.hex = html_text(rgb);
        let target = edit.target;
        self.set_colour(target, ass_text(rgb), cx);
    }

    fn end_colour(&mut self, accepted: bool, cx: &mut Context<Self>) {
        let Some(edit) = self.colour.take() else {
            return;
        };
        if matches!(self.editing, Some((FieldId::Hex, _))) {
            self.editing = None;
        }
        if !accepted {
            self.set_colour(edit.target, edit.before, cx);
        }
        cx.notify();
    }

    fn commit_hex(&mut self, cx: &mut Context<Self>) {
        let parsed = self.colour.as_ref().and_then(|e| parse_html(&e.hex));
        if let Some(rgb) = parsed {
            self.pick_colour(rgb, cx);
            self.end_colour(true, cx);
        } else if let Some(edit) = self.colour.as_mut() {
            let current = rgb_of(&edit.before).unwrap_or((255, 255, 255));
            edit.hex = html_text(current);
            cx.notify();
        }
    }

    fn edit_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some((field, caret)) = self.editing else {
            return false;
        };
        let ks = &ev.keystroke;
        let Some(text) = self.field_text(field).cloned() else {
            self.editing = None;
            return false;
        };
        let chars: Vec<char> = text.chars().collect();
        let caret = caret.min(chars.len());
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let mut next = chars.clone();
        let mut at = caret;
        match ks.key.as_str() {
            "backspace" if caret > 0 => {
                next.remove(caret - 1);
                at -= 1;
            }
            "delete" if caret < chars.len() => {
                next.remove(caret);
            }
            "left" => at = caret.saturating_sub(1),
            "right" => at = (caret + 1).min(chars.len()),
            "home" => at = 0,
            "end" => at = chars.len(),
            "enter" => {
                if field == FieldId::Hex {
                    self.commit_hex(cx);
                } else {
                    self.build(cx);
                }
                return true;
            }
            "escape" | "tab" => return false,
            _ => {
                let typed = ks
                    .key_char
                    .as_deref()
                    .filter(|s| !ctrl && !s.chars().any(char::is_control));
                let Some(typed) = typed else {
                    return ks.key == "backspace" || ks.key == "delete";
                };
                for ch in typed.chars() {
                    next.insert(at, ch);
                    at += 1;
                }
            }
        }
        self.editing = Some((field, at));
        if next != chars {
            if let Some(slot) = self.field_mut(field) {
                *slot = next.into_iter().collect();
            }
            if field == FieldId::Hex {
                cx.notify();
            } else {
                self.edited(cx);
            }
        } else {
            cx.notify();
        }
        true
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_key(ev, cx) {
            cx.stop_propagation();
            return;
        }
        if ev.keystroke.key.as_str() == "escape" && self.colour.is_some() {
            self.end_colour(false, cx);
            cx.stop_propagation();
        }
    }

    fn field(
        &self,
        field: FieldId,
        id: impl Into<gpui::ElementId>,
        spec: Spec,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let Spec {
            width,
            placeholder,
            enabled,
            name: accessible,
        } = spec;
        let text = self.field_text(field).cloned().unwrap_or_default();
        let caret = self
            .editing
            .filter(|(f, _)| *f == field && enabled)
            .map(|(_, c)| c);
        let chars: Vec<char> = text.chars().collect();
        let mut content = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .overflow_hidden()
            .whitespace_nowrap()
            .flex_1();
        let colour = if enabled { p.text } else { p.disabled };
        match caret {
            Some(c) => {
                let c = c.min(chars.len());
                let before: String = chars[..c].iter().collect();
                let after: String = chars[c..].iter().collect();
                content = content
                    .child(div().text_color(colour).child(SharedString::from(before)))
                    .child(div().w(px(1.0)).h(px(14.0)).bg(p.text))
                    .child(div().text_color(colour).child(SharedString::from(after)));
            }
            None if text.is_empty() => {
                if let Some(ph) = placeholder {
                    content = content.child(div().text_color(p.muted).child(ph));
                }
            }
            None => {
                content = content.child(div().text_color(colour).child(SharedString::from(text)));
            }
        }
        let mut el = div()
            .id(id)
            .h(px(24.0))
            .w(px(width))
            .px(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if caret.is_some() {
                p.accent
            } else if enabled {
                p.control
            } else {
                p.line
            })
            .bg(p.field)
            .tooltip(tip_builder(accessible))
            .child(content);
        if enabled {
            el = el
                .cursor_text()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_edit(field, window, cx);
                }));
        }
        el
    }

    fn swatch(
        &self,
        target: ColourTarget,
        id: impl Into<gpui::ElementId>,
        enabled: bool,
        tip: SharedString,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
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
                .text_size(px(10.0))
                .text_color(p.muted)
                .child(translate(cx, "layers-line")),
        };
        let open = self.colour.as_ref().is_some_and(|c| c.target == target);
        let mut el = div()
            .id(id)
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
            .tooltip(tip_builder(tip))
            .child(inner.border_1().border_color(p.line));
        if !enabled {
            el = el.opacity(0.5);
        } else {
            el = el.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if this.colour.as_ref().is_some_and(|c| c.target == target) {
                        this.end_colour(true, cx);
                    } else {
                        this.end_colour(true, cx);
                        this.open_colour(target, ev.position, cx);
                    }
                    cx.stop_propagation();
                }),
            );
        }
        el
    }

    fn switch(
        id: &'static str,
        on: bool,
        p: &Palette,
        cx: &mut Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> Stateful<gpui::Div> {
        let knob = div()
            .w(px(16.0))
            .h_full()
            .rounded(px(2.0))
            .border_1()
            .border_color(p.control)
            .bg(p.raised);
        div()
            .id(id)
            .w(px(36.0))
            .h(px(16.0))
            .flex()
            .flex_row()
            .when(on, |d| d.justify_end())
            .rounded(px(2.0))
            .border_1()
            .border_color(p.control)
            .bg(if on { p.accent } else { p.field })
            .cursor_pointer()
            .child(knob)
            .on_click(cx.listener(move |this, _, _, cx| {
                toggle(this);
                this.edited(cx);
            }))
    }

    fn section_head(
        id: &'static str,
        title: SharedString,
        summary: SharedString,
        on: bool,
        p: &Palette,
        cx: &mut Context<Self>,
        toggle: impl Fn(&mut Self) + 'static,
    ) -> gpui::Div {
        div()
            .mt(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(13.0))
                    .child(title),
            )
            .child(if on {
                div().flex_1()
            } else {
                div()
                    .flex_1()
                    .overflow_hidden()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(summary)
            })
            .child(Self::switch(id, on, p, cx, toggle))
    }

    fn colour_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.colour.as_ref()?;
        let p = Palette::of(cx);
        let mut grid = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .w(px(8.0 * 26.0))
            .gap(px(4.0));
        for (ix, (rgb, name)) in PALETTE.iter().enumerate() {
            let rgb = *rgb;
            grid = grid.child(
                div()
                    .id(("layers-palette", ix))
                    .w(px(22.0))
                    .h(px(22.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(p.line)
                    .bg(rgba_of(rgb))
                    .cursor_pointer()
                    .tooltip(tip_builder(translate(cx, name)))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_colour(rgb, cx))),
            );
        }
        let hex = self.field(
            FieldId::Hex,
            "layers-colour-hex",
            Spec {
                width: 96.0,
                placeholder: None,
                enabled: true,
                name: translate(cx, "colours-hex"),
            },
            &p,
            cx,
        );
        let none = push_button(
            "layers-colour-none",
            translate(cx, "colours-no-colour"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(target) = this.colour.as_ref().map(|c| c.target) {
                this.set_colour(target, String::new(), cx);
                this.end_colour(true, cx);
            }
        }));
        let card = div()
            .id("layers-colour-popover")
            .occlude()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(6.0))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .text_color(p.text)
            .text_size(px(13.0))
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.end_colour(true, cx)))
            .child(grid)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .child(translate(cx, "colours-hex")),
                            )
                            .child(hex),
                    )
                    .child(none),
            );
        Some(
            deferred(
                anchored()
                    .position(edit.at)
                    .snap_to_window_with_margin(px(8.0))
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl Render for BlurGlowWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let status = self.status(cx);
        let t = |cx: &App, id: &'static str| translate(cx, id);
        let label = |text: SharedString| div().text_size(px(12.0)).text_color(p.muted).child(text);
        let hint = |text: SharedString| div().text_size(px(12.0)).text_color(p.muted).child(text);
        let rule = || div().h(px(1.0)).w_full().bg(p.line);
        let chevron = |window: &mut Window, cx: &App| {
            icon("chevron-right", 12.0, p.roles.muted(), window, cx)
        };

        let mut body = div().w(px(470.0)).flex().flex_col().gap(px(8.0));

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
            let columns = [FIELD_WIDTH, FIELD_WIDTH, 44.0, FIELD_WIDTH, 24.0];
            let heads = [
                t(cx, "layers-blur"),
                t(cx, "layers-border"),
                t(cx, "layers-colour"),
                t(cx, "layers-alpha"),
            ];
            let header = div().ml(px(2.0)).flex().flex_row().gap(px(10.0)).children(
                heads
                    .into_iter()
                    .zip(columns)
                    .map(|(text, w)| label(text).w(px(w))),
            );
            let mut grid = div()
                .ml(px(2.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(header);
            let count = self.form.glows.len();
            for row in 0..count {
                let n = (row + 1).to_string();
                let colour_empty = self.form.glows[row].colour.is_empty();
                let colour_tip = if colour_empty {
                    format(
                        cx,
                        "layers-glow-colour-the-line-s",
                        None,
                        &[("arg1", n.clone())],
                    )
                } else {
                    format(cx, "layers-glow-colour", None, &[("arg1", n.clone())])
                };
                let remove = tool_button(
                    ("layers-glow-remove", row),
                    "remove",
                    24.0,
                    false,
                    count > 1,
                    window,
                    cx,
                )
                .w(px(34.0))
                .border_1()
                .border_color(p.control)
                .tooltip(tip_builder(format(
                    cx,
                    "layers-remove-glow",
                    None,
                    &[("arg1", n.clone())],
                )));
                let remove = if count > 1 {
                    remove.on_click(cx.listener(move |this, _, _, cx| {
                        if this.form.glows.len() > 1 && row < this.form.glows.len() {
                            this.form.glows.remove(row);
                            this.editing = None;
                            this.end_colour(true, cx);
                            this.edited(cx);
                        }
                    }))
                } else {
                    remove
                };
                grid = grid.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            self.field(
                                FieldId::GlowBlur(row),
                                ("layers-glow-blur", row),
                                Spec {
                                    width: FIELD_WIDTH,
                                    placeholder: None,
                                    enabled: true,
                                    name: format(
                                        cx,
                                        "layers-glow-blur",
                                        None,
                                        &[("arg1", n.clone())],
                                    )
                                    .into(),
                                },
                                &p,
                                cx,
                            ),
                        )
                        .child(
                            self.field(
                                FieldId::GlowBorder(row),
                                ("layers-glow-border", row),
                                Spec {
                                    width: FIELD_WIDTH,
                                    placeholder: None,
                                    enabled: true,
                                    name: format(
                                        cx,
                                        "layers-glow-border-added-to-the",
                                        None,
                                        &[("arg1", n.clone())],
                                    )
                                    .into(),
                                },
                                &p,
                                cx,
                            ),
                        )
                        .child(div().w(px(44.0)).child(self.swatch(
                            ColourTarget::Glow(row),
                            ("layers-glow-colour", row),
                            true,
                            colour_tip.into(),
                            &p,
                            cx,
                        )))
                        .child(
                            self.field(
                                FieldId::GlowAlpha(row),
                                ("layers-glow-alpha", row),
                                Spec {
                                    width: FIELD_WIDTH,
                                    placeholder: None,
                                    enabled: true,
                                    name: format(
                                        cx,
                                        "layers-glow-alpha-hex",
                                        None,
                                        &[("arg1", n.clone())],
                                    )
                                    .into(),
                                },
                                &p,
                                cx,
                            ),
                        )
                        .child(remove),
                );
            }
            body = body.child(grid);
            let can_add = count < MAX_GLOWS;
            let add = tool_button("layers-add-glow", "add", 24.0, false, can_add, window, cx)
                .w(px(34.0))
                .border_1()
                .border_color(p.control)
                .tooltip(tip_builder(t(cx, "layers-add-a-glow-layer")));
            let add = if can_add {
                add.on_click(cx.listener(|this, _, _, cx| {
                    if this.form.glows.len() < MAX_GLOWS {
                        this.form.glows.push(GlowRow::default());
                        this.edited(cx);
                    }
                }))
            } else {
                add
            };
            body = body.child(div().ml(px(-4.0)).child(add));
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
            let segment = |ix: usize, text: SharedString, chosen: bool, cx: &mut Context<Self>| {
                div()
                    .id(("layers-under", ix))
                    .h_full()
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(chosen, |d| d.bg(p.accent).text_color(p.on_accent))
                    .when(!chosen, |d| d.hover(|s| s.bg(p.hover)))
                    .cursor_pointer()
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let transparent = ix == 1;
                        if this.form.under_transparent != transparent {
                            this.form.under_transparent = transparent;
                            this.edited(cx);
                        }
                    }))
            };
            let transparent = self.form.under_transparent;
            let under = div()
                .h(px(24.0))
                .flex()
                .flex_row()
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .border_color(p.control)
                .overflow_hidden()
                .child(segment(0, t(cx, "layers-border-colour"), !transparent, cx))
                .child(
                    segment(1, t(cx, "layers-transparent"), transparent, cx)
                        .tooltip(tip_builder(t(cx, "layers-a-thin-fill-coloured-border"))),
                );
            let blur_field = self.field(
                FieldId::BorderBlur,
                "layers-border-blur",
                Spec {
                    width: FIELD_WIDTH,
                    placeholder: Some(t(cx, "layers-line-s")),
                    enabled: true,
                    name: t(cx, "layers-border-blur"),
                },
                &p,
                cx,
            );
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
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
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(div().flex().child(under))
                            .child(
                                div()
                                    .h(px(24.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(blur_field)
                                    .child(hint(t(cx, "layers-the-fill-keeps-the-line"))),
                            ),
                    ),
            );
            let fade_on = self.form.fade_fix;
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        check_box(
                            "layers-fade-fix",
                            t(cx, "layers-hide-the-fill-under-the"),
                            fade_on,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.form.fade_fix = !this.form.fade_fix;
                            this.edited(cx);
                        })),
                    )
                    .child(self.field(
                        FieldId::FadeMs,
                        "layers-fade-ms",
                        Spec {
                            width: SHORT_FIELD_WIDTH,
                            placeholder: None,
                            enabled: fade_on,
                            name: t(cx, "layers-fade-transition-ms"),
                        },
                        &p,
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
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        check_box(
                            "layers-second-border",
                            t(cx, "layers-second-border"),
                            second_on,
                            &p,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.form.second = !this.form.second;
                            this.edited(cx);
                        })),
                    )
                    .child(self.field(
                        FieldId::SecondWidth,
                        "layers-second-width",
                        Spec {
                            width: SHORT_FIELD_WIDTH,
                            placeholder: None,
                            enabled: second_on,
                            name: t(cx, "layers-second-border-width"),
                        },
                        &p,
                        cx,
                    ))
                    .child(self.swatch(
                        ColourTarget::Second,
                        "layers-second-colour",
                        second_on,
                        second_tip,
                        &p,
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
                &p,
                cx,
            );
            let near = self.swatch(
                ColourTarget::Near,
                "layers-near-colour",
                true,
                near_tip,
                &p,
                cx,
            );
            let far = self.swatch(
                ColourTarget::Far,
                "layers-far-colour",
                true,
                far_tip,
                &p,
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
                &p,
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
                &p,
                cx,
            );
            let row = || {
                div()
                    .h(px(24.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
            };
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(row().child(t(cx, "layers-steps")))
                            .child(row().child(t(cx, "layers-colour")))
                            .child(row().child(t(cx, "layers-alpha"))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                row()
                                    .child(steps)
                                    .child(hint(t(cx, "layers-auto-one-a-pixel-of"))),
                            )
                            .child(row().child(near).children(chevron(window, cx)).child(far))
                            .child(
                                row()
                                    .child(near_alpha)
                                    .children(chevron(window, cx))
                                    .child(far_alpha),
                            ),
                    ),
            );
        }

        body = body.child(rule());
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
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
                    &p,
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
            div()
                .mt(px(4.0))
                .min_h(px(34.0))
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .mt(px(1.0))
                        .children(icon(role, 14.0, tint, window, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(colour_to_rgba(tint))
                        .child(SharedString::from(text)),
                ),
        );

        let mut root = div()
            .id("blur-and-glow-layers")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.editing.is_some() {
                        this.editing = None;
                        cx.notify();
                    }
                }),
            )
            .child(body);
        if let Some(popover) = self.colour_popover(cx) {
            root = root.child(popover);
        }
        root
    }
}

impl DialogContent for BlurGlowWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let preview = check_box(
            "layers-preview",
            translate(cx, "layers-preview-on-video"),
            self.preview,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.preview = !this.preview;
            this.changed(cx);
        }));
        vec![preview.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let can_apply = self.status(cx).can_apply;
        let build = push_button(
            "layers-build",
            translate(cx, "layers-build-layers"),
            true,
            can_apply,
            &p,
        )
        .track_focus(&self.build_focus);
        let build = if can_apply {
            build.on_click(cx.listener(|this, _, _, cx| this.build(cx)))
        } else {
            build
        };
        let cancel = push_button(
            "layers-cancel",
            translate(cx, "layers-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![build.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens the "Blur and glow layers" dialog, or raises it when it is already open.
pub(crate) fn open_blur_and_glow(window: &mut Window, cx: &mut App) -> bool {
    if let Some(open) = cx.try_global::<OpenBlurGlow>().map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| BlurGlowWindow::new(handle.clone(), cx));
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new(
        "blurAndGlowLayers",
        translate(cx, "layers-blur-and-glow-layers"),
    );
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.default_button = Some(view.read(cx).build_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.build(cx));
        }
    }));
    spec.on_reject = Some(Rc::new(|_, cx| {
        clear_preview(cx);
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.set_global(OpenBlurGlow(opened));
    true
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler("GLOBAL_BLUR_AND_GLOW_LAYERS", |_args, window, cx| {
        let opened = window.is_some_and(|w| open_blur_and_glow(w, cx));
        Ok(json!({ "opened": opened }))
    });
    reg.register_handler(
        "GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT",
        |_args, _window, cx| {
            let (ok, text) = repeat_blur_and_glow(cx);
            toast(ok, text.clone(), cx);
            Ok(json!({ "ok": ok, "text": text }))
        },
    );
}
