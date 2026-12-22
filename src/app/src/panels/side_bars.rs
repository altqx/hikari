use gpui::App;
use hikari_dock::{SideBarFrameState, SideBarSlot};
use hikari_settings::{WindowId, ids as setting_ids};
use hikari_shell::SettingsHandle;
use hikari_workspace::side_bars::{
    AiSideBarEdge, SideBar, SideBars, ai_side_bar_edge, ai_side_bar_edge_name, parse_side_bars,
    side_bars_json,
};

use super::saved::{qt_panel_name, rust_panel_name};

pub(super) fn read(defaults: SideBarFrameState, cx: &App) -> SideBarFrameState {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
        return defaults;
    };
    let ai_on_start =
        ai_side_bar_edge(&settings.text(setting_ids::APPEARANCE_AI_SIDE_BAR, WindowId(0)))
            == AiSideBarEdge::Start;
    let saved = parse_side_bars(&settings.text(setting_ids::WORKSPACE_SIDE_BARS, WindowId(0)));
    from_qt(saved, ai_on_start, defaults)
}

pub(super) fn write(state: &SideBarFrameState, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let json = side_bars_json(&to_qt(state));
    let edge = ai_side_bar_edge_name(if state.ai_on_start {
        AiSideBarEdge::Start
    } else {
        AiSideBarEdge::End
    });
    let changed: Vec<(&str, &str)> = [
        (setting_ids::WORKSPACE_SIDE_BARS, json.as_str()),
        (setting_ids::APPEARANCE_AI_SIDE_BAR, edge),
    ]
    .into_iter()
    .filter(|(id, value)| settings.read(cx).text(id, WindowId(0)) != *value)
    .collect();
    if changed.is_empty() {
        return;
    }
    settings.update(cx, |settings, cx| {
        for (id, value) in changed {
            let _ = settings.set(id, value, cx);
        }
    });
}

fn from_qt(
    saved: Option<SideBars>,
    ai_on_start: bool,
    mut defaults: SideBarFrameState,
) -> SideBarFrameState {
    let Some(saved) = saved else {
        if !ai_on_start {
            defaults.swap();
        }
        return defaults;
    };
    let known: Vec<String> = defaults
        .left
        .panels
        .iter()
        .chain(&defaults.right.panels)
        .cloned()
        .collect();
    let in_saved = |panel: &str| {
        saved
            .first
            .panels
            .iter()
            .chain(&saved.second.panels)
            .any(|qt| rust_panel_name(qt) == panel)
    };
    let slot = |bar: &SideBar, default: &SideBarSlot| {
        let mut panels: Vec<String> = bar
            .panels
            .iter()
            .map(|qt| rust_panel_name(qt).to_owned())
            .filter(|panel| known.contains(panel))
            .collect();
        panels.extend(
            default
                .panels
                .iter()
                .filter(|panel| !in_saved(panel))
                .cloned(),
        );
        let shown = rust_panel_name(&bar.shown);
        let active = panels
            .iter()
            .find(|panel| panel.as_str() == shown)
            .or(panels.first())
            .cloned();
        SideBarSlot {
            open: !bar.hidden && !panels.is_empty(),
            panels,
            active,
            width: bar.width as f32,
        }
    };
    let ai = slot(&saved.first, &defaults.left);
    let tools = slot(&saved.second, &defaults.right);
    let (left, right) = if ai_on_start {
        (ai, tools)
    } else {
        (tools, ai)
    };
    SideBarFrameState {
        left,
        right,
        ai_on_start,
        rtl: defaults.rtl,
    }
}

fn to_qt(state: &SideBarFrameState) -> SideBars {
    let bar = |slot: &SideBarSlot| SideBar {
        panels: slot
            .panels
            .iter()
            .map(|panel| qt_panel_name(panel).to_owned())
            .collect(),
        shown: slot
            .active
            .as_deref()
            .map(qt_panel_name)
            .unwrap_or_default()
            .to_owned(),
        width: slot.width.round() as i32,
        hidden: !slot.open,
    };
    let (ai, tools) = if state.ai_on_start {
        (&state.left, &state.right)
    } else {
        (&state.right, &state.left)
    };
    SideBars {
        first: bar(ai),
        second: bar(tools),
    }
}

#[cfg(test)]
mod tests {
    use super::super::ids;
    use super::*;

    #[test]
    fn qt_final_side_bars_round_trip_with_new_panels_appended() {
        let defaults = SideBarFrameState::with_defaults(
            &ids::AI_SIDE_BAR,
            &[ids::EXPLORER, ids::SEARCH, ids::PLUGINS],
            1280.0,
        );
        let qtf = r#"{"first":{"panels":["Agent","Review"],"shown":"Agent","width":320,"hidden":true},"second":{"panels":["Explorer","Search","Gone"],"shown":"Search","width":300}}"#;
        let state = from_qt(parse_side_bars(qtf), true, defaults.clone());
        assert!(!state.left.open);
        assert_eq!(state.left.panels, [ids::AGENT, ids::REVIEW]);
        assert!(state.right.open);
        assert_eq!(state.right.width, 300.0);
        assert_eq!(state.right.active.as_deref(), Some(ids::SEARCH));
        assert_eq!(
            state.right.panels,
            [ids::EXPLORER, ids::SEARCH, ids::PLUGINS]
        );

        let written = to_qt(&state);
        assert_eq!(written.first.panels, ["Agent", "Review"]);
        assert_eq!(written.second.panels, ["Explorer", "Search", "Plugins"]);
        assert_eq!(written.second.shown, "Search");
        assert!(written.first.hidden);
        assert_eq!(
            parse_side_bars(&side_bars_json(&written)),
            Some(written.clone())
        );

        let ai_at_end = from_qt(Some(written), false, defaults);
        assert_eq!(ai_at_end.right.panels, [ids::AGENT, ids::REVIEW]);
        assert!(!ai_at_end.ai_on_start);
    }
}
