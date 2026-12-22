use std::collections::BTreeSet;

use hikari_document::{CommandRefusal, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::TextMeasurePort;
use hikari_subtitle::LineId;
use hikari_visual_tools::{
    AllTagsChange, AllTagsSetting, AllTagsTool, Gesture, OrgMode, PerspectiveReader,
    PerspectiveStyleCache, PerspectiveTextMeasure, PointF, Pointer, PointerButton, PointerKind,
    PositionShifterTool, Quad, SourceGeometry, ValueEdit, VideoView, VisualHost, VisualTool, clip,
    default_all_tags, drawing, perspective, script_resolution, shift_kind,
};
use serde_json::{Value, json};

use crate::host::{ApiHost, MediaHost, TypesetHost};
use crate::media_ops::{
    cannot_draw, frame_of, ink_bounds, no_line, no_video, not_drawn, with_only_line,
};
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail, fail_with};
use crate::write_ops::op_document_apply;

const DEFAULT_TOLERANCE: f64 = 4.0;
const DEVICE_SCALE: i32 = 100;

fn bad_param(pointer: impl Into<String>, why: &str) -> ApiResult {
    let ptr = pointer.into();
    fail_with(
        errors::INVALID_PARAMS,
        format!("Parameter {ptr}: {why}."),
        json!({ "pointer": ptr }),
    )
}

fn layout_res_y(document: &SubtitleDocument) -> i32 {
    let text = document.script_info(b"LayoutResY").unwrap_or_default();
    let sign = usize::from(text.first() == Some(&b'-'));
    let digits = text[sign..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    std::str::from_utf8(&text[..sign + digits])
        .ok()
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

fn screen_z(document: &SubtitleDocument, script_h: i32, video_h: i32) -> f64 {
    let layout = layout_res_y(document);
    let basis = if layout > 0 {
        layout
    } else if video_h > 0 {
        video_h
    } else {
        script_h
    };
    perspective::screen_z(script_h, basis)
}

fn reader_of<'a>(
    typeset: Option<&'a dyn TypesetHost>,
    document: &'a SubtitleDocument,
) -> PerspectiveReader<'a> {
    let res = script_resolution(document);
    PerspectiveReader {
        document: Some(document),
        width: res.width,
        height: res.height,
        measure: typeset.map(TypesetHost::measure).unwrap_or_default(),
        ..PerspectiveReader::default()
    }
}

fn point_json(p: PointF) -> Value {
    json!({
        "x": f64::from(p.x),
        "y": f64::from(p.y),
    })
}

fn lines_of(document: &SubtitleDocument, ids: &Value) -> Result<Vec<LineId>, Box<ApiError>> {
    let mut out = Vec::new();
    for raw in ids.as_array().into_iter().flatten() {
        let id = LineId(raw.as_u64().unwrap_or(0));
        if document.line(id).is_none() {
            return Err(no_line(id));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

struct Sandbox<'a> {
    session: DocumentSession,
    lines: Vec<LineId>,
    view: VideoView,
    gesture: Option<Gesture>,
    time_ms: i64,
    measure: PerspectiveTextMeasure<'a>,
    tags: Vec<AllTagsSetting>,
}

impl<'a> Sandbox<'a> {
    fn new(
        document: &SubtitleDocument,
        lines: Vec<LineId>,
        typeset: Option<&'a dyn TypesetHost>,
    ) -> Self {
        let mut session = DocumentSession::new(document.clone(), false);
        let first = lines.first().copied();
        let selected: BTreeSet<LineId> = lines.iter().copied().collect();
        session.set_selection(Selection {
            active: first,
            selected,
            anchor: first,
            extent: None,
        });
        let script = script_resolution(document);
        let mut view = VideoView::default();
        view.set_client(script.width * DEVICE_SCALE, script.height * DEVICE_SCALE, 0);
        view.set_script(script.width, script.height);
        view.open(SourceGeometry {
            width: script.width,
            height: script.height,
            sar_num: 1,
            sar_den: 1,
        });
        let time_ms = first
            .and_then(|id| document.line(id))
            .map(|l| l.start.value.microseconds() / 1000)
            .unwrap_or(0);
        Self {
            session,
            lines,
            view,
            gesture: None,
            time_ms,
            measure: typeset.map(TypesetHost::measure).unwrap_or_default(),
            tags: Vec::new(),
        }
    }

    fn changed(&self, original: &SubtitleDocument) -> Value {
        let mut out = Vec::new();
        for &id in &self.lines {
            let (Some(before), Some(after)) = (original.line(id), self.session.document().line(id))
            else {
                continue;
            };
            if before.text != after.text {
                out.push(json!({
                    "line": id.0,
                    "text": String::from_utf8_lossy(&after.text),
                }));
            }
        }
        Value::Array(out)
    }
}

impl VisualHost for Sandbox<'_> {
    fn view(&self) -> &VideoView {
        &self.view
    }

    fn session(&self) -> Option<&DocumentSession> {
        Some(&self.session)
    }

    fn active_line(&self) -> Option<LineId> {
        self.lines.first().copied()
    }

    fn batch_targets(&self) -> Vec<LineId> {
        self.lines.clone()
    }

    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.gesture.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let g = Gesture::begin(&self.session, targets, history)?;
        self.gesture = Some(g);
        Ok(())
    }

    fn gesture(&self) -> Option<&Gesture> {
        self.gesture.as_ref()
    }

    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.gesture.as_mut()
    }

    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        if let Some(g) = self.gesture.take() {
            g.commit(&mut self.session)?;
        }
        Ok(())
    }

    fn cancel_gesture(&mut self) {
        self.gesture = None;
    }

    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.encode_utf16().count() as i32, 14)
    }

    fn tool_changed(&mut self) {}

    fn video_time_ms(&self) -> i64 {
        self.time_ms
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        self.measure.port
    }

    fn font_leased(&self, name: &str) -> bool {
        self.measure.leased.is_some_and(|f| f(name))
    }

    fn falls_back_to_leased(&self, font: &str, bold: bool, italic: bool, text: &str) -> bool {
        self.measure
            .falls_back_to_leased
            .is_some_and(|f| f(font, bold, italic, text))
    }

    fn all_tags_settings(&self) -> Option<&[AllTagsSetting]> {
        Some(&self.tags)
    }
}

pub(crate) fn op_typeset_perspective(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let document = session.document();
    let line_id = LineId(params["line"].as_u64().unwrap_or(0));
    let Some(line) = document.line(line_id) else {
        return Err(no_line(line_id));
    };
    let pts = params["quad"].as_array().cloned().unwrap_or_default();
    if pts.len() != 4 {
        return bad_param("/quad", "give four corners");
    }
    let mut quad: Quad = [PointF::default(); 4];
    for (dst, pt) in quad.iter_mut().zip(pts.iter()) {
        *dst = PointF::new(
            pt["x"].as_f64().unwrap_or(0.0) as f32,
            pt["y"].as_f64().unwrap_or(0.0) as f32,
        );
    }
    if !perspective::convex(&quad) {
        return bad_param(
            "/quad",
            "the corners must go round a convex quad: top left, top right, bottom right, bottom left",
        );
    }
    let mode = match params.get("origin").and_then(Value::as_str) {
        Some("keep") => OrgMode::Keep,
        Some("nofax") => OrgMode::NoFax,
        _ => OrgMode::Center,
    };
    let reader = reader_of(host.typeset, document);
    let mut styles = PerspectiveStyleCache::default();
    let Some(state) = perspective::read_line(&reader, line, &mut styles) else {
        return fail_with(
            errors::REFUSED,
            format!("Line {} cannot be measured here.", line_id.0),
            json!({ "reason": "unmeasured", "line": line_id.0 }),
        );
    };
    let video_h = host
        .media
        .as_deref()
        .filter(|m| m.video_open())
        .map(|m| m.video_size().1 as i32)
        .unwrap_or(0);
    let z = screen_z(document, reader.height, video_h);
    let Some(out) =
        perspective::quad_to_transform(&quad, &state.box_rect, mode, &state.transform, z)
    else {
        return bad_param("/quad", "no transform puts the Line on that quad");
    };
    let text = perspective::write_transform_line(&reader, &mut styles, line, &out);
    Ok(json!({
        "line": line_id.0,
        "text": text,
        "transform": {
            "pos": point_json(out.pos),
            "org": point_json(out.org),
            "frx": out.frx,
            "fry": out.fry,
            "frz": out.frz,
            "fax": out.fax,
            "fscx": out.fscx,
            "fscy": out.fscy,
        },
    }))
}

pub(crate) fn op_typeset_clip(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let line_id = LineId(params["line"].as_u64().unwrap_or(0));
    let Some(line) = session.document().line(line_id) else {
        return Err(no_line(line_id));
    };
    let inverse = params
        .get("inverse")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut text = String::from_utf8_lossy(&line.text).into_owned();
    if let Some(rect) = params.get("rect") {
        let corner = |k: &str| rect[k].as_f64().unwrap_or(0.0).round() as i32;
        let ax = corner("x1");
        let bx = corner("x2");
        let ay = corner("y1");
        let by = corner("y2");
        text = clip::put_rectangle(
            text,
            ax.min(bx),
            ay.min(by),
            ax.max(bx),
            ay.max(by),
            inverse,
        );
    } else if let Some(shape) = params.get("vector").and_then(Value::as_str) {
        text = clip::put_vector(text, shape, None);
        if !shape.is_empty()
            && let Some(renamed) =
                clip::rename_clips(&text, if inverse { "iclip" } else { "clip" }, true)
        {
            text = renamed;
        }
    } else {
        return bad_param("/rect", "give rect or vector");
    }
    Ok(json!({
        "line": line_id.0,
        "text": text,
    }))
}

pub(crate) fn op_typeset_drawing(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let document = session.document();
    let line_id = LineId(params["line"].as_u64().unwrap_or(0));
    let Some(line) = document.line(line_id) else {
        return Err(no_line(line_id));
    };
    let (position, mut alignment) = if let Some(at) = params.get("position") {
        (
            PointF::new(
                at["x"].as_f64().unwrap_or(0.0) as f32,
                at["y"].as_f64().unwrap_or(0.0) as f32,
            ),
            7,
        )
    } else {
        let reader = reader_of(host.typeset, document);
        let mut styles = PerspectiveStyleCache::default();
        let state = perspective::read_tags(&reader, line, &mut styles);
        (state.transform.pos, state.transform.an)
    };
    if let Some(an) = params.get("alignment").and_then(Value::as_i64) {
        alignment = an as i32;
    }
    let shape = params["shape"].as_str().unwrap_or("");
    let put = drawing::drawing_tags::put_drawing(
        String::from_utf8_lossy(&line.text).into_owned(),
        shape,
        position,
        alignment,
        None,
    );
    Ok(json!({
        "line": line_id.0,
        "text": put.text,
    }))
}

const SHIFT_KINDS: &[(&str, i32)] = &[
    ("position", shift_kind::POSITION),
    ("move_start", shift_kind::MOVE_START),
    ("move_end", shift_kind::MOVE_END),
    ("clip", shift_kind::CLIP),
    ("drawing", shift_kind::DRAWING),
    ("origin", shift_kind::ORIGIN),
];

pub(crate) fn op_typeset_shift(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let document = session.document();
    let lines = lines_of(document, &params["lines"])?;
    let mut kinds = 0i32;
    if let Some(named) = params.get("kinds").and_then(Value::as_array) {
        for kind in named {
            if let Some(s) = kind.as_str() {
                for &(name, bit) in SHIFT_KINDS {
                    if name == s {
                        kinds |= bit;
                    }
                }
            }
        }
    } else {
        kinds = shift_kind::POSITION
            | shift_kind::MOVE_START
            | shift_kind::MOVE_END
            | shift_kind::CLIP
            | shift_kind::ORIGIN;
    }
    let mut sandbox = Sandbox::new(document, lines, host.typeset);
    let mut tool = PositionShifterTool::new();
    let mut bits = 0i32;
    for (i, &(_, bit)) in SHIFT_KINDS.iter().enumerate() {
        if kinds & bit != 0 {
            bits |= 1 << i;
        }
    }
    tool.set_toggled(bits, None);
    tool.selected(&mut sandbox);
    tool.reset(&mut sandbox);
    let Some(first) = tool.elements().first() else {
        return Ok(json!({ "lines": [] }));
    };
    let x = first.elem.x.round() as i32;
    let y = first.elem.y.round() as i32;
    let to_x = x.saturating_add(
        (params["dx"].as_f64().unwrap_or(0.0) * f64::from(DEVICE_SCALE)).round() as i32,
    );
    let to_y = y.saturating_add(
        (params["dy"].as_f64().unwrap_or(0.0) * f64::from(DEVICE_SCALE)).round() as i32,
    );
    let press = Pointer {
        kind: PointerKind::Press,
        button: PointerButton::Right,
        right_down: true,
        x,
        y,
        ..Pointer::default()
    };
    tool.pointer(&press, &mut sandbox);
    let move_ptr = Pointer {
        kind: PointerKind::Move,
        button: PointerButton::None,
        right_down: true,
        x: to_x,
        y: to_y,
        ..press
    };
    tool.pointer(&move_ptr, &mut sandbox);
    let release = Pointer {
        kind: PointerKind::Release,
        button: PointerButton::Right,
        right_down: false,
        ..move_ptr
    };
    tool.pointer(&release, &mut sandbox);
    Ok(json!({ "lines": sandbox.changed(document) }))
}

fn definition_named(name: &str) -> Option<AllTagsSetting> {
    let trimmed = name.strip_prefix('\\').unwrap_or(name);
    let wanted = if trimmed == "c" { "1c" } else { trimmed };
    default_all_tags()
        .into_iter()
        .find(|tag| tag.tag == wanted || tag.name == wanted)
}

fn definition_list() -> String {
    default_all_tags()
        .into_iter()
        .map(|t| t.tag)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The shorter of the decimal and scientific forms, as C++ `std::to_chars` writes a double.
fn number_text(value: f64) -> String {
    let fixed = value.to_string();
    let shortest = format!("{value:e}");
    let Some((mantissa, exponent)) = shortest.split_once('e') else {
        return fixed;
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let scientific = format!("{mantissa}e{exponent:+03}");
    if scientific.len() < fixed.len() {
        scientific
    } else {
        fixed
    }
}

pub(crate) fn op_typeset_hydra(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        );
    };
    let document = session.document();
    let lines = lines_of(document, &params["lines"])?;
    let Some(mut definition) = definition_named(params["tag"].as_str().unwrap_or("")) else {
        return bad_param("/tag", &format!("it is none of {}", definition_list()));
    };
    let change = match params["change"].as_str().unwrap_or("") {
        "set" => AllTagsChange::Set,
        "add" => AllTagsChange::Add,
        "multiply" => AllTagsChange::Multiply,
        "gradient" => AllTagsChange::Gradient,
        _ => return bad_param("/change", "unknown change"),
    };

    let mut fields: Vec<(String, f64)> = Vec::new();
    let max_values = usize::from(definition.num_of_values);
    let mut take = |key: &str, role: &str| {
        if let Some(arr) = params.get(key).and_then(Value::as_array) {
            for (i, val) in arr.iter().take(max_values).enumerate() {
                if let Some(n) = val.as_f64() {
                    fields.push((format!("{role}{i}"), n));
                }
            }
        }
    };
    let mut variant = -1i32;
    match change {
        AllTagsChange::Set => {
            take("values", "value");
            definition.mode = 1;
        }
        AllTagsChange::Add => {
            take("values", "by");
        }
        AllTagsChange::Multiply => {
            take("values", "start");
            take("perLine", "perLine");
            variant = if params.get("byLine").and_then(Value::as_str) == Some("add") {
                1
            } else {
                0
            };
        }
        AllTagsChange::Gradient => {
            take("values", "from");
            take("to", "to");
            let across_lines = params.get("across").and_then(Value::as_str) == Some("lines");
            let decreasing = params
                .get("decreasing")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            variant = if across_lines { 2 } else { 0 } + if decreasing { 1 } else { 0 };
        }
    }
    if fields.is_empty() {
        return bad_param("/values", "give at least one value");
    }

    let mut sandbox = Sandbox::new(document, lines, host.typeset);
    let tag_name = definition.tag.clone();
    sandbox.tags = vec![definition];
    let mut tool = AllTagsTool::new();
    tool.selected(&mut sandbox);
    tool.reset(&mut sandbox);
    tool.set_option("tag", 0, &mut sandbox);
    tool.set_option("change", change as i32, &mut sandbox);
    if variant >= 0 {
        tool.set_option("variant", variant, &mut sandbox);
    }
    for (i, (field, value)) in fields.iter().enumerate() {
        let edit = if i + 1 < fields.len() {
            ValueEdit::Sample
        } else {
            ValueEdit::Commit
        };
        if !tool.set_value(field, &number_text(*value), &mut sandbox, edit) {
            return fail_with(
                errors::REFUSED,
                format!("The tag \\{tag_name} cannot take that change here."),
                json!({ "reason": "refused", "value": field }),
            );
        }
    }
    Ok(json!({ "lines": sandbox.changed(document) }))
}

#[derive(Clone, Copy)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

fn bounds_json(b: Bounds) -> Value {
    json!({
        "x": b.left,
        "y": b.top,
        "width": b.right - b.left,
        "height": b.bottom - b.top,
    })
}

fn target_bounds(target: &Value, scale_x: f64, scale_y: f64) -> Bounds {
    if let Some(quad) = target.get("quad").and_then(Value::as_array) {
        let mut left = f64::INFINITY;
        let mut top = f64::INFINITY;
        let mut right = f64::NEG_INFINITY;
        let mut bottom = f64::NEG_INFINITY;
        for pt in quad {
            let x = pt["x"].as_f64().unwrap_or(0.0) * scale_x;
            let y = pt["y"].as_f64().unwrap_or(0.0) * scale_y;
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        return Bounds {
            left,
            top,
            right,
            bottom,
        };
    }
    let b = &target["box"];
    let x = b["x"].as_f64().unwrap_or(0.0);
    let y = b["y"].as_f64().unwrap_or(0.0);
    let w = b["width"].as_f64().unwrap_or(0.0);
    let h = b["height"].as_f64().unwrap_or(0.0);
    Bounds {
        left: x * scale_x,
        top: y * scale_y,
        right: (x + w) * scale_x,
        bottom: (y + h) * scale_y,
    }
}

struct CheckResult {
    frame: u64,
    ink: Option<Bounds>,
    target: Bounds,
    error: Option<f64>,
    pass: bool,
}

impl CheckResult {
    fn to_json(&self, line_id: u64) -> Value {
        json!({
            "line": line_id,
            "frame": self.frame,
            "pass": self.pass,
            "error": self.error,
            "ink": self.ink.map(bounds_json),
            "target": bounds_json(self.target),
        })
    }
}

fn err_of(res: ApiResult) -> Box<ApiError> {
    match res {
        Err(e) => e,
        Ok(_) => Box::new(ApiError::new(errors::UNAVAILABLE, "Unavailable.")),
    }
}

fn can_render(host: &ApiHost<'_>) -> Result<(), Box<ApiError>> {
    if !host.media.as_deref().is_some_and(MediaHost::video_open) {
        return Err(err_of(no_video()));
    }
    if host.render.is_none() {
        return Err(err_of(cannot_draw()));
    }
    Ok(())
}

fn run_check(
    host: &mut ApiHost<'_>,
    doc_id: DocumentId,
    item: &Value,
    tolerance: f64,
) -> Result<CheckResult, Box<ApiError>> {
    let line_id = LineId(item["line"].as_u64().unwrap_or(0));
    let (drawn, script_w, script_h, target_line) = {
        let Some(docs) = host.documents.as_deref() else {
            return Err(Box::new(ApiError::new(
                errors::UNAVAILABLE,
                "No documents are available.",
            )));
        };
        let Some(session) = docs.session(doc_id) else {
            return Err(Box::new(ApiError::with_data(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            )));
        };
        let document = session.document();
        let Some(line) = document.line(line_id) else {
            return Err(no_line(line_id));
        };
        let mut drawn = with_only_line(document, line_id);
        if let Some(text) = item.get("text").and_then(Value::as_str)
            && let Some(existing) = drawn.line(line_id)
        {
            let mut updated = (**existing).clone();
            updated.text = text.as_bytes().to_vec();
            updated.edited = true;
            updated.unparsed = false;
            drawn.replace_line(hikari_subtitle::SharedLine::new(updated));
        }
        let script = script_resolution(document);
        (drawn, script.width, script.height, (**line).clone())
    };
    let (vid_w, vid_h, frame) = {
        let Some(media) = host.media.as_deref() else {
            return Err(err_of(no_video()));
        };
        let (w, h) = media.video_size();
        let frame = frame_of(media, item, Some(&target_line));
        (w, h, frame)
    };
    let target = target_bounds(
        &item["target"],
        f64::from(vid_w) / f64::from(script_w),
        f64::from(vid_h) / f64::from(script_h),
    );
    let Some(render) = host.render.as_deref_mut() else {
        return Err(err_of(cannot_draw()));
    };
    let Some(overlay) = render.render(doc_id, &drawn, frame, vid_w, vid_h) else {
        return Err(err_of(not_drawn(frame)));
    };
    let (ink, error, pass) = if let Some(rect) = ink_bounds(&overlay) {
        let b = Bounds {
            left: f64::from(rect.x),
            top: f64::from(rect.y),
            right: f64::from(rect.x.saturating_add(rect.width)),
            bottom: f64::from(rect.y.saturating_add(rect.height)),
        };
        let err = (b.left - target.left)
            .abs()
            .max((b.top - target.top).abs())
            .max((b.right - target.right).abs())
            .max((b.bottom - target.bottom).abs());
        (Some(b), Some(err), err <= tolerance)
    } else {
        (None, None, false)
    };
    Ok(CheckResult {
        frame,
        ink,
        target,
        error,
        pass,
    })
}

pub(crate) fn op_typeset_check(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    can_render(host)?;
    let doc_id = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        resolve_document(docs, caller, params)?
    };
    let tolerance = params
        .get("tolerance")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_TOLERANCE);
    let line_id = params["line"].as_u64().unwrap_or(0);
    let checked = run_check(host, doc_id, params, tolerance)?;
    Ok(checked.to_json(line_id))
}

pub(crate) fn op_typeset_apply(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    can_render(host)?;
    let doc_id = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        resolve_document(docs, caller, params)?
    };
    let tolerance = params
        .get("tolerance")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_TOLERANCE);
    let items = params["lines"].as_array().cloned().unwrap_or_default();
    let mut checks = Vec::with_capacity(items.len());
    let mut failed = Vec::new();
    let mut edits = Vec::with_capacity(items.len());
    for item in &items {
        let line_id = item["line"].as_u64().unwrap_or(0);
        let checked = run_check(host, doc_id, item, tolerance)?;
        let res = checked.to_json(line_id);
        if !checked.pass {
            failed.push(res.clone());
        }
        checks.push(res);
        edits.push(json!({
            "op": "set_line",
            "line": line_id,
            "fields": { "text": item["text"] },
        }));
    }
    if !failed.is_empty() {
        return fail_with(
            errors::REFUSED,
            format!(
                "{} Line(s) do not land on their target within {} video pixels; nothing was applied. Fix the placement and check again.",
                failed.len(),
                number_text(tolerance)
            ),
            json!({ "reason": "check_failed", "lines": failed }),
        );
    }
    let mut forward = json!({
        "revision": params["revision"],
        "name": params["name"],
        "edits": edits,
    });
    if let Some(doc) = params.get("document") {
        forward["document"] = doc.clone();
    }
    let mut applied = op_document_apply(api, host, caller, &forward)?;
    applied["checks"] = Value::Array(checks);
    Ok(applied)
}
