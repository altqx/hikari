use gpui::{
    App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, accesskit, div, prelude::*, px, relative,
};
use hikari_theme::ThemeMetrics;

use crate::controls::{
    Button, ControlColours, ICON, ToolButton, popover_surface, rgba, theme_icon,
};
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::{I18nHandle, ToastHandle, program_direction};

const WIDTH: f32 = 340.0;

/// What a run in the background says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundRun {
    pub title: SharedString,
    pub doing: SharedString,
    /// 0 to 1; `None` while the run doesn't know how far it is.
    pub progress: Option<f32>,
    pub can_stop: bool,
}

/// The card among the notices for a run whose window is closed.
pub struct RunCard {
    id: &'static str,
    icon: &'static str,
    run: Option<BackgroundRun>,
    hidden: bool,
    stop: fn(&mut App),
    open: fn(&mut Window, &mut App),
}

impl RunCard {
    /// A card among the notices, the lowest `order` on top; [`Self::show`] makes it appear.
    pub fn pin(
        order: u32,
        id: &'static str,
        icon: &'static str,
        stop: fn(&mut App),
        open: fn(&mut Window, &mut App),
        cx: &mut App,
    ) -> Entity<Self> {
        let card = cx.new(|_| Self {
            id,
            icon,
            run: None,
            hidden: false,
            stop,
            open,
        });
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
            toasts.update(cx, |toasts, cx| {
                toasts.pin(order, card.clone(), Self::is_shown, cx);
            });
        }
        card
    }

    pub fn is_shown(&self) -> bool {
        self.run.is_some() && !self.hidden
    }

    /// Shows how `run` is going; `None` takes the card away.
    pub fn show(&mut self, run: Option<BackgroundRun>, cx: &mut Context<Self>) {
        if run.is_none() {
            self.hidden = false;
        }
        if self.run != run {
            self.run = run;
            cx.notify();
        }
    }
}

/// qt-final's `RunLine`: a full line for a run that doesn't know how far it is.
pub fn run_line(progress: Option<f32>, cx: &App) -> Div {
    let colours = ControlColours::active(cx);
    let shown = progress.map_or(1.0, |progress| progress.clamp(0.0, 1.0));
    let is_partial = shown > 0.0 && shown < 1.0;
    div()
        .w_full()
        .h(px(2.0))
        .flex()
        .flex_row()
        .when(colours.high_contrast && is_partial, |line| {
            line.gap(px(2.0))
        })
        .child(
            div()
                .flex_none()
                .h_full()
                .w(relative(shown))
                .bg(rgba(colours.accent)),
        )
        .child(div().flex_1().h_full().bg(rgba(colours.line)))
}

fn text(id: &str, cx: &App) -> SharedString {
    cx.try_global::<I18nHandle>().map_or_else(
        || id.to_owned().into(),
        |i18n| i18n.0.read(cx).get(id).into_owned().into(),
    )
}

impl Render for RunCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(run) = self.run.clone().filter(|_| !self.hidden) else {
            return div().into_any_element();
        };
        let colours = ControlColours::active(cx);
        let dir = program_direction(cx);
        let border = 1.0;
        let small = px(ThemeMetrics::SPACING[1]);
        let edge = px(ThemeMetrics::SPACING[2] - border);
        let (stop, open) = (self.stop, self.open);
        let row = || div().flex().flex_row_for(dir).items_center().gap(small);
        popover_surface(&colours)
            .id(self.id)
            .occlude()
            .role(accesskit::Role::Group)
            .aria_label(run.title.clone())
            .self_end()
            .w(px(WIDTH))
            .py(edge)
            .ps_for(dir, edge)
            .pe_for(dir, px(4.0 - border))
            .flex()
            .flex_col()
            .gap(small)
            .text_align_for(dir)
            .text_color(rgba(colours.text))
            .child(
                row()
                    .child(theme_icon(self.icon, ICON, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(run.title),
                    )
                    .child(
                        ToolButton::new("hide", "hide", text("export-hide", cx)).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.hidden = true;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .when(!run.doing.is_empty(), |card| {
                card.child(
                    div()
                        .pe_for(dir, small)
                        .truncate()
                        .text_color(rgba(colours.muted))
                        .child(run.doing),
                )
            })
            .child(div().pe_for(dir, small).child(run_line(run.progress, cx)))
            .child(
                row()
                    .child(div().flex_1())
                    .when(run.can_stop, |row| {
                        row.child(
                            Button::new("stop", text("export-stop", cx))
                                .flat()
                                .on_click(move |_, _, cx| stop(cx)),
                        )
                    })
                    .child(
                        Button::new("open", text("export-open", cx))
                            .flat()
                            .on_click(move |_, window, cx| open(window, cx)),
                    ),
            )
            .into_any_element()
    }
}
