use gpui::App;
use hikari_dock::{SideBarFrameState, SideBarSlot};
use hikari_settings::{WindowId, ids as setting_ids};
use hikari_shell::{SettingsChanged, SettingsEntity, SettingsHandle};
use hikari_workspace::side_bars::{
    AiSideBarEdge, SideBar, SideBars, ai_side_bar_edge, ai_side_bar_edge_name, parse_side_bars,
    side_bars_json,
};

use super::saved::{qt_panel_name, rust_panel_name};
use super::{ids, panels_mut, registered, windows};

fn ai_on_start(settings: &SettingsEntity) -> bool {
    ai_side_bar_edge(&settings.text(setting_ids::APPEARANCE_AI_SIDE_BAR, WindowId(0)))
        == AiSideBarEdge::Start
}

/// Swaps the side bars when Settings puts the AI side bar on the other edge.
pub(super) fn follow_setting(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&settings, |settings, event: &SettingsChanged, cx| {
        if !event.full_reload
            && !event
                .changed_ids
                .contains(&setting_ids::APPEARANCE_AI_SIDE_BAR)
        {
            return;
        }
        let on_start = ai_on_start(settings.read(cx));
        let follow = move |state: &mut SideBarFrameState| {
            if state.ai_on_start != on_start {
                state.swap();
            }
        };
        for window in windows(cx) {
            let Some(panels) = panels_mut(window, cx) else {
                continue;
            };
            if let Some((_, before)) = &mut panels.before_node_effects {
                follow(before);
            }
            if let Some(saved) = &mut panels.saved_side_bars {
                follow(saved);
            }
            let dock = panels.dock.clone();
            if dock.read(cx).sidebars().ai_on_start != on_start {
                dock.update(cx, |dock, cx| {
                    let mut state = dock.sidebars().clone();
                    follow(&mut state);
                    dock.set_sidebars(state, cx);
                });
            }
        }
    })
    .detach();
}

/// `by_qt_final`: the side bars were saved by qt-final, which has neither a Source control nor
/// a Plugins panel.
pub(super) fn read(defaults: SideBarFrameState, by_qt_final: bool, cx: &App) -> SideBarFrameState {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
        return defaults;
    };
    let ai_on_start = ai_on_start(settings);
    let saved = parse_side_bars(&settings.text(setting_ids::WORKSPACE_SIDE_BARS, WindowId(0)));
    let known = |panel: &str| ids::side_bar_may_hold(panel) && registered(panel, cx);
    from_qt(saved, ai_on_start, defaults, by_qt_final, known)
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
    by_qt_final: bool,
    known: impl Fn(&str) -> bool,
) -> SideBarFrameState {
    let Some(saved) = saved else {
        if !ai_on_start {
            defaults.swap();
        }
        return defaults;
    };
    let saved_panels = saved.first.panels.iter().chain(&saved.second.panels);
    let lacks =
        |panel: &str| by_qt_final && !saved_panels.clone().any(|qt| rust_panel_name(qt) == panel);
    let new_panels = [ids::SOURCE_CONTROL, ids::PLUGINS].map(|panel| (panel, lacks(panel)));
    let slot = |bar: &SideBar, default: &SideBarSlot| {
        let mut panels: Vec<String> = bar
            .panels
            .iter()
            .map(|qt| rust_panel_name(qt).to_owned())
            .filter(|panel| known(panel))
            .collect();
        for (new, _) in new_panels.iter().filter(|(_, is_missing)| *is_missing) {
            if !default.panels.iter().any(|panel| panel == new) {
                continue;
            }
            let explorer = panels.iter().position(|panel| panel == ids::EXPLORER);
            let after_explorer = explorer.filter(|_| *new == ids::SOURCE_CONTROL);
            let at = after_explorer.map_or(panels.len(), |explorer| explorer + 1);
            panels.insert(at, (*new).to_owned());
        }
        let shown = rust_panel_name(&bar.shown);
        let active = panels
            .iter()
            .find(|panel| panel.as_str() == shown)
            .or(panels.first())
            .cloned();
        SideBarSlot {
            open: !bar.hidden && (bar.panels.is_empty() || !panels.is_empty()),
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
    use super::*;

    #[test]
    fn side_bars_come_back_as_saved_and_qt_finals_gain_the_new_panels() {
        let known = |panel: &str| panel != "Gone";
        let defaults = SideBarFrameState::with_defaults(
            &ids::AI_SIDE_BAR,
            &[
                ids::EXPLORER,
                ids::SOURCE_CONTROL,
                ids::SEARCH,
                ids::HISTORY,
                ids::PLUGINS,
            ],
            1280.0,
        );
        let qtf = r#"{"first":{"panels":["Agent","Review"],"shown":"Agent","width":320,"hidden":true},"second":{"panels":["Explorer","Log","Search","Gone"],"shown":"Search","width":300}}"#;
        let state = from_qt(parse_side_bars(qtf), true, defaults.clone(), true, known);
        assert!(!state.left.open);
        assert_eq!(state.left.panels, [ids::AGENT, ids::REVIEW]);
        assert!(state.right.open);
        assert_eq!(state.right.width, 300.0);
        assert_eq!(state.right.active.as_deref(), Some(ids::SEARCH));
        assert_eq!(
            state.right.panels,
            [
                ids::EXPLORER,
                ids::SOURCE_CONTROL,
                ids::LOG,
                ids::SEARCH,
                ids::PLUGINS
            ]
        );

        let written = to_qt(&state);
        assert_eq!(written.first.panels, ["Agent", "Review"]);
        assert_eq!(
            written.second.panels,
            ["Explorer", "SourceControl", "Log", "Search", "Plugins"]
        );
        assert_eq!(written.second.shown, "Search");
        assert!(written.first.hidden);
        assert_eq!(
            parse_side_bars(&side_bars_json(&written)),
            Some(written.clone())
        );

        let ours = r#"{"first":{"panels":["Agent"]},"second":{"panels":["Styles"]}}"#;
        let restored = from_qt(parse_side_bars(ours), true, defaults.clone(), false, known);
        assert_eq!(restored.left.panels, [ids::AGENT]);
        assert_eq!(restored.right.panels, [ids::STYLES]);

        let ai_at_end = from_qt(Some(written), false, defaults, true, known);
        assert_eq!(ai_at_end.right.panels, [ids::AGENT, ids::REVIEW]);
        assert_eq!(ai_at_end.left.panels, state.right.panels);
        assert!(!ai_at_end.ai_on_start);
    }
}
