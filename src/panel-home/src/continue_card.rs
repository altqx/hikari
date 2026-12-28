use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{CheckBox, over, with_opacity};
use hikari_shell::widgets::icon;
use hikari_shell::{
    BarCommand, CommandRegistry, I18nHandle, InlineBarAction, LocaleDirectionExt as _,
    active_theme, colour_to_rgba,
};
use hikari_theme::{TypeRole, UiFontStyled as _};

use crate::home_view::{CARD_INSET, CARD_RADIUS, TEXT, tabular_figures};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContinueShows {
    Crash,
    Copies,
    Ask,
    Project,
    Session,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContinueAction {
    Button(InlineBarAction),
    Always { label: String, command: BarCommand },
}

/// What qt-final's `HomeContinueCard` shows: a crash or restore offer, the project's last tabs,
/// or the last session.
#[derive(Clone, Debug, PartialEq)]
pub struct HomeContinue {
    pub shows: ContinueShows,
    pub title: String,
    pub line: String,
    pub actions: Vec<ContinueAction>,
}

impl HomeContinue {
    fn icon_role(&self) -> &'static str {
        match self.shows {
            ContinueShows::Crash => "notice-warning",
            ContinueShows::Copies => "autosave",
            ContinueShows::Project => "project",
            ContinueShows::Ask | ContinueShows::Session => "session-open",
        }
    }
}

fn dispatch(command: &BarCommand, window: &mut Window, cx: &mut App) {
    if let Err(err) = CommandRegistry::dispatch_global(&command.id, &command.args, Some(window), cx)
    {
        eprintln!("{}: {err}", command.id);
    }
}

pub(crate) fn render_continue_card(
    card: &HomeContinue,
    always: bool,
    on_always: impl Fn(bool, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let high_contrast = theme.theme_type.is_high_contrast();
    let crash = card.shows == ContinueShows::Crash;
    let explains = crash || card.shows == ContinueShows::Copies;
    let dir = cx.global::<I18nHandle>().0.read(cx).direction();
    let tint = if crash {
        roles.warning()
    } else {
        roles.accent()
    };
    let surface = over(
        theme.tint_fill(tint, if crash { 0.11 } else { 0.07 }),
        Some(roles.panel()),
    );
    let border = if high_contrast {
        tint
    } else {
        with_opacity(tint, if crash { 0.65 } else { 0.42 })
    };
    let badge_bg = over(theme.tint_fill(tint, 0.14), Some(roles.panel()));
    let radius = px(CARD_RADIUS);
    let mut on_always = Some(on_always);
    let actions = card
        .actions
        .iter()
        .enumerate()
        .map(|(i, action)| match action {
            ContinueAction::Button(action) => {
                let command = action.command.clone();
                action
                    .button(("home-continue-action", i))
                    .on_click(move |_, window, cx| dispatch(&command, window, cx))
                    .into_any_element()
            }
            ContinueAction::Always { label, command } => {
                let command = command.clone();
                let on_always = on_always.take();
                CheckBox::new("home-continue-always", label.clone())
                    .checked(always)
                    .on_toggle(move |next, window, cx| {
                        let mut args = command.args.clone();
                        if let Some(map) = args.as_object_mut() {
                            map.insert("on".into(), next.into());
                        } else {
                            args = serde_json::json!({ "on": next });
                        }
                        dispatch(&BarCommand::with_args(command.id.clone(), args), window, cx);
                        if let Some(on_always) = &on_always {
                            on_always(next, window, cx);
                        }
                    })
                    .into_any_element()
            }
        });
    let line = div()
        .w_full()
        .type_role(TEXT, cx)
        .font_features(tabular_figures())
        .text_color(colour_to_rgba(roles.muted()))
        .when(!explains, |d| d.truncate())
        .child(card.line.clone());
    let mut name = FluentArgs::new();
    name.set("arg1", card.title.clone());
    let name = cx
        .global::<I18nHandle>()
        .0
        .read(cx)
        .format("home-continue", &name);
    div()
        .id("home-continue")
        .role(accesskit::Role::Group)
        .aria_label(name)
        .relative()
        .w_full()
        .flex_none()
        .p(px(CARD_INSET))
        .overflow_hidden()
        .rounded(radius)
        .bg(colour_to_rgba(surface))
        .border_1()
        .border_color(colour_to_rgba(border))
        .child(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(12.0))
                .w_full()
                .children(
                    icon(card.icon_role(), 18.0, tint, tint, window, cx).map(|img| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(32.0))
                            .rounded(px(6.0))
                            .bg(colour_to_rgba(badge_bg))
                            .when(high_contrast, |d| {
                                d.border_1().border_color(colour_to_rgba(tint))
                            })
                            .child(img)
                    }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .type_role(TypeRole::BODY_STRONG, cx)
                                .text_color(colour_to_rgba(roles.text()))
                                .child(card.title.clone()),
                        )
                        .child(line),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(8.0))
                        .flex_none()
                        .children(actions),
                ),
        )
        .into_any_element()
}
