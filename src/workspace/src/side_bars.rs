use std::fmt::Write as _;

use serde_json::Value;

const SIDE_BAR_MINIMUM_WIDTH: i32 = 240;
const SIDE_BAR_START_WIDTH: i32 = 320;
const SIDE_BAR_MAXIMUM_WIDTH: i32 = 2000;
const MAX_SIDE_BARS_JSON_BYTES: usize = 256 * 1024;
const MIDDLE_ONLY: [&str; 4] = ["Grid", "Video", "Audio", "Editor"];

/// State of a single side bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideBar {
    pub panels: Vec<String>,
    pub shown: String,
    pub width: i32,
    pub hidden: bool,
}

impl Default for SideBar {
    fn default() -> Self {
        Self {
            panels: Vec::new(),
            shown: String::new(),
            width: SIDE_BAR_START_WIDTH,
            hidden: false,
        }
    }
}

/// State of both side bars in a shell window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideBars {
    pub first: SideBar,
    pub second: SideBar,
    /// Whether these side bars were offered the panels that came after qt-final.
    pub offered_new_panels: bool,
}

/// Logical edge of the first (AI) side bar in reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiSideBarEdge {
    Start,
    End,
}

/// Parses the `workspace.aiSideBarEdge` setting value; unknown values default to `Start`.
pub fn ai_side_bar_edge(name: &str) -> AiSideBarEdge {
    if name == "end" {
        AiSideBarEdge::End
    } else {
        AiSideBarEdge::Start
    }
}

/// Serialises an `AiSideBarEdge` to its setting string.
pub const fn ai_side_bar_edge_name(edge: AiSideBarEdge) -> &'static str {
    match edge {
        AiSideBarEdge::Start => "start",
        AiSideBarEdge::End => "end",
    }
}

fn side_bar_may_hold(panel: &str) -> bool {
    !panel.is_empty() && !MIDDLE_ONLY.contains(&panel)
}

/// Encodes `bars` as compact single-line JSON for session windows and `workspace.sideBars`.
pub fn side_bars_json(bars: &SideBars) -> String {
    let mut out = String::with_capacity(128);
    out.push_str("{\"first\":");
    append_bar_json(&mut out, &bars.first);
    out.push_str(",\"second\":");
    append_bar_json(&mut out, &bars.second);
    if bars.offered_new_panels {
        out.push_str(",\"offeredNewPanels\":true");
    }
    out.push('}');
    out
}

/// Parses compact side bars JSON, dropping disallowed or duplicate panels, clamping widths, and settling `shown`.
pub fn parse_side_bars(text: &str) -> Option<SideBars> {
    if text.len() > MAX_SIDE_BARS_JSON_BYTES {
        return None;
    }
    let parsed: Value = serde_json::from_str(text).ok()?;
    let root = parsed.as_object()?;
    let mut first = parse_bar(root.get("first"))?;
    let mut second = parse_bar(root.get("second"))?;
    second.panels.retain(|panel| !holds(&first, panel));
    settle_shown(&mut first);
    settle_shown(&mut second);
    let offered = root.get("offeredNewPanels").and_then(Value::as_bool);
    Some(SideBars {
        first,
        second,
        offered_new_panels: offered.unwrap_or(false),
    })
}

fn holds(bar: &SideBar, panel: &str) -> bool {
    bar.panels.iter().any(|p| p == panel)
}

fn clamped_width(width: i64) -> i32 {
    width.clamp(
        i64::from(SIDE_BAR_MINIMUM_WIDTH),
        i64::from(SIDE_BAR_MAXIMUM_WIDTH),
    ) as i32
}

fn append_bar_json(out: &mut String, bar: &SideBar) {
    out.push_str("{\"panels\":[");
    for (index, panel) in bar.panels.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_json_string(out, panel);
    }
    out.push(']');
    if !bar.shown.is_empty() {
        out.push_str(",\"shown\":");
        push_json_string(out, &bar.shown);
    }
    let _ = write!(out, ",\"width\":{}", bar.width);
    if bar.hidden {
        out.push_str(",\"hidden\":true");
    }
    out.push('}');
}

fn push_json_string(out: &mut String, value: &str) {
    if let Ok(encoded) = serde_json::to_string(value) {
        out.push_str(&encoded);
    } else {
        out.push_str("\"\"");
    }
}

fn parse_bar(value: Option<&Value>) -> Option<SideBar> {
    let mut bar = SideBar::default();
    let Some(value) = value else {
        return Some(bar);
    };
    let object = value.as_object()?;
    if let Some(panels) = object.get("panels") {
        let array = panels.as_array()?;
        for entry in array {
            let panel = entry.as_str()?;
            if side_bar_may_hold(panel) && !holds(&bar, panel) {
                bar.panels.push(panel.to_string());
            }
        }
    }
    if let Some(shown) = object.get("shown") {
        bar.shown = shown.as_str()?.to_string();
    }
    if let Some(width) = object.get("width") {
        bar.width = clamped_width(width.as_i64()?);
    }
    if let Some(hidden) = object.get("hidden") {
        bar.hidden = hidden.as_bool()?;
    }
    Some(bar)
}

fn settle_shown(bar: &mut SideBar) {
    if !holds(bar, &bar.shown) {
        bar.shown = bar.panels.first().cloned().unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::{SideBar, SideBars, parse_side_bars, side_bars_json};

    #[test]
    fn side_bars_json_roundtrips_and_malformed_json_is_refused() {
        let bars = SideBars {
            first: SideBar {
                panels: vec!["Agent".to_owned(), "Review".to_owned()],
                shown: "Review".to_owned(),
                width: 360,
                hidden: false,
            },
            second: SideBar {
                panels: vec!["Explorer".to_owned(), "Find".to_owned()],
                shown: "Explorer".to_owned(),
                width: 300,
                hidden: true,
            },
            offered_new_panels: true,
        };
        assert_eq!(parse_side_bars(&side_bars_json(&bars)), Some(bars));
        assert_eq!(parse_side_bars("{broken json"), None);
        assert_eq!(parse_side_bars(""), None);
    }
}
