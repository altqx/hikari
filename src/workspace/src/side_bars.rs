use std::fmt::Write as _;

use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};
use serde_json::Value;

pub const SIDE_BAR_MINIMUM_WIDTH: i32 = 240;
pub const SIDE_BAR_START_WIDTH: i32 = 320;
pub const SIDE_BAR_MAXIMUM_WIDTH: i32 = 2000;
pub const MIDDLE_WIDTH_BESIDE_BOTH_SIDE_BARS: i32 = 1500;
pub const BOTH_SIDE_BARS_WINDOW_WIDTH: i32 =
    2 * SIDE_BAR_START_WIDTH + MIDDLE_WIDTH_BESIDE_BOTH_SIDE_BARS;

const MAX_SIDE_BARS_JSON_BYTES: usize = 256 * 1024;
const MIDDLE_ONLY: [&str; 4] = ["Grid", "Video", "Audio", "Editor"];
const AI_PANELS: [&str; 2] = ["Agent", "Review"];

/// Identifies one of a shell window's two side bars (ADR 0032).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SideBarId {
    First,
    Second,
}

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

/// Context that decides the initial active panel of the tools side bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideBarStart {
    pub project: bool,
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

/// Returns the opposite logical edge.
pub const fn swapped(edge: AiSideBarEdge) -> AiSideBarEdge {
    match edge {
        AiSideBarEdge::Start => AiSideBarEdge::End,
        AiSideBarEdge::End => AiSideBarEdge::Start,
    }
}

/// Returns which side bar sits on the physical left edge for the given edge setting and text direction.
pub const fn side_bar_on_left(edge: AiSideBarEdge, right_to_left: bool) -> SideBarId {
    if matches!(edge, AiSideBarEdge::Start) != right_to_left {
        SideBarId::First
    } else {
        SideBarId::Second
    }
}

/// Maps a plugin manifest `area` (`"left"` / `"right"`) to a side bar, or `None` if it stays in the middle.
pub fn plugin_side_bar(area: &str, edge: AiSideBarEdge, right_to_left: bool) -> Option<SideBarId> {
    let left = side_bar_on_left(edge, right_to_left);
    match area {
        "left" => Some(left),
        "right" => Some(match left {
            SideBarId::First => SideBarId::Second,
            SideBarId::Second => SideBarId::First,
        }),
        _ => None,
    }
}

/// Returns the default side bar assignment for a new window.
pub fn default_side_bars(start: SideBarStart) -> SideBars {
    SideBars {
        first: SideBar {
            panels: vec!["Agent".into(), "Review".into()],
            shown: "Agent".into(),
            width: SIDE_BAR_START_WIDTH,
            hidden: false,
        },
        second: SideBar {
            panels: vec![
                "Explorer".into(),
                "Search".into(),
                "Timing".into(),
                "Postprocessor".into(),
                "History".into(),
                "Styles".into(),
                "QcNotes".into(),
                "Plugins".into(),
            ],
            shown: if start.project { "Explorer" } else { "Search" }.into(),
            width: SIDE_BAR_START_WIDTH,
            hidden: false,
        },
        offered_new_panels: false,
    }
}

/// Builds initial side bars from a legacy layout's right-of-grid panels and window width.
pub fn migrated_side_bars<S: AsRef<str>>(
    start: SideBarStart,
    window_width: i32,
    right_of_grid: &[S],
) -> SideBars {
    let mut bars = default_side_bars(start);
    bars.first.hidden = window_width < BOTH_SIDE_BARS_WINDOW_WIDTH;
    for panel in right_of_grid {
        let panel = panel.as_ref();
        if side_bar_may_hold(panel) && side_of(&bars, panel).is_none() {
            let target = if is_ai(panel) {
                &mut bars.first
            } else {
                &mut bars.second
            };
            target.panels.push(panel.to_string());
        }
    }
    bars
}

/// Returns whether a panel may be placed in a side bar (excludes empty ids and middle-only panels).
pub fn side_bar_may_hold(panel: &str) -> bool {
    !panel.is_empty() && !MIDDLE_ONLY.contains(&panel)
}

/// Returns which side bar currently holds `panel`, if either.
pub fn side_of(bars: &SideBars, panel: &str) -> Option<SideBarId> {
    if holds(&bars.first, panel) {
        Some(SideBarId::First)
    } else if holds(&bars.second, panel) {
        Some(SideBarId::Second)
    } else {
        None
    }
}

/// Moves `panel` into side bar `to` at `index` (clamped to end), making it shown and unhidden.
pub fn moved(mut bars: SideBars, panel: &str, to: SideBarId, index: usize) -> SideBars {
    if !side_bar_may_hold(panel) {
        return bars;
    }
    take(&mut bars.first, panel);
    take(&mut bars.second, panel);
    let target = bar_mut(&mut bars, to);
    let insert_at = index.min(target.panels.len());
    target.panels.insert(insert_at, panel.to_string());
    target.shown = panel.to_string();
    target.hidden = false;
    bars
}

/// Removes `panel` from whichever side bar holds it, selecting a neighbour if it was shown.
pub fn removed(mut bars: SideBars, panel: &str) -> SideBars {
    take(&mut bars.first, panel);
    take(&mut bars.second, panel);
    bars
}

/// Selects and unhides `panel` in its side bar; unchanged if `panel` is not in a side bar.
pub fn shown_panel(mut bars: SideBars, panel: &str) -> SideBars {
    let Some(side) = side_of(&bars, panel) else {
        return bars;
    };
    let target = bar_mut(&mut bars, side);
    target.shown = panel.to_string();
    target.hidden = false;
    bars
}

/// Handles a side-bar strip icon click: hides if already shown and visible, otherwise shows it.
pub fn icon_clicked(mut bars: SideBars, panel: &str) -> SideBars {
    let Some(side) = side_of(&bars, panel) else {
        return bars;
    };
    let target = bar_mut(&mut bars, side);
    if target.shown == panel && !target.hidden {
        target.hidden = true;
        bars
    } else {
        shown_panel(bars, panel)
    }
}

/// Toggles the hidden state of side bar `id`, keeping its shown panel and width.
pub fn toggled(mut bars: SideBars, id: SideBarId) -> SideBars {
    let target = bar_mut(&mut bars, id);
    target.hidden = !target.hidden;
    bars
}

/// Updates side bar `id`'s width, or hides it while preserving its previous width when below minimum.
pub fn widened(mut bars: SideBars, id: SideBarId, width: i32) -> SideBars {
    let target = bar_mut(&mut bars, id);
    if width < SIDE_BAR_MINIMUM_WIDTH {
        target.hidden = true;
    } else {
        target.width = clamped_width(i64::from(width));
    }
    bars
}

/// Filters `bar.panels` to those currently available according to `available`.
pub fn available_panels(bar: &SideBar, available: impl Fn(&str) -> bool) -> Vec<String> {
    bar.panels
        .iter()
        .filter(|panel| available(panel))
        .cloned()
        .collect()
}

/// Returns whether `bar` should be visible given panel availability (empty bars still show a placeholder).
pub fn side_bar_shows(bar: &SideBar, available: impl Fn(&str) -> bool) -> bool {
    !bar.hidden && (bar.panels.is_empty() || bar.panels.iter().any(|panel| available(panel)))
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

/// Reads and parses `workspace.sideBars` from `settings`, returning `None` when empty or malformed.
pub fn load_side_bars_from_settings<S: SettingsStorage>(
    settings: &Settings<S>,
) -> Option<SideBars> {
    let raw = settings.text(ids::WORKSPACE_SIDE_BARS);
    if raw.is_empty() {
        return None;
    }
    parse_side_bars(&raw)
}

/// Encodes `bars` as compact JSON and stores it in `workspace.sideBars`.
pub fn save_side_bars_to_settings<S: SettingsStorage>(settings: &mut Settings<S>, bars: &SideBars) {
    let _ = settings.set(ids::WORKSPACE_SIDE_BARS, side_bars_json(bars));
}

/// Reads and parses `workspace.sideBars` from `hub` for `window`, returning `None` when empty or malformed.
pub fn load_side_bars_from_hub(hub: &Hub, window: WindowId) -> Option<SideBars> {
    let raw = hub.text(ids::WORKSPACE_SIDE_BARS, window);
    if raw.is_empty() {
        return None;
    }
    parse_side_bars(&raw)
}

/// Encodes `bars` as compact JSON and stores it in `hub`'s `workspace.sideBars` setting.
pub fn save_side_bars_to_hub(hub: &mut Hub, bars: &SideBars) {
    let _ = hub.set(ids::WORKSPACE_SIDE_BARS, side_bars_json(bars));
}

fn bar_mut(bars: &mut SideBars, id: SideBarId) -> &mut SideBar {
    match id {
        SideBarId::First => &mut bars.first,
        SideBarId::Second => &mut bars.second,
    }
}

fn is_ai(panel: &str) -> bool {
    AI_PANELS.contains(&panel)
}

fn holds(bar: &SideBar, panel: &str) -> bool {
    bar.panels.iter().any(|p| p == panel)
}

fn take(bar: &mut SideBar, panel: &str) {
    let Some(index) = bar.panels.iter().position(|p| p == panel) else {
        return;
    };
    bar.panels.remove(index);
    if bar.shown != panel {
        return;
    }
    bar.shown = if bar.panels.is_empty() {
        String::new()
    } else {
        bar.panels[index.min(bar.panels.len() - 1)].clone()
    };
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
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{
        SideBar, SideBars, load_side_bars_from_hub, load_side_bars_from_settings,
        save_side_bars_to_hub, save_side_bars_to_settings,
    };

    #[test]
    fn side_bars_setting_roundtrips_and_rejects_malformed_json() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        assert_eq!(load_side_bars_from_settings(&settings), None);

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
        save_side_bars_to_settings(&mut settings, &bars);
        assert_eq!(load_side_bars_from_settings(&settings), Some(bars.clone()));

        settings
            .set(ids::WORKSPACE_SIDE_BARS, "{broken json")
            .unwrap();
        assert_eq!(load_side_bars_from_settings(&settings), None);

        let mut hub = Hub::new(Defaults::default());
        let w = WindowId(1);
        hub.open_window(w, None, false);
        save_side_bars_to_hub(&mut hub, &bars);
        assert_eq!(load_side_bars_from_hub(&hub, w), Some(bars));
    }
}
