use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_shell::widgets::icon;
use hikari_shell::{
    BarCommand, CommandRegistry, I18nHandle, InlineBarAction, LocaleDirectionExt as _,
    active_theme, check_box, colour_to_rgba, icon_text_button, push_button, type_role_size,
};
use hikari_theme::ThemeMetrics;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContinueShows {
    Crash,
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
    let roles = active_theme(cx).roles;
    let crash = card.shows == ContinueShows::Crash;
    let dir = cx.global::<I18nHandle>().0.read(cx).direction();
    let rtl = dir.is_rtl();
    let tint = if crash {
        roles.warning()
    } else {
        roles.accent()
    };
    let radius = px(ThemeMetrics::POPUP_RADIUS);
    let mut on_always = Some(on_always);
    let actions = card
        .actions
        .iter()
        .enumerate()
        .map(|(i, action)| match action {
            ContinueAction::Button(button) => {
                let id = ("home-continue-action", i);
                let element = match &button.icon_role {
                    Some(role) => icon_text_button(
                        id,
                        role,
                        button.label.clone(),
                        button.kind,
                        button.enabled,
                        window,
                        cx,
                    ),
                    None => push_button(id, button.label.clone(), button.kind, button.enabled, cx),
                };
                let command = button.command.clone();
                element
                    .when(button.enabled, |e| {
                        e.on_click(move |_, window, cx| dispatch(&command, window, cx))
                    })
                    .into_any_element()
            }
            ContinueAction::Always { label, command } => {
                let command = command.clone();
                let on_always = on_always.take();
                check_box("home-continue-always", label.clone(), always, true, cx)
                    .on_click(move |_, window, cx| {
                        let next = !always;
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
        .text_size(type_role_size(12.5))
        .text_color(colour_to_rgba(roles.muted()))
        .when(!crash, |d| d.truncate())
        .child(card.line.clone());
    div()
        .id("home-continue")
        .relative()
        .w_full()
        .flex_none()
        .p(px(12.0))
        .overflow_hidden()
        .rounded(radius)
        .bg(colour_to_rgba(roles.panel()))
        .border_1()
        .border_color(colour_to_rgba(if crash {
            roles.warning()
        } else {
            roles.line()
        }))
        .when(crash, |d| {
            d.child(
                div()
                    .absolute()
                    .when(rtl, |d| d.right_0())
                    .when(!rtl, |d| d.left_0())
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .rounded(radius)
                    .bg(colour_to_rgba(roles.warning())),
            )
        })
        .child(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(12.0))
                .w_full()
                .children(
                    icon(card.icon_role(), 22.0, tint, tint, window, cx)
                        .map(|img| div().flex_none().child(img)),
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
                                .text_size(type_role_size(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(card.title.clone()),
                        )
                        .child(line),
                )
                .children(actions),
        )
        .into_any_element()
}
