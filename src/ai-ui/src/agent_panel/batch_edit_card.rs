use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, accesskit, div, px,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, theme_icon};
use hikari_shell::{LayoutDirection, active_theme, colour_to_rgba, program_direction};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled as _};
use serde_json::{Map, Value, json};

use super::TimelineAction;
use super::diff_card::render_word_diff_rows;
use super::items::{code_box_view, s};
use super::threads::chip;
use super::timeline::{TimelineView, card, str_of};
use crate::direction::flow_row;
use crate::review::AiReviewHub;
use crate::{tr_cx, tr_fmt_cx};

const TAG_BATCH_SCRIPT: u32 = 20;
const TAG_BATCH_DIFF: u32 = 21;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchEditMode {
    DocumentScript,
    HssPatch,
    BatchApply,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchEditSpec {
    pub mode: BatchEditMode,
    pub title: String,
    pub dry_run: bool,
    pub applied: bool,
    pub changed: bool,
    pub failed: bool,
    pub running: bool,
    pub stale: bool,
    pub document: Option<u64>,
    pub change_id: Option<u64>,
    pub affected_lines: usize,
    pub affected_styles: usize,
    pub block_count: Option<usize>,
    pub duration_ms: Option<i64>,
    pub script_preview: Option<String>,
    pub sample_rows: Vec<Value>,
    pub warnings: Vec<String>,
}

impl BatchEditSpec {
    pub fn can_atomic_undo(&self, already_undone: bool) -> bool {
        !already_undone
            && !self.dry_run
            && !self.stale
            && !self.running
            && !self.failed
            && self.applied
            && self.changed
            && self.change_id.is_some()
    }

    fn not_applied(&self) -> bool {
        !self.applied && !self.dry_run && !self.stale && !self.running && !self.failed
    }
}

fn parse_output_json(item: &Value) -> Option<Value> {
    let raw = item.get("output")?;
    match raw {
        Value::Object(_) => Some(raw.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        _ => None,
    }
}

fn usize_field(obj: &Value, keys: &[&str]) -> usize {
    for &key in keys {
        if let Some(v) = obj.get(key).and_then(Value::as_u64) {
            return usize::try_from(v).unwrap_or(usize::MAX);
        }
    }
    0
}

fn script_edit_row(edit: &Map<String, Value>) -> Option<Value> {
    let op = edit.get("op")?.as_str()?;
    let written = |key: &str| edit.get(key).and_then(Value::as_object);
    let text_of = |fields: Option<&Map<String, Value>>| {
        fields
            .and_then(|f| f.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let (change, before, after, fields) = match op {
        "set_line" => (
            "edited",
            text_of(written("before")),
            text_of(written("after")),
            written("after"),
        ),
        "insert_line" => (
            "inserted",
            String::new(),
            text_of(written("fields")),
            written("fields"),
        ),
        "delete_line" => ("deleted", text_of(written("before")), String::new(), None),
        "move_line" => ("moved", String::new(), String::new(), None),
        "set_style" | "delete_style" | "set_info" => {
            let target = edit.get("name").or_else(|| edit.get("key"));
            let target = target.and_then(Value::as_str).unwrap_or("");
            return Some(json!({ "change": "other", "what": format!("{op} {target}") }));
        }
        _ => return None,
    };
    let mut row = json!({ "change": change, "before": before, "after": after });
    for key in ["row", "line"] {
        if let Some(number) = edit.get(key) {
            row[key] = number.clone();
        }
    }
    if let Some(fields) = fields {
        let names: Vec<&str> = fields
            .keys()
            .map(String::as_str)
            .filter(|name| *name != "text")
            .collect();
        row["fields"] = json!(names.join(", "));
    }
    Some(row)
}

fn normalize_sample_rows(values: &[Value]) -> Vec<Value> {
    values
        .iter()
        .filter_map(|entry| {
            let obj = entry.as_object()?;
            let holds_plain_text = ["before", "after"]
                .iter()
                .any(|key| obj.get(*key).is_some_and(Value::is_string));
            if !holds_plain_text && let Some(row) = script_edit_row(obj) {
                return Some(row);
            }
            if obj.contains_key("before") || obj.contains_key("after") {
                return Some(entry.clone());
            }
            let row = obj
                .get("row")
                .or_else(|| obj.get("index"))
                .and_then(Value::as_i64);
            let line = obj
                .get("line")
                .or_else(|| obj.get("id"))
                .and_then(Value::as_u64);
            let before = obj
                .get("beforeText")
                .or_else(|| obj.get("oldText"))
                .or_else(|| obj.get("old"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let after = obj
                .get("afterText")
                .or_else(|| obj.get("newText"))
                .or_else(|| obj.get("new"))
                .or_else(|| obj.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let op = obj
                .get("op")
                .or_else(|| obj.get("change"))
                .or_else(|| obj.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("edited");
            let mut normalized = json!({
                "change": op,
                "before": before,
                "after": after,
            });
            if let Some(map) = normalized.as_object_mut() {
                if let Some(r) = row {
                    map.insert("row".to_owned(), json!(r));
                }
                if let Some(l) = line {
                    map.insert("line".to_owned(), json!(l));
                }
            }
            Some(normalized)
        })
        .collect()
}

pub fn parse_batch_edit_item(item: &Value) -> Option<BatchEditSpec> {
    let kind = str_of(item, "kind");
    let tool = str_of(item, "tool");
    let mode = if kind == "batch_edit" {
        match str_of(item, "mode") {
            "hss.patch" | "hss_patch" => BatchEditMode::HssPatch,
            "document_script" | "document.script" => BatchEditMode::DocumentScript,
            _ => BatchEditMode::BatchApply,
        }
    } else if kind == "tool" {
        match tool {
            "document_script" | "document.script" => BatchEditMode::DocumentScript,
            "hss.patch" | "hss_patch" => BatchEditMode::HssPatch,
            "batch_edit" => BatchEditMode::BatchApply,
            _ => return None,
        }
    } else {
        return None;
    };

    let status = str_of(item, "status");
    let running = status == "running";
    let failed = status == "failed";
    let stale = status == "stale" || item.get("stale").and_then(Value::as_bool).unwrap_or(false);

    let input = item.get("input").unwrap_or(&Value::Null);
    let output_json = parse_output_json(item);
    let out = output_json.as_ref().unwrap_or(item);

    let dry_run = out
        .get("dry_run")
        .or_else(|| out.get("dryRun"))
        .or_else(|| input.get("dry_run"))
        .or_else(|| input.get("dryRun"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let changed = out
        .get("changed")
        .and_then(Value::as_bool)
        .unwrap_or(!running && !failed && !dry_run);

    let applied = out
        .get("applied")
        .and_then(Value::as_bool)
        .unwrap_or(!dry_run && !running && !failed && changed);

    let summary_obj = out.get("summary").filter(|v| v.is_object());
    let (affected_lines, affected_styles) = if let Some(sum) = summary_obj {
        let lines = usize_field(sum, &["updated"])
            + usize_field(sum, &["inserted"])
            + usize_field(sum, &["deleted"])
            + usize_field(sum, &["moved"]);
        let styles = usize_field(sum, &["styles", "stylesUpdated", "stylesChanged"]);
        let lines = if lines == 0 {
            usize_field(sum, &["lines", "affectedLines"])
        } else {
            lines
        };
        (lines, styles)
    } else {
        let lines = usize_field(out, &["compiledLines", "affectedLines", "lines"]);
        let styles = usize_field(out, &["styles", "affectedStyles"]);
        (lines, styles)
    };

    let block_count = out
        .get("blockCount")
        .or_else(|| out.get("block_count"))
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());

    let duration_ms = item
        .get("durationMs")
        .or_else(|| item.get("duration_ms"))
        .or_else(|| out.get("durationMs"))
        .or_else(|| out.get("duration_ms"))
        .and_then(Value::as_i64)
        .filter(|&ms| ms >= 0);

    let script_preview = input
        .get("script")
        .and_then(Value::as_str)
        .or_else(|| item.get("script").and_then(Value::as_str))
        .map(str::to_owned)
        .or_else(|| {
            if mode == BatchEditMode::HssPatch {
                input
                    .get("patch")
                    .or_else(|| input.get("blocks"))
                    .or_else(|| input.get("source"))
                    .map(|val| match val {
                        Value::String(text) => text.clone(),
                        other => serde_json::to_string_pretty(other).unwrap_or_default(),
                    })
                    .filter(|s| !s.is_empty())
            } else {
                None
            }
        });

    let raw_sample = out
        .get("sample")
        .or_else(|| out.get("rows"))
        .or_else(|| item.get("rows"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let sample_rows = normalize_sample_rows(raw_sample);
    let affected_lines = if affected_lines == 0 && summary_obj.is_none() {
        sample_rows.len()
    } else {
        affected_lines
    };

    let warnings = out
        .get("warnings")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let title = [
        input.get("summary").and_then(Value::as_str),
        input.get("name").and_then(Value::as_str),
        item.get("name").and_then(Value::as_str),
        item.get("title").and_then(Value::as_str),
    ]
    .into_iter()
    .flatten()
    .find(|t| !t.is_empty())
    .unwrap_or("")
    .to_owned();

    let document = input
        .get("document")
        .or_else(|| item.get("document"))
        .or_else(|| out.get("document"))
        .and_then(Value::as_u64);
    let change_id = item
        .get("changeId")
        .or_else(|| item.get("change"))
        .or_else(|| out.get("changeId"))
        .or_else(|| out.get("change"))
        .and_then(Value::as_u64);

    Some(BatchEditSpec {
        mode,
        title,
        dry_run,
        applied,
        changed,
        failed,
        running,
        stale,
        document,
        change_id,
        affected_lines,
        affected_styles,
        block_count,
        duration_ms,
        script_preview,
        sample_rows,
        warnings,
    })
}

fn format_exec_time(ms: i64, cx: &App) -> SharedString {
    if ms >= 1000 {
        let mut args = FluentArgs::new();
        args.set("arg1", format!("{:.2}", ms as f64 / 1000.0));
        tr_fmt_cx(cx, "agent-batch-duration-seconds", &args)
    } else {
        let mut args = FluentArgs::new();
        args.set("arg1", ms.to_string());
        tr_fmt_cx(cx, "agent-batch-duration-ms", &args)
    }
}

impl TimelineView {
    pub fn is_batch_edit_undone(&self, index: usize) -> bool {
        self.batch_undone.contains(&index)
    }

    pub fn is_batch_script_expanded(&self, index: usize) -> bool {
        self.expanded.contains(&(index, TAG_BATCH_SCRIPT))
    }

    pub fn toggle_batch_script_expanded(&mut self, index: usize, cx: &mut Context<Self>) {
        self.timeline_unfolds = true;
        if !self.expanded.remove(&(index, TAG_BATCH_SCRIPT)) {
            self.expanded.insert((index, TAG_BATCH_SCRIPT));
        }
        cx.notify();
    }

    pub fn toggle_batch_diff_expanded(&mut self, index: usize, cx: &mut Context<Self>) {
        self.timeline_unfolds = true;
        if !self.expanded.remove(&(index, TAG_BATCH_DIFF)) {
            self.expanded.insert((index, TAG_BATCH_DIFF));
        }
        cx.notify();
    }

    pub fn undo_batch_edit(
        &mut self,
        index: usize,
        change_id: Option<u64>,
        document: Option<u64>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.batch_undone.contains(&index) {
            return false;
        }
        let Some(change_id) = change_id else {
            return false;
        };
        let undone = if let Some(cb) = self.timeline_action_cb.clone() {
            cb(
                TimelineAction::UndoBatchEdit {
                    change_id,
                    document,
                },
                cx,
            )
        } else if let Some(hub) = AiReviewHub::global(cx) {
            hub.update(cx, |hub, cx| {
                hub.undo_change(change_id, document.map(DocumentId), false, cx)
            })
        } else {
            false
        };
        if undone {
            self.batch_undone.insert(index);
            cx.notify();
        }
        undone
    }

    pub(super) fn render_batch_edit_card(
        &self,
        index: usize,
        spec: &BatchEditSpec,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let rtl = program_direction(cx) == LayoutDirection::Rtl;
        let undone = self.batch_undone.contains(&index);
        let script_open = self.expanded.contains(&(index, TAG_BATCH_SCRIPT));
        let diff_open = self.expanded.contains(&(index, TAG_BATCH_DIFF));

        let edge = if spec.failed {
            roles.danger()
        } else if spec.stale || spec.dry_run || spec.not_applied() {
            roles.warning()
        } else if undone {
            roles.muted()
        } else if spec.running {
            roles.accent()
        } else {
            roles.success()
        };

        let mode_label = match spec.mode {
            BatchEditMode::DocumentScript => tr_cx(cx, "agent-batch-mode-script"),
            BatchEditMode::HssPatch => tr_cx(cx, "agent-batch-mode-hss"),
            BatchEditMode::BatchApply => tr_cx(cx, "agent-batch-mode-apply"),
        };

        let title = if spec.title.is_empty() {
            tr_cx(cx, "agent-batch-edit-title")
        } else {
            SharedString::from(spec.title.clone())
        };

        let mut header = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(theme_icon(
                if spec.failed {
                    "notice-error"
                } else if spec.running {
                    "run-busy"
                } else if spec.not_applied() {
                    "notice-warning"
                } else {
                    "run-script"
                },
                14.0,
                true,
                window,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(chip(mode_label, roles.accent()));

        if spec.dry_run {
            header = header.child(chip(tr_cx(cx, "agent-batch-dry-run"), roles.warning()));
        }
        if spec.not_applied() {
            header = header.child(chip(tr_cx(cx, "agent-batch-not-applied"), roles.warning()));
        }
        if spec.stale {
            header = header.child(chip(tr_cx(cx, "agent-out-of-date"), roles.warning()));
        }
        if undone {
            header = header.child(chip(tr_cx(cx, "agent-diff-undone"), roles.muted()));
        }

        let mut stats = Vec::new();
        if spec.affected_lines > 0 {
            let mut args = FluentArgs::new();
            args.set("count", spec.affected_lines as i64);
            stats.push(tr_fmt_cx(cx, "agent-batch-affected-lines", &args).to_string());
        }
        if spec.affected_styles > 0 {
            let mut args = FluentArgs::new();
            args.set("count", spec.affected_styles as i64);
            stats.push(tr_fmt_cx(cx, "agent-batch-affected-styles", &args).to_string());
        }
        if let Some(blocks) = spec.block_count
            && blocks > 0
        {
            let mut args = FluentArgs::new();
            args.set("count", blocks as i64);
            stats.push(tr_fmt_cx(cx, "agent-batch-blocks", &args).to_string());
        }
        if let Some(ms) = spec.duration_ms {
            stats.push(format_exec_time(ms, cx).to_string());
        }

        let mut view = card(("agentBatchEdit", index), edge, cx)
            .role(accesskit::Role::Group)
            .aria_label(tr_cx(cx, "agent-batch-edit-title"))
            .child(header);

        if !stats.is_empty() {
            view = view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .font_features(crate::widgets::tnum())
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(stats.join(" · "))),
            );
        }

        if let Some(script) = &spec.script_preview {
            let chevron = if script_open {
                "chevron-down"
            } else if rtl {
                "chevron-left"
            } else {
                "chevron-right"
            };
            let raised = colour_to_rgba(roles.raised());
            view = view.child(
                flow_row(cx)
                    .id(("agentBatchScriptToggle", index))
                    .role(accesskit::Role::Button)
                    .aria_label(tr_cx(cx, "agent-batch-script-preview"))
                    .tab_index(0)
                    .w_full()
                    .p(px(2.0))
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            if !event.is_held {
                                this.toggle_batch_script_expanded(index, cx);
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !matches!(event, ClickEvent::Keyboard(_)) {
                            this.toggle_batch_script_expanded(index, cx);
                        }
                    }))
                    .child(theme_icon(chevron, 12.0, true, window, cx))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "agent-batch-script-preview")),
                    ),
            );
            if script_open {
                let trimmed = script.strip_suffix('\n').unwrap_or(script);
                let lines: Vec<&str> = trimmed.split('\n').collect();
                view = view.child(code_box_view(&lines, false, cx));
            }
        }

        if !spec.sample_rows.is_empty() {
            let chevron = if diff_open {
                "chevron-down"
            } else if rtl {
                "chevron-left"
            } else {
                "chevron-right"
            };
            let raised = colour_to_rgba(roles.raised());
            let mut diff_args = FluentArgs::new();
            diff_args.set("count", spec.sample_rows.len() as i64);
            view = view.child(
                flow_row(cx)
                    .id(("agentBatchDiffToggle", index))
                    .role(accesskit::Role::Button)
                    .aria_label(tr_cx(cx, "agent-batch-diff-preview"))
                    .tab_index(0)
                    .w_full()
                    .p(px(2.0))
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            if !event.is_held {
                                this.toggle_batch_diff_expanded(index, cx);
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !matches!(event, ClickEvent::Keyboard(_)) {
                            this.toggle_batch_diff_expanded(index, cx);
                        }
                    }))
                    .child(theme_icon(chevron, 12.0, true, window, cx))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_fmt_cx(cx, "agent-batch-diff-preview-count", &diff_args)),
                    ),
            );
            if diff_open {
                view = view.child(render_word_diff_rows(
                    self.controller.clone(),
                    index,
                    &spec.sample_rows,
                    spec.document,
                    false,
                    cx,
                ));
            }
        }

        if spec.failed {
            let err = s(item, "output");
            if !err.is_empty() {
                view = view.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.danger()))
                        .child(SharedString::from(err.to_owned())),
                );
            }
        }

        for warning in spec.warnings.iter().take(3) {
            view = view.child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.warning()))
                    .child(SharedString::from(warning.clone())),
            );
        }

        let can_undo = spec.can_atomic_undo(undone);
        let change_id = spec.change_id;
        let document = spec.document;
        view = view.child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        ("agentBatchAtomicUndo", index),
                        tr_cx(cx, "agent-batch-atomic-undo"),
                    )
                    .icon("undo")
                    .disabled(!can_undo)
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.undo_batch_edit(index, change_id, document, cx);
                        },
                    )),
                ),
        );

        view.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_document_script_dry_run_applied_and_hss_patch_summaries() {
        let script_item = json!({
            "kind": "tool",
            "tool": "document_script",
            "status": "done",
            "durationMs": 145,
            "input": {
                "document": 7,
                "summary": "Shift OP signs by +120ms",
                "script": "for (const line of doc.lines) { line.start += 120; }",
                "dry_run": false
            },
            "output": json!({
                "revision": 12,
                "dry_run": false,
                "applied": true,
                "changed": true,
                "changeId": 42,
                "summary": {
                    "updated": 18,
                    "inserted": 2,
                    "deleted": 1,
                    "moved": 0,
                    "styles": 2,
                    "info": 0,
                    "totalEdits": 23
                },
                "sample": [
                    { "row": 14, "line": 101, "before": "Old text", "after": "New text", "change": "edited" }
                ],
                "warnings": ["Skipped 1 comment line"]
            }).to_string()
        });

        let parsed = parse_batch_edit_item(&script_item).expect("document_script parsed");
        assert_eq!(parsed.mode, BatchEditMode::DocumentScript);
        assert_eq!(parsed.title, "Shift OP signs by +120ms");
        assert!(!parsed.dry_run);
        assert!(parsed.applied);
        assert!(parsed.changed);
        assert_eq!(parsed.affected_lines, 21);
        assert_eq!(parsed.affected_styles, 2);
        assert_eq!(parsed.duration_ms, Some(145));
        assert_eq!(parsed.document, Some(7));
        assert_eq!(parsed.change_id, Some(42));
        assert_eq!(parsed.sample_rows.len(), 1);
        assert!(parsed.can_atomic_undo(false));
        assert!(!parsed.can_atomic_undo(true));

        let dry_item = json!({
            "kind": "tool",
            "tool": "document_script",
            "status": "done",
            "input": { "script": "doc.lines[0].text = 'x';", "dry_run": true },
            "output": json!({
                "dry_run": true,
                "applied": false,
                "changed": true,
                "changeId": 43,
                "summary": { "updated": 1, "inserted": 0, "deleted": 0, "moved": 0, "styles": 0 }
            }).to_string()
        });
        let dry = parse_batch_edit_item(&dry_item).expect("dry run parsed");
        assert!(dry.dry_run);
        assert!(!dry.can_atomic_undo(false));

        let hss_item = json!({
            "kind": "tool",
            "tool": "hss.patch",
            "status": "done",
            "durationMs": 32,
            "input": {
                "document": 4,
                "name": "Update neon glow style",
                "patch": { "blocks": [{ "id": "glow" }] }
            },
            "output": json!({
                "changed": true,
                "valid": true,
                "blockCount": 3,
                "compiledLines": 9
            }).to_string()
        });
        let hss = parse_batch_edit_item(&hss_item).expect("hss.patch parsed");
        assert_eq!(hss.mode, BatchEditMode::HssPatch);
        assert_eq!(hss.affected_lines, 9);
        assert_eq!(hss.block_count, Some(3));
        assert!(hss.script_preview.is_some());
        assert!(!hss.can_atomic_undo(false));
        assert!(!hss.not_applied());

        let rejected = parse_batch_edit_item(&json!({
            "kind": "tool",
            "tool": "hss_patch",
            "status": "done",
            "output": json!({ "changed": false, "applied": false, "valid": false }).to_string()
        }))
        .expect("rejected hss.patch parsed");
        assert!(rejected.not_applied());
    }

    #[test]
    fn reads_the_samples_a_document_script_writes() {
        let parse = |summary: Value, sample: Value| {
            parse_batch_edit_item(&json!({
                "kind": "tool",
                "tool": "document_script",
                "status": "done",
                "output": json!({
                    "dry_run": false,
                    "applied": true,
                    "changed": true,
                    "summary": summary,
                    "sample": sample
                }).to_string()
            }))
            .expect("document_script parsed")
        };

        let lines = parse(
            json!({ "updated": 2, "inserted": 1, "deleted": 1, "moved": 1, "styles": 0 }),
            json!([
                { "op": "set_line", "line": 101, "row": 14,
                  "before": { "text": "Old" }, "after": { "text": "New" } },
                { "op": "set_line", "line": 102, "row": 15,
                  "before": { "start": 0 }, "after": { "start": 120 } },
                { "op": "insert_line", "after": 102, "fields": { "text": "Added" } },
                { "op": "delete_line", "line": 103, "row": 16,
                  "before": { "start": 0, "end": 10, "style": "Default", "text": "Gone" } },
                { "op": "move_line", "line": 104, "row": 17, "before": null }
            ]),
        );
        assert_eq!(lines.affected_lines, 5);
        assert_eq!(
            lines.sample_rows,
            [
                json!({ "change": "edited", "before": "Old", "after": "New",
                        "row": 14, "line": 101, "fields": "" }),
                json!({ "change": "edited", "before": "", "after": "",
                        "row": 15, "line": 102, "fields": "start" }),
                json!({ "change": "inserted", "before": "", "after": "Added", "fields": "" }),
                json!({ "change": "deleted", "before": "Gone", "after": "",
                        "row": 16, "line": 103 }),
                json!({ "change": "moved", "before": "", "after": "", "row": 17, "line": 104 }),
            ]
        );

        let styles = parse(
            json!({ "updated": 0, "inserted": 0, "deleted": 0, "moved": 0,
                    "styles": 2, "info": 0, "totalEdits": 2 }),
            json!([
                { "op": "set_style", "name": "Sign", "fields": { "bold": true } },
                { "op": "delete_style", "name": "Old" }
            ]),
        );
        assert_eq!((styles.affected_lines, styles.affected_styles), (0, 2));
        assert_eq!(
            styles.sample_rows[0],
            json!({ "change": "other", "what": "set_style Sign" })
        );
    }
}
