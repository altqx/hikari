use gpui::{App, Context, Entity, EventEmitter, Render, SharedString, Window, div, prelude::*, px};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{CONTROL_HEIGHT, Segment, SegmentedButtons, ToolButton};
use hikari_shell::{I18nEntity, MenuItem, active_theme, colour_to_rgba};
use serde_json::json;

use crate::navigation::ReferenceNavigation;
use crate::panel::ReferenceAction;

const SPACING: f32 = 4.0;

/// Runs the header button named by its argument, for the rows of [`ReferenceToolbar::hidden_buttons`].
pub const TOOLBAR_BUTTON_COMMAND: &str = "reference.toolbar_button";

const INDEPENDENT: &str = "independent";
const LINKED: &str = "linked";
const NEAREST: &str = "nearest";
const PREVIOUS: &str = "previous";
const NEXT: &str = "next";

/// The action of the header button `name`.
pub fn toolbar_button_action(name: &str) -> Option<ReferenceAction> {
    match name {
        INDEPENDENT => Some(ReferenceAction::SetLinked(false)),
        LINKED => Some(ReferenceAction::SetLinked(true)),
        NEAREST => Some(ReferenceAction::ShowNearest),
        PREVIOUS => Some(ReferenceAction::StepMatch(-1)),
        NEXT => Some(ReferenceAction::StepMatch(1)),
        _ => None,
    }
}

/// What the header row shows, read from [`ReferenceNavigation`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolbarState {
    pub linked: bool,
    pub no_match: bool,
    pub match_index: usize,
    pub match_count: usize,
    pub has_nearest: bool,
}

impl ToolbarState {
    pub fn of(navigation: &ReferenceNavigation) -> Self {
        let found = navigation.linked_match();
        Self {
            linked: navigation.linked(),
            no_match: found.no_match(),
            match_index: found.index(),
            match_count: found.count(),
            has_nearest: navigation.nearest_line().is_some(),
        }
    }

    pub fn can_step_previous(&self) -> bool {
        self.linked && self.match_index > 0
    }

    pub fn can_step_next(&self) -> bool {
        self.linked && self.match_index + 1 < self.match_count
    }

    /// qt-final's match status label: empty while independent or before any match is set.
    pub fn status(&self, cx: &App, i18n: &Entity<I18nEntity>) -> String {
        let i18n = i18n.read(cx);
        if !self.linked {
            String::new()
        } else if self.no_match {
            i18n.get("reference-no-matching-line").into_owned()
        } else if self.match_count > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", (self.match_index + 1) as i64);
            args.set("arg2", self.match_count as i64);
            i18n.format("reference-match-of", &args)
        } else {
            String::new()
        }
    }
}

/// The Reference header row: Independent/Linked, match status, nearest line, previous and next match.
pub struct ReferenceToolbar {
    i18n: Entity<I18nEntity>,
    state: ToolbarState,
    hidden: bool,
}

impl EventEmitter<ReferenceAction> for ReferenceToolbar {}

impl ReferenceToolbar {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            state: ToolbarState::default(),
            hidden: false,
        }
    }

    /// Hides the toolbar when the header has less than its least `room`; returns whether it shows.
    pub fn fit(&mut self, room: f32, window: &Window, cx: &App) -> bool {
        let buttons = if self.state.has_nearest { 3.0 } else { 2.0 };
        let least = self.segments(cx).least_width(window)
            + buttons * CONTROL_HEIGHT
            + (buttons + 1.0) * SPACING;
        self.hidden = room < least;
        !self.hidden
    }

    /// Panel menu rows for the buttons of a toolbar that doesn't fit, empty while it shows.
    pub fn hidden_buttons(&self, cx: &App) -> Vec<MenuItem> {
        if !self.hidden {
            return Vec::new();
        }
        let state = self.state;
        let row = |name: &str, label_id: &str| {
            MenuItem::literal(TOOLBAR_BUTTON_COMMAND, self.text(label_id, cx))
                .args(json!(name))
                .enabled(true)
        };
        let mut rows = vec![
            row(INDEPENDENT, "reference-independent").checked(!state.linked),
            row(LINKED, "reference-linked").checked(state.linked),
        ];
        if state.has_nearest {
            rows.push(row(NEAREST, "reference-show-nearest-line").icon("go-to-selection"));
        }
        rows.push(
            row(PREVIOUS, "reference-previous-match")
                .icon("match-previous")
                .enabled(state.can_step_previous()),
        );
        rows.push(
            row(NEXT, "reference-next-match")
                .icon("match-next")
                .enabled(state.can_step_next()),
        );
        rows.into_iter().map(MenuItem::from).collect()
    }

    fn segments(&self, cx: &App) -> SegmentedButtons {
        SegmentedButtons::new(
            "referenceNavigation",
            vec![
                Segment::new(self.text("reference-independent", cx))
                    .tip(self.text("reference-independent-navigation", cx)),
                Segment::new(self.text("reference-linked", cx))
                    .tip(self.text("reference-follow-the-editing-line", cx)),
            ],
            usize::from(self.state.linked),
        )
    }

    pub fn set_state(&mut self, state: ToolbarState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    fn text(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn tool(
        &self,
        id: &'static str,
        icon: &'static str,
        label_id: &str,
        action: ReferenceAction,
        cx: &Context<Self>,
    ) -> ToolButton {
        let this = cx.entity().downgrade();
        ToolButton::new(id, icon, self.text(label_id, cx)).on_click(move |_, _, cx| {
            this.update(cx, |_, cx| cx.emit(action)).ok();
        })
    }
}

impl Render for ReferenceToolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let state = self.state;
        let status = state.status(cx, &self.i18n);
        let this = cx.entity().downgrade();
        let segments = self.segments(cx).on_activate(move |index, _, cx| {
            this.update(cx, |_, cx| cx.emit(ReferenceAction::SetLinked(index == 1)))
                .ok();
        });
        let nearest = state.has_nearest.then(|| {
            self.tool(
                "referenceNearest",
                "go-to-selection",
                "reference-show-nearest-line",
                ReferenceAction::ShowNearest,
                cx,
            )
        });
        let previous = self
            .tool(
                "referencePreviousMatch",
                "match-previous",
                "reference-previous-match",
                ReferenceAction::StepMatch(-1),
                cx,
            )
            .disabled(!state.can_step_previous());
        let next = self
            .tool(
                "referenceNextMatch",
                "match-next",
                "reference-next-match",
                ReferenceAction::StepMatch(1),
                cx,
            )
            .disabled(!state.can_step_next());
        div()
            .id("referenceBar")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(SPACING))
            .min_w_0()
            .child(
                div()
                    .id("referenceNavigationGroup")
                    .flex_none()
                    .aria_label(self.text("reference-reference-navigation", cx))
                    .child(segments),
            )
            .child(
                div()
                    .id("referenceMatchStatus")
                    .a11y_static_text(SharedString::from(status.clone()))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(status),
            )
            .children(nearest)
            .child(previous)
            .child(next)
    }
}
