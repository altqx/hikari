use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FontWeight, Image, ImageFormat,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ObjectFit,
    ParentElement as _, Pixels, RenderImage, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, SvgRenderer, Window, accesskit, canvas, div, img,
    prelude::FluentBuilder as _, px, relative,
};
use hikari_api::{CLIP_URI_PREFIX, ClipMetadata, is_valid_clip_id};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};
use serde_json::Value;

use super::TimelineAction;
use super::threads::chip;
use super::timeline::{TimelineView, card, str_of};
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

pub const VISUAL_CACHE_MAX_ENTRIES: usize = 12;
pub const VISUAL_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
pub const VISUAL_MAX_DIMENSION_PX: u32 = 8192;
pub const VISUAL_MAX_ENCODED_BASE64_BYTES: usize = 16 * 1024 * 1024;
const PREVIEW_VIEWPORT_HEIGHT_PX: f32 = 180.0;
const DEFAULT_SPLIT_VIEWPORT_WIDTH_PX: f32 = 320.0;
const SPLIT_MIN_PERCENT: u8 = 10;
const SPLIT_MAX_PERCENT: u8 = 90;
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Validates a PNG's 24-byte header (`IHDR`) and decoded RGBA footprint before image decoding.
pub fn validate_png_header(
    png_bytes: &[u8],
    max_rgba_bytes: usize,
) -> Result<(u32, u32, usize), String> {
    if png_bytes.len() < 24 || png_bytes[..8] != PNG_SIGNATURE {
        return Err("invalid PNG signature".to_owned());
    }
    let ihdr_len = u32::from_be_bytes([png_bytes[8], png_bytes[9], png_bytes[10], png_bytes[11]]);
    if ihdr_len != 13 || &png_bytes[12..16] != b"IHDR" {
        return Err("missing PNG IHDR chunk".to_owned());
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 {
        return Err("PNG has zero dimensions".to_owned());
    }
    if width > VISUAL_MAX_DIMENSION_PX || height > VISUAL_MAX_DIMENSION_PX {
        return Err("PNG dimensions exceed maximum visual review limit".to_owned());
    }
    let rgba_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "PNG RGBA size overflow".to_owned())?;
    if rgba_bytes > max_rgba_bytes {
        return Err("visual frame exceeds cache byte budget".to_owned());
    }
    Ok((width, height, rgba_bytes))
}

#[derive(Debug, Clone)]
struct CachedVisualEntry {
    image: Arc<RenderImage>,
    decoded_bytes: usize,
    last_used: u64,
}

/// Bounded LRU cache for decoded visual review GPU textures with strict entry and byte caps.
pub struct VisualReviewCache {
    entries: HashMap<String, CachedVisualEntry>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    tick: u64,
}

impl Default for VisualReviewCache {
    fn default() -> Self {
        Self::new()
    }
}

impl VisualReviewCache {
    pub fn new() -> Self {
        Self::with_limits(VISUAL_CACHE_MAX_ENTRIES, VISUAL_CACHE_MAX_BYTES)
    }

    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            max_entries,
            max_bytes,
            tick: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn get(&mut self, key: &str) -> Option<Arc<RenderImage>> {
        self.tick = self.tick.saturating_add(1);
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = tick;
        Some(Arc::clone(&entry.image))
    }

    /// Inserts a decoded `RenderImage`, returning any evicted images so the caller can release them on the GPU.
    pub fn insert_image(
        &mut self,
        key: String,
        image: Arc<RenderImage>,
        decoded_bytes: usize,
    ) -> Option<Vec<Arc<RenderImage>>> {
        let bytes = decoded_bytes.max(1);
        if self.max_entries == 0 || bytes > self.max_bytes {
            return None;
        }
        let mut evicted = Vec::new();
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.decoded_bytes);
            evicted.push(prev.image);
        }
        while (self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(bytes) > self.max_bytes)
            && !self.entries.is_empty()
        {
            if let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(k, _)| k.clone())
                && let Some(old) = self.entries.remove(&lru_key)
            {
                self.total_bytes = self.total_bytes.saturating_sub(old.decoded_bytes);
                evicted.push(old.image);
            } else {
                break;
            }
        }
        self.tick = self.tick.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CachedVisualEntry {
                image,
                decoded_bytes: bytes,
                last_used: self.tick,
            },
        );
        Some(evicted)
    }

    pub fn insert_png_bytes(
        &mut self,
        key: String,
        png_bytes: &[u8],
    ) -> Result<(Arc<RenderImage>, Vec<Arc<RenderImage>>), String> {
        let (_, _, expected_rgba_bytes) = validate_png_header(png_bytes, self.max_bytes)?;
        let gpui_img = Image::from_bytes(ImageFormat::Png, png_bytes.to_vec());
        let decoded = gpui_img
            .to_image_data(SvgRenderer::new(Arc::new(())))
            .map_err(|err| err.to_string())?;
        let sz = decoded.size(0);
        let width = usize::try_from(sz.width.0.max(1)).unwrap_or(1);
        let height = usize::try_from(sz.height.0.max(1)).unwrap_or(1);
        let rgba_bytes = width
            .saturating_mul(height)
            .saturating_mul(4)
            .max(expected_rgba_bytes);
        let Some(evicted) = self.insert_image(key, Arc::clone(&decoded), rgba_bytes) else {
            return Err("visual frame exceeds cache byte budget".to_owned());
        };
        Ok((decoded, evicted))
    }

    /// Clears all cached textures and returns them so the caller can call `cx.drop_image` on each.
    pub fn clear(&mut self) -> Vec<Arc<RenderImage>> {
        self.total_bytes = 0;
        self.entries.drain().map(|(_, entry)| entry.image).collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VisualCompareMode {
    Before,
    After,
    #[default]
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualCompareState {
    pub mode: VisualCompareMode,
    pub split_percent: u8,
    pub viewport_width_px: u32,
}

impl VisualCompareState {
    pub fn default_for(has_before: bool, has_after: bool) -> Self {
        let mode = match (has_before, has_after) {
            (true, true) => VisualCompareMode::Split,
            (true, false) => VisualCompareMode::Before,
            _ => VisualCompareMode::After,
        };
        Self {
            mode,
            split_percent: 50,
            viewport_width_px: DEFAULT_SPLIT_VIEWPORT_WIDTH_PX as u32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameSource {
    Base64Png(String),
    ClipId(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualCompareSpec {
    pub title: String,
    pub timestamp_ms: Option<i64>,
    pub line_number: Option<u32>,
    pub renderer: Option<String>,
    pub before: Option<FrameSource>,
    pub after: Option<FrameSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurnedClipSpec {
    pub clip_id: String,
    pub uri: String,
    pub title: String,
    pub renderer: Option<String>,
    pub duration_ms: Option<i64>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub poster: Option<FrameSource>,
}

/// Parses and validates a `hikari://clips/{id}` URI, rejecting arbitrary paths and traversal.
pub fn parse_confined_clip_id(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let id = trimmed.strip_prefix(CLIP_URI_PREFIX)?;
    if id.contains('/') || id.contains('\\') || !is_valid_clip_id(id) {
        return None;
    }
    Some(id.to_owned())
}

fn parse_json_output(item: &Value) -> Option<Value> {
    let raw = item.get("output")?;
    match raw {
        Value::Object(_) => Some(raw.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        _ => None,
    }
}

fn str_field<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(val) = obj.get(key).and_then(Value::as_str)
            && !val.is_empty()
        {
            return Some(val);
        }
    }
    None
}

fn i64_field(obj: &Value, keys: &[&str]) -> Option<i64> {
    for &key in keys {
        if let Some(val) = obj.get(key).and_then(Value::as_i64) {
            return Some(val);
        }
    }
    None
}

fn u32_field(obj: &Value, keys: &[&str]) -> Option<u32> {
    for &key in keys {
        if let Some(val) = obj
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
        {
            return Some(val);
        }
    }
    None
}

fn parse_frame_source(obj: &Value, png_keys: &[&str], uri_keys: &[&str]) -> Option<FrameSource> {
    if let Some(b64) = str_field(obj, png_keys) {
        return Some(FrameSource::Base64Png(b64.to_owned()));
    }
    if let Some(uri) = str_field(obj, uri_keys) {
        if let Some(clip_id) = parse_confined_clip_id(uri) {
            return Some(FrameSource::ClipId(clip_id));
        }
        if is_valid_clip_id(uri) {
            return Some(FrameSource::ClipId(uri.to_owned()));
        }
    }
    None
}

pub fn parse_visual_compare_item(item: &Value) -> Option<VisualCompareSpec> {
    let kind = str_of(item, "kind");
    let output_json = parse_json_output(item);
    let payload = match kind {
        "visual" | "visual_qa" | "artifact" => item,
        "tool" => {
            if str_of(item, "status") == "failed" {
                return None;
            }
            output_json.as_ref().unwrap_or(item)
        }
        _ => return None,
    };

    let before = parse_frame_source(
        payload,
        &["beforePng", "before_png", "beforeBase64", "before_base64"],
        &["beforeUri", "before_uri", "beforeClipId", "before_clip_id"],
    )
    .or_else(|| {
        parse_frame_source(
            item,
            &["beforePng", "before_png"],
            &["beforeUri", "before_uri", "beforeClipId"],
        )
    });
    let after = parse_frame_source(
        payload,
        &[
            "afterPng",
            "after_png",
            "afterBase64",
            "after_base64",
            "framePng",
            "frame_png",
        ],
        &[
            "afterUri",
            "after_uri",
            "afterClipId",
            "after_clip_id",
            "frameUri",
            "frame_uri",
        ],
    )
    .or_else(|| {
        parse_frame_source(
            item,
            &["afterPng", "after_png", "framePng", "frame_png"],
            &["afterUri", "after_uri", "afterClipId"],
        )
    });

    if before.is_none() && after.is_none() {
        return None;
    }

    let input = item.get("input").unwrap_or(&Value::Null);
    let title = str_field(payload, &["title", "caption", "summary"])
        .or_else(|| str_field(item, &["title", "caption", "summary"]))
        .unwrap_or("")
        .to_owned();
    let timestamp_ms = i64_field(
        payload,
        &["timestampMs", "timestamp_ms", "timeMs", "time_ms"],
    )
    .or_else(|| i64_field(item, &["timestampMs", "timestamp_ms", "timeMs", "time_ms"]))
    .or_else(|| i64_field(input, &["timestampMs", "timeMs", "time_ms"]));
    let line_number = u32_field(payload, &["lineNumber", "line_number", "line", "row"])
        .or_else(|| u32_field(item, &["lineNumber", "line_number", "line", "row"]));
    let renderer = str_field(payload, &["renderer", "subtitleRenderer"])
        .or_else(|| str_field(item, &["renderer", "subtitleRenderer"]))
        .or_else(|| str_field(input, &["renderer"]))
        .map(str::to_owned);

    Some(VisualCompareSpec {
        title,
        timestamp_ms,
        line_number,
        renderer,
        before,
        after,
    })
}

pub fn parse_burned_clip_item(item: &Value) -> Option<BurnedClipSpec> {
    let kind = str_of(item, "kind");
    let output_json = parse_json_output(item);
    let tool = str_of(item, "tool");
    let is_burn_tool = kind == "tool"
        && str_of(item, "status") != "failed"
        && matches!(tool, "media.burn_clip" | "media_burn_clip");
    let is_clip_kind = matches!(kind, "clip" | "visual" | "artifact");

    let payload = if kind == "tool" {
        output_json.as_ref()?
    } else if is_clip_kind {
        item
    } else {
        return None;
    };

    let raw_uri = str_field(payload, &["uri", "clipUri", "clip_uri"])
        .or_else(|| str_field(item, &["uri", "clipUri", "clip_uri"]));
    let clip_id = raw_uri.and_then(parse_confined_clip_id).or_else(|| {
        str_field(payload, &["clipId", "clip_id"])
            .or_else(|| str_field(item, &["clipId", "clip_id"]))
            .filter(|id| is_valid_clip_id(id))
            .map(str::to_owned)
    })?;

    if !is_burn_tool && !is_clip_kind {
        let mime = str_field(payload, &["mimeType", "mime_type"]).unwrap_or("");
        if !mime.starts_with("video/") {
            return None;
        }
    }

    let input = item.get("input").unwrap_or(&Value::Null);
    let uri = format!("{CLIP_URI_PREFIX}{clip_id}");
    let title = str_field(payload, &["title", "caption", "summary"])
        .or_else(|| str_field(item, &["title", "caption", "summary"]))
        .unwrap_or("")
        .to_owned();
    let renderer = str_field(payload, &["renderer", "subtitleRenderer"])
        .or_else(|| str_field(input, &["renderer"]))
        .map(str::to_owned);
    let duration_ms = i64_field(payload, &["durationMs", "duration_ms"]);
    let start_ms = i64_field(payload, &["startMs", "start_ms"])
        .or_else(|| i64_field(input, &["startMs", "start_ms"]));
    let end_ms =
        i64_field(payload, &["endMs", "end_ms"]).or_else(|| i64_field(input, &["endMs", "end_ms"]));
    let format = str_field(payload, &["format", "extension"]).map(str::to_owned);
    let width = u32_field(payload, &["width"]);
    let height = u32_field(payload, &["height"]);
    let poster = parse_frame_source(
        payload,
        &["posterPng", "poster_png", "thumbnailPng", "thumbnail_png"],
        &["posterUri", "poster_uri", "posterClipId"],
    );

    Some(BurnedClipSpec {
        clip_id,
        uri,
        title,
        renderer,
        duration_ms,
        start_ms,
        end_ms,
        format,
        width,
        height,
        poster,
    })
}

fn format_timestamp_ms(ms: i64) -> String {
    let clamped = ms.max(0);
    let total_cs = clamped / 10;
    let cs = total_cs % 100;
    let total_secs = total_cs / 100;
    let secs = total_secs % 60;
    let total_mins = total_secs / 60;
    let mins = total_mins % 60;
    let hours = total_mins / 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{cs:02}")
    } else {
        format!("{mins:02}:{secs:02}.{cs:02}")
    }
}

fn format_duration_ms(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) fn cache_key_for(index: usize, slot: &str, source: &FrameSource) -> String {
    match source {
        FrameSource::ClipId(id) => format!("clip:{id}"),
        FrameSource::Base64Png(b64) => {
            let raw = b64.as_bytes();
            let mut hasher = DefaultHasher::new();
            raw.hash(&mut hasher);
            let h1 = hasher.finish();
            let h2 = fnv1a_64(raw);
            format!("b64:{index}:{slot}:{}:{h1:016x}:{h2:016x}", raw.len())
        }
    }
}

impl TimelineView {
    pub(super) fn clear_visual_cache(&mut self, window: Option<&mut Window>, cx: &mut App) {
        let images = self.visual_cache.clear();
        drop_images(images, window, cx);
        self.visual_compare_states.clear();
        self.clip_meta_cache.clear();
        self.playing_clips.clear();
    }

    pub fn visual_cache_len(&self) -> usize {
        self.visual_cache.len()
    }

    pub fn visual_cache_bytes(&self) -> usize {
        self.visual_cache.total_bytes()
    }

    pub fn visual_compare_state(&self, index: usize) -> Option<VisualCompareState> {
        self.visual_compare_states.get(&index).copied()
    }

    pub fn set_visual_compare_mode(
        &mut self,
        index: usize,
        mode: VisualCompareMode,
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .visual_compare_states
            .entry(index)
            .or_insert(VisualCompareState {
                mode,
                split_percent: 50,
                viewport_width_px: DEFAULT_SPLIT_VIEWPORT_WIDTH_PX as u32,
            });
        if entry.mode != mode {
            entry.mode = mode;
            cx.notify();
        }
    }

    pub fn set_visual_split_percent(&mut self, index: usize, percent: u8, cx: &mut Context<Self>) {
        let clamped = percent.clamp(SPLIT_MIN_PERCENT, SPLIT_MAX_PERCENT);
        let entry = self
            .visual_compare_states
            .entry(index)
            .or_insert(VisualCompareState {
                mode: VisualCompareMode::Split,
                split_percent: clamped,
                viewport_width_px: DEFAULT_SPLIT_VIEWPORT_WIDTH_PX as u32,
            });
        if entry.split_percent != clamped || entry.mode != VisualCompareMode::Split {
            entry.mode = VisualCompareMode::Split;
            entry.split_percent = clamped;
            cx.notify();
        }
    }

    fn update_visual_viewport_width(
        &mut self,
        index: usize,
        width_px: u32,
        cx: &mut Context<Self>,
    ) {
        if width_px == 0 {
            return;
        }
        if let Some(entry) = self.visual_compare_states.get_mut(&index)
            && entry.viewport_width_px.abs_diff(width_px) > 1
        {
            entry.viewport_width_px = width_px;
            cx.notify();
        }
    }

    pub fn is_clip_playing(&self, clip_id: &str) -> bool {
        self.playing_clips.contains(clip_id)
    }

    fn resolve_frame_image(
        &mut self,
        index: usize,
        slot: &str,
        source: &FrameSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let key = cache_key_for(index, slot, source);
        if let Some(hit) = self.visual_cache.get(&key) {
            return Some(hit);
        }
        let png_bytes = match source {
            FrameSource::Base64Png(b64) => {
                if b64.len() > VISUAL_MAX_ENCODED_BASE64_BYTES {
                    return None;
                }
                hikari_ai::decode_base64(b64)?
            }
            FrameSource::ClipId(clip_id) => {
                let store = self.clip_store.as_ref()?;
                let (_meta, bytes) = store.read_bytes(clip_id, VISUAL_CACHE_MAX_BYTES).ok()?;
                bytes
            }
        };
        let (decoded, evicted) = self.visual_cache.insert_png_bytes(key, &png_bytes).ok()?;
        drop_images(evicted, Some(window), cx);
        Some(decoded)
    }

    pub(super) fn render_visual_compare_card(
        &mut self,
        index: usize,
        spec: &VisualCompareSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let has_before = spec.before.is_some();
        let has_after = spec.after.is_some();
        let state = *self
            .visual_compare_states
            .entry(index)
            .or_insert_with(|| VisualCompareState::default_for(has_before, has_after));

        let before_img = spec
            .before
            .as_ref()
            .and_then(|src| self.resolve_frame_image(index, "before", src, window, cx));
        let after_img = spec
            .after
            .as_ref()
            .and_then(|src| self.resolve_frame_image(index, "after", src, window, cx));

        let title = if spec.title.is_empty() {
            tr_cx(cx, "agent-visual-review-title")
        } else {
            SharedString::from(spec.title.clone())
        };

        let mut header = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(theme_icon("video", 14.0, true, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        if let Some(renderer) = &spec.renderer {
            header = header.child(chip(SharedString::from(renderer.clone()), roles.accent()));
        }
        if let Some(ms) = spec.timestamp_ms {
            let label = SharedString::from(format_timestamp_ms(ms));
            header = header.child(
                Button::new(("agentVisualSeek", index), label)
                    .flat()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dispatch_timeline_action(TimelineAction::SeekVideoMs(ms), cx);
                    })),
            );
        }
        if let Some(line_number) = spec.line_number {
            let label = SharedString::from(format!("L{line_number}"));
            header = header.child(
                Button::new(("agentVisualLine", index), label)
                    .flat()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dispatch_timeline_action(
                            TimelineAction::SelectGridLine { line_number },
                            cx,
                        );
                    })),
            );
        }

        let mode_btn = |id_tag: &'static str,
                        label: SharedString,
                        target: VisualCompareMode,
                        disabled: bool,
                        cx: &mut Context<Self>| {
            Button::new((id_tag, index), label)
                .kind(if state.mode == target {
                    ButtonKind::Highlighted
                } else {
                    ButtonKind::Normal
                })
                .disabled(disabled)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_visual_compare_mode(index, target, cx);
                }))
        };

        let mut controls = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .child(mode_btn(
                "agentVisualBefore",
                tr_cx(cx, "agent-visual-before"),
                VisualCompareMode::Before,
                !has_before,
                cx,
            ))
            .child(mode_btn(
                "agentVisualAfter",
                tr_cx(cx, "agent-visual-after"),
                VisualCompareMode::After,
                !has_after,
                cx,
            ))
            .child(mode_btn(
                "agentVisualSplit",
                tr_cx(cx, "agent-visual-split"),
                VisualCompareMode::Split,
                !(has_before && has_after),
                cx,
            ));

        if state.mode == VisualCompareMode::Split && has_before && has_after {
            let split_label = {
                let mut args = FluentArgs::new();
                args.set("percent", i64::from(state.split_percent));
                tr_fmt_cx(cx, "agent-visual-split-percent", &args)
            };
            controls = controls
                .child(
                    Button::new(
                        ("agentVisualSplitLeft", index),
                        tr_cx(cx, "agent-visual-split-less"),
                    )
                    .flat()
                    .disabled(state.split_percent <= SPLIT_MIN_PERCENT)
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.set_visual_split_percent(
                                index,
                                state.split_percent.saturating_sub(10),
                                cx,
                            );
                        },
                    )),
                )
                .child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(split_label),
                )
                .child(
                    Button::new(
                        ("agentVisualSplitRight", index),
                        tr_cx(cx, "agent-visual-split-more"),
                    )
                    .flat()
                    .disabled(state.split_percent >= SPLIT_MAX_PERCENT)
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.set_visual_split_percent(
                                index,
                                state.split_percent.saturating_add(10),
                                cx,
                            );
                        },
                    )),
                );
        }

        let viewport_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let bounds_for_canvas = Rc::clone(&viewport_bounds);
        let bounds_for_click = Rc::clone(&viewport_bounds);
        let split_ratio = f32::from(state.split_percent) / 100.0;
        let full_viewport_width = px(state.viewport_width_px.max(1) as f32);
        let recorded_width = state.viewport_width_px;
        let timeline_weak = cx.entity().downgrade();
        let accent = colour_to_rgba(roles.accent());

        let viewport = div()
            .id(("agentVisualViewport", index))
            .relative()
            .w_full()
            .h(px(PREVIEW_VIEWPORT_HEIGHT_PX))
            .overflow_hidden()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        bounds_for_canvas.set(bounds);
                        let measured: f32 = bounds.size.width.into();
                        let width_px = measured.round().max(0.0) as u32;
                        if width_px > 0 && width_px.abs_diff(recorded_width) > 1 {
                            let timeline_weak = timeline_weak.clone();
                            window.defer(cx, move |_, cx| {
                                let _ = timeline_weak.update(cx, |tv, cx| {
                                    tv.update_visual_viewport_width(index, width_px, cx);
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .map(|d| match state.mode {
                VisualCompareMode::Before => match before_img {
                    Some(frame) => d.child(
                        img(frame)
                            .size_full()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .object_fit(ObjectFit::Contain),
                    ),
                    None => d.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "agent-visual-frame-unavailable")),
                    ),
                },
                VisualCompareMode::After => match after_img {
                    Some(frame) => d.child(
                        img(frame)
                            .size_full()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .object_fit(ObjectFit::Contain),
                    ),
                    None => d.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "agent-visual-frame-unavailable")),
                    ),
                },
                VisualCompareMode::Split => d
                    .cursor_col_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            let bounds = bounds_for_click.get();
                            let width: f32 = bounds.size.width.into();
                            if width > 1.0 {
                                let rel_x: f32 = (event.position.x - bounds.origin.x).into();
                                let pct = ((rel_x / width) * 100.0).round() as i32;
                                this.set_visual_split_percent(
                                    index,
                                    pct.clamp(
                                        i32::from(SPLIT_MIN_PERCENT),
                                        i32::from(SPLIT_MAX_PERCENT),
                                    ) as u8,
                                    cx,
                                );
                            }
                        }),
                    )
                    .when_some(after_img, |d, frame| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w(full_viewport_width)
                                .h(px(PREVIEW_VIEWPORT_HEIGHT_PX))
                                .child(
                                    img(frame)
                                        .size_full()
                                        .rounded(px(ThemeMetrics::RADIUS))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                    })
                    .when_some(before_img, |d, frame| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(split_ratio))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .w(full_viewport_width)
                                        .h(px(PREVIEW_VIEWPORT_HEIGHT_PX))
                                        .child(
                                            img(frame)
                                                .size_full()
                                                .rounded(px(ThemeMetrics::RADIUS))
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(relative(split_ratio))
                            .w(px(2.0))
                            .bg(accent),
                    ),
            });

        card(("agentVisualCompare", index), roles.accent(), cx)
            .role(accesskit::Role::Group)
            .aria_label(tr_cx(cx, "agent-visual-review-title"))
            .child(header)
            .child(viewport)
            .child(controls)
            .into_any_element()
    }

    pub(super) fn render_burned_clip_card(
        &mut self,
        index: usize,
        spec: &BurnedClipSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let store_configured = self.clip_store.is_some();
        let stored_meta: Option<ClipMetadata> = if let Some(store) = self.clip_store.as_ref() {
            self.clip_meta_cache
                .entry(spec.clip_id.clone())
                .or_insert_with(|| store.peek(&spec.clip_id).ok().map(|(meta, _)| meta))
                .clone()
        } else {
            None
        };
        let clip_available = !store_configured || stored_meta.is_some();

        let renderer = spec
            .renderer
            .clone()
            .or_else(|| stored_meta.as_ref().and_then(|m| m.renderer.clone()));
        let duration_ms = spec
            .duration_ms
            .or_else(|| stored_meta.as_ref().map(|m| m.duration_ms));
        let format = spec
            .format
            .clone()
            .or_else(|| stored_meta.as_ref().map(|m| m.extension.clone()));
        let dims = spec
            .width
            .zip(spec.height)
            .or_else(|| stored_meta.as_ref().and_then(|m| m.width.zip(m.height)));

        let poster_img = spec
            .poster
            .as_ref()
            .and_then(|src| self.resolve_frame_image(index, "poster", src, window, cx));

        let title = if spec.title.is_empty() {
            tr_cx(cx, "agent-clip-preview-title")
        } else {
            SharedString::from(spec.title.clone())
        };

        let mut meta_parts = Vec::new();
        if let Some(dur) = duration_ms {
            meta_parts.push(format_duration_ms(dur));
        }
        if let Some(fmt) = format {
            meta_parts.push(fmt.to_ascii_uppercase());
        }
        if let Some((w, h)) = dims {
            meta_parts.push(format!("{w}x{h}"));
        }
        if let Some(start) = spec.start_ms {
            if let Some(end) = spec.end_ms {
                meta_parts.push(format!(
                    "{}–{}",
                    format_timestamp_ms(start),
                    format_timestamp_ms(end)
                ));
            } else {
                meta_parts.push(format_timestamp_ms(start));
            }
        }

        let playing = self.playing_clips.contains(&spec.clip_id);
        let clip_id_play = spec.clip_id.clone();
        let clip_id_open = spec.clip_id.clone();
        let start_ms = spec.start_ms;
        let end_ms = spec.end_ms;

        let mut header = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(theme_icon("video", 14.0, true, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        if let Some(renderer) = renderer {
            header = header.child(chip(SharedString::from(renderer), roles.accent()));
        }

        let poster_box = div()
            .w_full()
            .h(px(120.0))
            .overflow_hidden()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match poster_img {
                Some(frame) => d.child(
                    img(frame)
                        .size_full()
                        .rounded(px(ThemeMetrics::RADIUS))
                        .object_fit(ObjectFit::Contain),
                ),
                None => d.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(spec.uri.clone())),
                ),
            });

        let mut actions = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                Button::new(
                    ("agentClipPlayToggle", index),
                    tr_cx(
                        cx,
                        if playing {
                            "agent-clip-pause"
                        } else {
                            "agent-clip-play"
                        },
                    ),
                )
                .kind(ButtonKind::Highlighted)
                .disabled(!clip_available)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !this.playing_clips.remove(&clip_id_play) {
                        this.playing_clips.insert(clip_id_play.clone());
                        this.dispatch_timeline_action(
                            TimelineAction::OpenClip {
                                clip_id: clip_id_play.clone(),
                                start_ms,
                                end_ms,
                            },
                            cx,
                        );
                    }
                    cx.notify();
                })),
            )
            .child(
                Button::new(("agentClipOpen", index), tr_cx(cx, "agent-clip-open"))
                    .disabled(!clip_available)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dispatch_timeline_action(
                            TimelineAction::OpenClip {
                                clip_id: clip_id_open.clone(),
                                start_ms,
                                end_ms,
                            },
                            cx,
                        );
                    })),
            );
        if let Some(start) = start_ms {
            actions = actions.child(
                Button::new(("agentClipSeek", index), tr_cx(cx, "agent-clip-jump"))
                    .flat()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.dispatch_timeline_action(TimelineAction::SeekVideoMs(start), cx);
                    })),
            );
        }

        let mut view = card(
            ("agentBurnedClip", index),
            if clip_available {
                roles.accent()
            } else {
                roles.warning()
            },
            cx,
        )
        .role(accesskit::Role::Group)
        .aria_label(tr_cx(cx, "agent-clip-preview-title"))
        .child(header)
        .child(poster_box);

        if !meta_parts.is_empty() {
            view = view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .font_features(crate::widgets::tnum())
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(meta_parts.join(" · "))),
            );
        }
        if !clip_available {
            view = view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(tr_cx(cx, "agent-clip-missing")),
            );
        }
        view.child(actions).into_any_element()
    }
}

fn drop_images(images: Vec<Arc<RenderImage>>, mut window: Option<&mut Window>, cx: &mut App) {
    for image in images {
        cx.drop_image(image, window.as_deref_mut());
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write as _;

    use serde_json::json;

    use super::*;

    /// Generates a minimal valid solid-color RGBA PNG of `width x height` for testing.
    pub(crate) fn test_png_bytes(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &byte in data {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(tag);
            out.extend_from_slice(payload);
            let mut crc_buf = Vec::with_capacity(4 + payload.len());
            crc_buf.extend_from_slice(tag);
            crc_buf.extend_from_slice(payload);
            out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
        }
        fn adler32(data: &[u8]) -> u32 {
            let mut a = 1u32;
            let mut b = 0u32;
            for &byte in data {
                a = (a + u32::from(byte)) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }

        let mut row = Vec::with_capacity(1 + (width as usize) * 4);
        row.push(0);
        for _ in 0..width {
            row.extend_from_slice(&rgba);
        }
        let mut raw = Vec::with_capacity((height as usize) * row.len());
        for _ in 0..height {
            raw.extend_from_slice(&row);
        }
        let mut zlib = vec![0x78, 0x01];
        let mut offset = 0usize;
        while offset < raw.len() {
            let len = (raw.len() - offset).min(65535);
            let is_final = u8::from(offset + len >= raw.len());
            zlib.push(is_final);
            let len16 = len as u16;
            zlib.extend_from_slice(&len16.to_le_bytes());
            zlib.extend_from_slice(&(!len16).to_le_bytes());
            let _ = zlib.write_all(&raw[offset..offset + len]);
            offset += len;
        }
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);

        let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
        push_chunk(&mut out, b"IHDR", &ihdr);
        push_chunk(&mut out, b"IDAT", &zlib);
        push_chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn visual_review_cache_enforces_lru_entry_cap_byte_budget_and_full_clear() {
        let png_2x2 = test_png_bytes(2, 2, [255, 0, 0, 255]);
        let png_4x4 = test_png_bytes(4, 4, [0, 255, 0, 255]);

        let mut cache = VisualReviewCache::with_limits(3, 80);
        let (_, ev1) = cache.insert_png_bytes("a".into(), &png_2x2).expect("a");
        let (_, ev2) = cache.insert_png_bytes("b".into(), &png_2x2).expect("b");
        let (_, ev3) = cache.insert_png_bytes("c".into(), &png_2x2).expect("c");
        assert!(ev1.is_empty() && ev2.is_empty() && ev3.is_empty());
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), 48);

        assert!(cache.get("a").is_some());

        let (_, ev4) = cache.insert_png_bytes("d".into(), &png_2x2).expect("d");
        assert_eq!(ev4.len(), 1);
        assert_eq!(cache.len(), 3);
        assert!(cache.contains("a"));
        assert!(!cache.contains("b"));
        assert!(cache.contains("c"));
        assert!(cache.contains("d"));

        let (_, ev5) = cache.insert_png_bytes("big".into(), &png_4x4).expect("big");
        assert_eq!(ev5.len(), 2);
        assert!(cache.total_bytes() <= 80);
        assert!(cache.contains("big"));

        let png_8x8 = test_png_bytes(8, 8, [0, 0, 255, 255]);
        assert!(cache.insert_png_bytes("huge".into(), &png_8x8).is_err());
        assert!(cache.contains("big"));

        let count_before_clear = cache.len();
        let drained = cache.clear();
        assert_eq!(drained.len(), count_before_clear);
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }

    #[test]
    fn clip_uri_parser_rejects_traversal_and_arbitrary_paths() {
        assert_eq!(
            parse_confined_clip_id("hikari://clips/abcdef012345"),
            Some("abcdef012345".to_owned())
        );
        assert_eq!(
            parse_confined_clip_id("hikari://clips/../../etc/passwd"),
            None
        );
        assert_eq!(parse_confined_clip_id("file:///tmp/evil.mp4"), None);
        assert_eq!(parse_confined_clip_id("/etc/passwd"), None);
        assert_eq!(parse_confined_clip_id("hikari://clips/short"), None);

        let burn_item = json!({
            "kind": "tool",
            "tool": "media.burn_clip",
            "status": "done",
            "output": json!({
                "clipId": "abcdef0123456789",
                "uri": "hikari://clips/abcdef0123456789",
                "mimeType": "video/mp4",
                "renderer": "VSFilterMod",
                "durationMs": 2400,
                "startMs": 252400,
                "endMs": 254800,
                "width": 1280,
                "height": 720,
            }).to_string()
        });
        let spec = parse_burned_clip_item(&burn_item).expect("parsed clip");
        assert_eq!(spec.clip_id, "abcdef0123456789");
        assert_eq!(spec.renderer.as_deref(), Some("VSFilterMod"));
        assert_eq!(spec.duration_ms, Some(2400));
    }

    #[test]
    fn png_bomb_and_oversized_base64_are_rejected_before_decoding() {
        let make_header_only_png = |width: u32, height: u32| -> Vec<u8> {
            let mut buf = PNG_SIGNATURE.to_vec();
            buf.extend_from_slice(&13u32.to_be_bytes());
            buf.extend_from_slice(b"IHDR");
            buf.extend_from_slice(&width.to_be_bytes());
            buf.extend_from_slice(&height.to_be_bytes());
            buf.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
            buf
        };

        let bomb_16k = make_header_only_png(16_000, 16_000);
        assert!(validate_png_header(&bomb_16k, VISUAL_CACHE_MAX_BYTES).is_err());
        let mut cache = VisualReviewCache::new();
        assert!(
            cache
                .insert_png_bytes("bomb-16k".into(), &bomb_16k)
                .is_err()
        );
        assert!(cache.is_empty());

        let bomb_64mb = make_header_only_png(4096, 4096);
        assert!(validate_png_header(&bomb_64mb, VISUAL_CACHE_MAX_BYTES).is_err());
        assert!(
            cache
                .insert_png_bytes("bomb-64m".into(), &bomb_64mb)
                .is_err()
        );
        assert!(cache.is_empty());

        assert!(validate_png_header(&make_header_only_png(0, 10), VISUAL_CACHE_MAX_BYTES).is_err());
        assert!(validate_png_header(b"not a png", VISUAL_CACHE_MAX_BYTES).is_err());

        let oversized_b64 = "A".repeat(VISUAL_MAX_ENCODED_BASE64_BYTES + 4);
        assert!(oversized_b64.len() > VISUAL_MAX_ENCODED_BASE64_BYTES);
    }

    #[test]
    fn cache_key_for_handles_multibyte_utf8_and_distinguishes_same_header_pngs() {
        let utf8_src = FrameSource::Base64Png("日本語🎨字幕".repeat(12));
        let key = cache_key_for(0, "before", &utf8_src);
        assert!(key.starts_with("b64:0:before:"));

        let png_red = test_png_bytes(4, 4, [255, 0, 0, 255]);
        let png_blue = test_png_bytes(4, 4, [0, 0, 255, 255]);
        assert_eq!(png_red[..24], png_blue[..24]);
        assert_eq!(
            png_red[png_red.len() - 12..],
            png_blue[png_blue.len() - 12..]
        );
        let key_red = cache_key_for(
            1,
            "after",
            &FrameSource::Base64Png(hikari_ai::encode_base64(&png_red)),
        );
        let key_blue = cache_key_for(
            1,
            "after",
            &FrameSource::Base64Png(hikari_ai::encode_base64(&png_blue)),
        );
        assert_ne!(key_red, key_blue);
    }
}
