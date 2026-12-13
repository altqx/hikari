use hikari_workspace::side_bars::{
    AiSideBarEdge, BOTH_SIDE_BARS_WINDOW_WIDTH, SIDE_BAR_MAXIMUM_WIDTH, SIDE_BAR_MINIMUM_WIDTH,
    SIDE_BAR_START_WIDTH, SideBar, SideBarId, SideBarStart, SideBars, ai_side_bar_edge,
    ai_side_bar_edge_name, available_panels, default_side_bars, icon_clicked, migrated_side_bars,
    moved, parse_side_bars, plugin_side_bar, removed, shown_panel, side_bar_may_hold,
    side_bar_on_left, side_bar_shows, side_bars_json, side_of, swapped, toggled, widened,
};

const EVERYTHING: [&str; 9] = [
    "Agent",
    "Review",
    "Explorer",
    "Search",
    "Timing",
    "Postprocessor",
    "History",
    "Styles",
    "QcNotes",
];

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

// parity: SideBars.AnyPanelGoesInEitherSideBar
#[test]
fn any_panel_goes_in_either_side_bar() {
    let bars = default_side_bars(SideBarStart { project: true });
    let bars = moved(bars, "Agent", SideBarId::Second, 1);
    assert_eq!(bars.first.panels, panels(&["Review"]));
    assert_eq!(
        bars.second.panels,
        panels(&[
            "Explorer",
            "Agent",
            "Search",
            "Timing",
            "Postprocessor",
            "History",
            "Styles",
            "QcNotes",
        ])
    );
    assert_eq!(bars.second.shown, "Agent");
    assert_eq!(bars.first.shown, "Review");
    assert_eq!(side_of(&bars, "Agent"), Some(SideBarId::Second));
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
    assert_eq!(bars.second.panels.len(), 7);
}

// parity: SideBars.AnIndexPastTheEndAppends
#[test]
fn an_index_past_the_end_appends() {
    let bars = moved(
        default_side_bars(SideBarStart::default()),
        "Search",
        SideBarId::First,
        99,
    );
    assert_eq!(bars.first.panels, panels(&["Agent", "Review", "Search"]));
}

// parity: SideBars.MovingAPanelInFromTheMiddleAddsIt
#[test]
fn moving_a_panel_in_from_the_middle_adds_it() {
    let bars = moved(
        default_side_bars(SideBarStart::default()),
        "Automation",
        SideBarId::First,
        99,
    );
    assert_eq!(
        bars.first.panels.last().map(String::as_str),
        Some("Automation")
    );
    assert_eq!(bars.first.shown, "Automation");
}

// parity: SideBars.MovingIntoAHiddenSideBarShowsIt
#[test]
fn moving_into_a_hidden_side_bar_shows_it() {
    let mut bars = default_side_bars(SideBarStart::default());
    bars.first.hidden = true;
    let bars = moved(bars, "Search", SideBarId::First, 0);
    assert!(!bars.first.hidden);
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

// parity: SideBars.TakingOutTheShownPanelShowsItsNeighbour
#[test]
fn taking_out_the_shown_panel_shows_its_neighbour() {
    let bars = default_side_bars(SideBarStart { project: true });
    let bars = shown_panel(bars, "Timing");
    let bars = removed(bars, "Timing");
    assert_eq!(bars.second.shown, "Postprocessor");
    let bars = shown_panel(bars, "QcNotes");
    let bars = removed(bars, "QcNotes");
    assert_eq!(bars.second.shown, "Styles");
}

// parity: SideBars.ClickingTheShownIconHidesTheSideBarAndAnotherShowsIt
#[test]
fn clicking_the_shown_icon_hides_the_side_bar_and_another_shows_it() {
    let bars = default_side_bars(SideBarStart { project: true });
    let bars = icon_clicked(bars, "Explorer");
    assert!(bars.second.hidden);
    assert_eq!(bars.second.shown, "Explorer");
    let bars = icon_clicked(bars, "Explorer");
    assert!(!bars.second.hidden);
    let bars = icon_clicked(bars, "Search");
    assert!(!bars.second.hidden);
    assert_eq!(bars.second.shown, "Search");
}

// parity: SideBars.ShowingAPanelInAHiddenSideBarShowsTheSideBar
#[test]
fn showing_a_panel_in_a_hidden_side_bar_shows_the_side_bar() {
    let mut bars = default_side_bars(SideBarStart::default());
    bars.second.hidden = true;
    let bars = shown_panel(bars, "Timing");
    assert!(!bars.second.hidden);
    assert_eq!(bars.second.shown, "Timing");
}

// parity: SideBars.ShowingAPanelNotInASideBarChangesNothing
#[test]
fn showing_a_panel_not_in_a_side_bar_changes_nothing() {
    let bars = default_side_bars(SideBarStart::default());
    assert_eq!(shown_panel(bars.clone(), "Grid"), bars);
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

// parity: SideBars.AnEmptySideBarStillShowsItsPlaceholder
#[test]
fn an_empty_side_bar_still_shows_its_placeholder() {
    let mut empty = SideBar::default();
    let all = |_: &str| true;
    assert!(side_bar_shows(&empty, all));
    empty.hidden = true;
    assert!(!side_bar_shows(&empty, all));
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

// parity: SideBars.TheEdgeSettingReadsItsTwoNames
#[test]
fn the_edge_setting_reads_its_two_names() {
    assert_eq!(ai_side_bar_edge("start"), AiSideBarEdge::Start);
    assert_eq!(ai_side_bar_edge("end"), AiSideBarEdge::End);
    assert_eq!(ai_side_bar_edge("sideways"), AiSideBarEdge::Start);
    assert_eq!(ai_side_bar_edge_name(AiSideBarEdge::End), "end");
}

// parity: SideBars.JsonRoundTrips
#[test]
fn json_round_trips() {
    let bars = moved(
        default_side_bars(SideBarStart { project: true }),
        "Agent",
        SideBarId::Second,
        2,
    );
    let bars = widened(bars, SideBarId::First, 288);
    let bars = toggled(bars, SideBarId::Second);
    let text = side_bars_json(&bars);
    assert!(!text.contains('\n'));
    assert_eq!(parse_side_bars(&text), Some(bars));
}

// parity: SideBars.JsonNamesItsFields
#[test]
fn json_names_its_fields() {
    let bars = SideBars {
        first: SideBar {
            panels: panels(&["Agent"]),
            shown: "Agent".into(),
            width: 320,
            hidden: false,
        },
        second: SideBar {
            panels: Vec::new(),
            shown: String::new(),
            width: 300,
            hidden: true,
        },
    };
    assert_eq!(
        side_bars_json(&bars),
        r#"{"first":{"panels":["Agent"],"shown":"Agent","width":320},"second":{"panels":[],"width":300,"hidden":true}}"#
    );
}

// parity: SideBars.BrokenJsonIsRefused
#[test]
fn broken_json_is_refused() {
    for text in [
        "",
        "[]",
        "{",
        r#"{"first":1}"#,
        r#"{"first":{"panels":"Agent"}}"#,
        r#"{"first":{"panels":[1]}}"#,
        r#"{"first":{"width":"wide"}}"#,
        r#"{"first":{"width":320.5}}"#,
        r#"{"first":{"hidden":1}}"#,
    ] {
        assert_eq!(parse_side_bars(text), None, "{text}");
    }
}

// parity: SideBars.ReadingDropsRepeatsAShownPanelThatIsNotThereAndClampsTheWidth
#[test]
fn reading_drops_repeats_a_shown_panel_that_is_not_there_and_clamps_the_width() {
    let bars = parse_side_bars(
        r#"{"first":{"panels":["Agent","Agent","Search"],"shown":"Grid","width":12},"second":{"panels":["Search","Styles"],"width":99999}}"#,
    )
    .expect("valid side bars JSON");
    assert_eq!(bars.first.panels, panels(&["Agent", "Search"]));
    assert_eq!(bars.first.shown, "Agent");
    assert_eq!(bars.first.width, SIDE_BAR_MINIMUM_WIDTH);
    assert_eq!(bars.second.panels, panels(&["Styles"]));
    assert_eq!(bars.second.width, SIDE_BAR_MAXIMUM_WIDTH);
}

// parity: SideBars.AMissingSideBarReadsEmpty
#[test]
fn a_missing_side_bar_reads_empty() {
    let bars = parse_side_bars(r#"{"first":{"panels":["Agent"],"shown":"Agent"}}"#)
        .expect("valid partial side bars JSON");
    assert!(bars.second.panels.is_empty());
    assert_eq!(bars.second.width, SIDE_BAR_START_WIDTH);
}

// parity: SideBars.MigrationMovesTheRightOfGridColumnInOnce
#[test]
fn migration_moves_the_right_of_grid_column_in_once() {
    let bars = migrated_side_bars(
        SideBarStart { project: false },
        BOTH_SIDE_BARS_WINDOW_WIDTH,
        &["Search", "Agent", "Automation", "Timing"],
    );
    assert_eq!(bars.first.panels, panels(&["Agent", "Review"]));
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
            "Automation",
        ])
    );
    assert_eq!(bars.second.shown, "Search");
}

// parity: SideBars.MigrationSendsPluginPanelsToTheTools
#[test]
fn migration_sends_plugin_panels_to_the_tools() {
    let bars = migrated_side_bars(
        SideBarStart::default(),
        BOTH_SIDE_BARS_WINDOW_WIDTH,
        &["plugin:karaoke/main"],
    );
    assert_eq!(
        bars.second.panels.last().map(String::as_str),
        Some("plugin:karaoke/main")
    );
}

// parity: SideBars.AFirstStartShowsBothSideBarsOnlyWhereTheMiddleKeepsItsRoom
#[test]
fn a_first_start_shows_both_side_bars_only_where_the_middle_keeps_its_room() {
    assert_eq!(BOTH_SIDE_BARS_WINDOW_WIDTH, 2140);
    let empty: [&str; 0] = [];
    let wide = migrated_side_bars(SideBarStart::default(), BOTH_SIDE_BARS_WINDOW_WIDTH, &empty);
    assert!(!wide.first.hidden);
    assert!(!wide.second.hidden);
    for width in [BOTH_SIDE_BARS_WINDOW_WIDTH - 1, 1920, 1280] {
        let narrow = migrated_side_bars(SideBarStart::default(), width, &empty);
        assert!(narrow.first.hidden, "{width}");
        assert!(!narrow.second.hidden, "{width}");
        assert_eq!(narrow.first.panels, wide.first.panels, "{width}");
    }
}

// parity: SideBars.MiddleOnlyPanelsNeverGoIn
#[test]
fn middle_only_panels_never_go_in() {
    let defaults = default_side_bars(SideBarStart::default());
    for panel in ["Grid", "Video", "Audio", "Editor"] {
        assert!(!side_bar_may_hold(panel), "{panel}");
        assert_eq!(
            moved(defaults.clone(), panel, SideBarId::First, 0),
            defaults,
            "{panel}"
        );
    }
    for panel in EVERYTHING {
        assert!(side_bar_may_hold(panel), "{panel}");
    }
    assert!(side_bar_may_hold("plugin:karaoke/main"));
}

// parity: SideBars.APluginAreaPicksItsFirstSideBar
#[test]
fn a_plugin_area_picks_its_first_side_bar() {
    assert_eq!(
        plugin_side_bar("left", AiSideBarEdge::Start, false),
        Some(SideBarId::First)
    );
    assert_eq!(
        plugin_side_bar("right", AiSideBarEdge::Start, false),
        Some(SideBarId::Second)
    );
    assert_eq!(
        plugin_side_bar("left", AiSideBarEdge::End, false),
        Some(SideBarId::Second)
    );
    assert_eq!(plugin_side_bar("bottom", AiSideBarEdge::Start, false), None);
}

#[test]
fn oversized_json_is_refused() {
    let huge = format!(r#"{{"first":{{"panels":["{}"]}}}}"#, "a".repeat(300 * 1024));
    assert_eq!(parse_side_bars(&huge), None);
}
