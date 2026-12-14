use gpui::{App, Context, Entity, EventEmitter, Render, SharedString, Window, div, prelude::*, px};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

use crate::navigation::ReferenceNavigation;
use crate::panel::ReferenceAction;
use crate::tool_button::{TOOL_BUTTON_SIZE, icon_tool_button};

const SPACING: f32 = 4.0;
const SEGMENT_PADDING: f32 = 8.0;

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
}

impl EventEmitter<ReferenceAction> for ReferenceToolbar {}

impl ReferenceToolbar {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            state: ToolbarState::default(),
        }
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

    fn emitter(
        &self,
        action: ReferenceAction,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static + use<> {
        let this = cx.entity().downgrade();
        move |_, _, cx| {
            this.update(cx, |_, cx| cx.emit(action)).ok();
        }
    }

    fn segment(
        &self,
        id: &'static str,
        label_id: &str,
        linked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let selected = self.state.linked == linked;
        let label = self.text(label_id, cx);
        div()
            .id(id)
            .a11y_checkbox(label.clone(), selected)
            .h(px(TOOL_BUTTON_SIZE))
            .px(px(SEGMENT_PADDING))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(colour_to_rgba(if selected {
                roles.on_accent()
            } else {
                roles.text()
            }))
            .when(selected, |s| s.bg(colour_to_rgba(roles.accent())))
            .when(!selected, |s| {
                s.hover(|s| s.bg(colour_to_rgba(roles.raised())))
            })
            .on_click(self.emitter(ReferenceAction::SetLinked(linked), cx))
            .child(label)
    }
}

impl Render for ReferenceToolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let state = self.state;
        let status = state.status(cx, &self.i18n);
        let navigation = self.text("reference-reference-navigation", cx);
        let segments = div()
            .id("referenceNavigation")
            .aria_label(navigation)
            .flex()
            .flex_row()
            .flex_none()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .overflow_hidden()
            .child(self.segment("referenceIndependent", "reference-independent", false, cx))
            .child(self.segment("referenceLinked", "reference-linked", true, cx));
        let nearest = state.has_nearest.then(|| {
            icon_tool_button(
                "referenceNearest",
                "go-to-selection",
                self.text("reference-show-nearest-line", cx),
                None,
                true,
                self.emitter(ReferenceAction::ShowNearest, cx),
                cx,
            )
        });
        div()
            .id("referenceBar")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(SPACING))
            .min_w_0()
            .child(segments)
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
            .child(icon_tool_button(
                "referencePreviousMatch",
                "match-previous",
                self.text("reference-previous-match", cx),
                None,
                state.can_step_previous(),
                self.emitter(ReferenceAction::StepMatch(-1), cx),
                cx,
            ))
            .child(icon_tool_button(
                "referenceNextMatch",
                "match-next",
                self.text("reference-next-match", cx),
                None,
                state.can_step_next(),
                self.emitter(ReferenceAction::StepMatch(1), cx),
                cx,
            ))
    }
}
