use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div, px,
};
use hikari_api::{CLIP_URI_PREFIX, ClipMetadata, is_valid_clip_id};
use hikari_shell::controls::{Button, ButtonKind, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};
use serde_json::Value;

use super::TimelineAction;
use super::threads::chip;
use super::timeline::{TimelineView, card, str_of};
use crate::direction::flow_row;
use crate::tr_cx;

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
}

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

pub fn parse_burned_clip_item(item: &Value) -> Option<BurnedClipSpec> {
    if str_of(item, "kind") != "tool" {
        return None;
    }
    let output_json = parse_json_output(item);
    let is_burn_tool = str_of(item, "status") != "failed"
        && matches!(str_of(item, "tool"), "media.burn_clip" | "media_burn_clip");
    let payload = output_json.as_ref()?;

    let raw_uri = str_field(payload, &["uri", "clipUri", "clip_uri"])
        .or_else(|| str_field(item, &["uri", "clipUri", "clip_uri"]));
    let clip_id = raw_uri.and_then(parse_confined_clip_id).or_else(|| {
        str_field(payload, &["clipId", "clip_id"])
            .or_else(|| str_field(item, &["clipId", "clip_id"]))
            .filter(|id| is_valid_clip_id(id))
            .map(str::to_owned)
    })?;

    if !is_burn_tool {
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

impl TimelineView {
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

        let uri_box = div()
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
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(spec.uri.clone())),
            );

        let mut actions = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                Button::new(("agentClipOpen", index), tr_cx(cx, "agent-clip-open"))
                    .kind(ButtonKind::Highlighted)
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
        .child(uri_box);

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
}
