use hikari_workspace::side_bars::{
    AiSideBarEdge, SIDE_BAR_MINIMUM_WIDTH, SIDE_BAR_START_WIDTH, SideBarId, SideBarStart,
    available_panels, default_side_bars, moved, removed, side_bar_on_left, side_bar_shows, side_of,
    swapped, toggled, widened,
};

fn panels(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

// parity: SideBars.DefaultsPutTheAiFirstAndTheToolsSecond
#[test]
fn defaults_put_the_ai_first_and_the_tools_second() {
    let bars = default_side_bars(SideBarStart { project: true });
    assert_eq!(bars.first.panels, panels(&["Agent", "Review"]));
    assert_eq!(bars.first.shown, "Agent");
    assert_eq!(
        bars.second.panels,
        panels(&[
            "Explorer",
            "Search",
            "Timing",
            "Postprocessor",
            "History",
            "Styles",
            "QcNotes",
            "Plugins",
        ])
    );
    assert_eq!(bars.second.shown, "Explorer");
    assert_eq!(bars.first.width, SIDE_BAR_START_WIDTH);
    assert!(!bars.first.hidden);
    assert!(!bars.second.hidden);
}

// parity: SideBars.WithoutAProjectTheToolsSideBarStartsOnFind
#[test]
fn without_a_project_the_tools_side_bar_starts_on_find() {
    assert_eq!(
        default_side_bars(SideBarStart { project: false })
            .second
            .shown,
        "Search"
    );
}

// parity: SideBars.MovingWithinASideBarReorders
#[test]
fn moving_within_a_side_bar_reorders() {
    let bars = default_side_bars(SideBarStart { project: true });
    let bars = moved(bars, "Styles", SideBarId::Second, 0);
    assert_eq!(
        bars.second.panels.first().map(String::as_str),
        Some("Styles")
    );
    assert_eq!(bars.second.panels.len(), 8);
}

// parity: SideBars.TakingOutTheLastPanelLeavesAnEmptySideBarShown
#[test]
fn taking_out_the_last_panel_leaves_an_empty_side_bar_shown() {
    let bars = default_side_bars(SideBarStart::default());
    let bars = removed(bars, "Agent");
    let bars = removed(bars, "Review");
    assert!(bars.first.panels.is_empty());
    assert_eq!(bars.first.shown, "");
    assert!(!bars.first.hidden);
    assert_eq!(side_of(&bars, "Agent"), None);
}

// parity: SideBars.ToggleKeepsThePanelAndTheWidth
#[test]
fn toggle_keeps_the_panel_and_the_width() {
    let bars = default_side_bars(SideBarStart::default());
    let bars = widened(bars, SideBarId::First, 400);
    let bars = toggled(bars, SideBarId::First);
    assert!(bars.first.hidden);
    let bars = toggled(bars, SideBarId::First);
    assert!(!bars.first.hidden);
    assert_eq!(bars.first.width, 400);
    assert_eq!(bars.first.shown, "Agent");
}

// parity: SideBars.DraggingUnderTheMinimumHidesAndKeepsTheLastWidth
#[test]
fn dragging_under_the_minimum_hides_and_keeps_the_last_width() {
    let bars = widened(
        default_side_bars(SideBarStart::default()),
        SideBarId::Second,
        360,
    );
    let bars = widened(bars, SideBarId::Second, SIDE_BAR_MINIMUM_WIDTH - 1);
    assert!(bars.second.hidden);
    assert_eq!(bars.second.width, 360);
    let bars = widened(bars, SideBarId::Second, SIDE_BAR_MINIMUM_WIDTH);
    assert_eq!(bars.second.width, SIDE_BAR_MINIMUM_WIDTH);
}

// parity: SideBars.AvailablePanelsLeaveOutTheAiWhileItIsOff
#[test]
fn available_panels_leave_out_the_ai_while_it_is_off() {
    let bars = default_side_bars(SideBarStart::default());
    let ai_off = |panel: &str| panel != "Agent" && panel != "Review";
    assert!(available_panels(&bars.first, ai_off).is_empty());
    assert!(!side_bar_shows(&bars.first, ai_off));
    assert!(side_bar_shows(&bars.second, ai_off));
    assert_eq!(bars.first.panels, panels(&["Agent", "Review"]));
}

// parity: SideBars.ThePhysicalLeftFollowsTheSettingAndTheDirection
#[test]
fn the_physical_left_follows_the_setting_and_the_direction() {
    assert_eq!(
        side_bar_on_left(AiSideBarEdge::Start, false),
        SideBarId::First
    );
    assert_eq!(
        side_bar_on_left(AiSideBarEdge::End, false),
        SideBarId::Second
    );
    assert_eq!(
        side_bar_on_left(AiSideBarEdge::Start, true),
        SideBarId::Second
    );
    assert_eq!(side_bar_on_left(AiSideBarEdge::End, true), SideBarId::First);
    assert_eq!(swapped(AiSideBarEdge::Start), AiSideBarEdge::End);
}
