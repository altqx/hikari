use gpui::{App, FocusHandle, Keystroke, Window};
use hikari_shell::controls::{focus_as_tab, mark_focused_as_tab};
use hikari_shell::focus::panel_cycle_direction;
use hikari_shell::{FullscreenTypesettingChrome, command_of_key};

/// The panes of full-screen typesetting that F6 and Shift+F6 go through.
#[derive(Clone)]
pub(super) struct TypesettingRegions {
    pub(super) top: FocusHandle,
    pub(super) inspector: FocusHandle,
    pub(super) line_box: FocusHandle,
    pub(super) status: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Region {
    Top,
    Rail,
    Picture,
    Inspector,
    LineBox,
    Status,
}

const ORDER: [Region; 6] = [
    Region::Top,
    Region::Rail,
    Region::Picture,
    Region::Inspector,
    Region::LineBox,
    Region::Status,
];

impl TypesettingRegions {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            top: cx.focus_handle(),
            inspector: cx.focus_handle(),
            line_box: cx.focus_handle(),
            status: cx.focus_handle(),
        }
    }

    /// F6 goes to the next pane, Shift+F6 to the one before and Escape back to the picture.
    pub(super) fn take_key(
        &self,
        keystroke: &Keystroke,
        chrome: &FullscreenTypesettingChrome,
        picture: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let focused = self.focused(chrome, window, cx);
        if keystroke.key == "escape" && focused != Region::Picture {
            window.focus(picture, cx);
            return true;
        }
        let Some(back) = panel_cycle_direction(keystroke) else {
            return false;
        };
        if command_of_key(keystroke, window, cx).is_some() {
            return false;
        }
        let at = ORDER.iter().position(|region| *region == focused);
        let step = if back { ORDER.len() - 1 } else { 1 };
        match ORDER[(at.unwrap_or(0) + step) % ORDER.len()] {
            Region::Picture => window.focus(picture, cx),
            Region::Rail => focus_as_tab(&chrome.rail_focus, window, cx),
            Region::LineBox => match (chrome.line_text_focus)(cx) {
                Some(text) => focus_as_tab(&text, window, cx),
                None => window.focus(&self.line_box, cx),
            },
            Region::Top => focus_first_control(&self.top, window, cx),
            Region::Inspector => focus_first_control(&self.inspector, window, cx),
            Region::Status => focus_first_control(&self.status, window, cx),
        }
        true
    }

    fn focused(&self, chrome: &FullscreenTypesettingChrome, window: &Window, cx: &App) -> Region {
        let panes = [
            (&self.top, Region::Top),
            (&chrome.rail_focus, Region::Rail),
            (&self.inspector, Region::Inspector),
            (&self.line_box, Region::LineBox),
            (&self.status, Region::Status),
        ];
        panes
            .into_iter()
            .find(|(pane, _)| pane.contains_focused(window, cx))
            .map_or(Region::Picture, |(_, region)| region)
    }
}

fn focus_first_control(pane: &FocusHandle, window: &mut Window, cx: &mut App) {
    window.focus(pane, cx);
    window.focus_next(cx);
    if pane.contains_focused(window, cx) {
        mark_focused_as_tab(window, cx);
    } else {
        window.focus(pane, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{
        AppContext as _, Context, EmptyView, IntoElement, Render, TestAppContext, div, prelude::*,
    };
    use hikari_shell::controls::Button;
    use hikari_shell::install_shell_globals;

    use super::*;

    struct Panes {
        regions: TypesettingRegions,
        chrome: FullscreenTypesettingChrome,
        picture: FocusHandle,
        control: FocusHandle,
    }

    impl Render for Panes {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let pane = |focus: &FocusHandle| div().track_focus(focus);
            let control = Button::new("control", "Control").track_focus(&self.control);
            div()
                .track_focus(&self.picture)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    this.regions
                        .take_key(key, &this.chrome, &this.picture, window, cx);
                }))
                .child(pane(&self.regions.top))
                .child(pane(&self.chrome.rail_focus))
                .child(pane(&self.regions.line_box))
                .child(pane(&self.regions.inspector).child(control))
                .child(pane(&self.regions.status))
        }
    }

    #[gpui::test]
    fn f6_goes_round_the_panes_and_escape_back_to_the_picture(cx: &mut TestAppContext) {
        cx.update(install_shell_globals);
        let (panes, cx) = cx.add_window_view(|_, cx| {
            let empty: gpui::AnyView = cx.new(|_| EmptyView).into();
            Panes {
                regions: TypesettingRegions::new(cx),
                chrome: FullscreenTypesettingChrome {
                    top: empty.clone(),
                    rail: empty.clone(),
                    rail_focus: cx.focus_handle(),
                    inspector: empty.clone(),
                    line_box: empty.clone(),
                    line_text_focus: Rc::new(|_| None),
                    status: empty,
                },
                picture: cx.focus_handle(),
                control: cx.focus_handle().tab_stop(true),
            }
        });
        let (regions, rail, picture, control) = panes.read_with(cx, |panes, _| {
            let rail = panes.chrome.rail_focus.clone();
            let regions = panes.regions.clone();
            (regions, rail, panes.picture.clone(), panes.control.clone())
        });
        cx.update(|window, cx| window.focus(&picture, cx));
        cx.run_until_parked();

        for next in [
            &control,
            &regions.line_box,
            &regions.status,
            &regions.top,
            &rail,
            &picture,
        ] {
            cx.simulate_keystrokes("f6");
            assert!(cx.update(|window, _| next.is_focused(window)));
        }
        cx.simulate_keystrokes("shift-f6");
        assert!(cx.update(|window, _| rail.is_focused(window)));
        cx.simulate_keystrokes("escape");
        assert!(cx.update(|window, _| picture.is_focused(window)));
    }
}
