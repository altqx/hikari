use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ObjectFit, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Window, accesskit, canvas, div, img,
    prelude::FluentBuilder as _, px,
};
use hikari_accounts::AccountStatus;
use hikari_shell::widgets::icon;
use hikari_shell::{
    I18nHandle, LocaleDirectionExt as _, active_theme, colour_to_rgba, text_tooltip,
};
use hikari_theme::ThemeMetrics;

use crate::{
    AccountActionCallback, AccountController, account_controller, render_account_popover, tr,
};

const AVATAR_SIZE_PX: f32 = 22.0;
const BUTTON_HEIGHT_PX: f32 = 26.0;

/// Title-bar account button ("Sign in" / "Signing in…" / circular avatar) with anchored popover.
pub struct AccountTitleBarButton {
    controller: Option<Entity<AccountController>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    menu_open: bool,
    _subscription: Option<Subscription>,
}

impl AccountTitleBarButton {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let controller = account_controller(cx);
        let subscription = controller.as_ref().map(|entity| {
            cx.observe(entity, |this, entity, cx| {
                if matches!(entity.read(cx).status(), AccountStatus::SignedOut) {
                    this.menu_open = false;
                }
                cx.notify();
            })
        });
        Self {
            controller,
            bounds: Rc::new(Cell::new(Bounds::default())),
            menu_open: false,
            _subscription: subscription,
        }
    }

    pub fn is_menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_open {
            self.menu_open = false;
            cx.notify();
        }
    }

    fn toggle_or_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(controller) = self.controller.clone() else {
            return;
        };
        match controller.read(cx).status() {
            AccountStatus::SignedOut => {
                self.menu_open = false;
                controller.update(cx, |c, cx| c.start_sign_in(cx));
            }
            AccountStatus::SigningIn { .. } | AccountStatus::SignedIn(_) => {
                self.menu_open = !self.menu_open;
            }
        }
        cx.notify();
    }
}

impl Render for AccountTitleBarButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(controller) = self.controller.clone() else {
            return div().into_any_element();
        };
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let status = controller.read(cx).status().clone();
        let needs_attention = controller.read(cx).state().sync_status().needs_attention();
        let avatar_image = controller.update(cx, |c, cx| {
            c.avatar_image(AVATAR_SIZE_PX, window.scale_factor(), cx)
        });
        let open = self.menu_open;

        let bounds_slot = Rc::clone(&self.bounds);
        let record = canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset_0();

        let trigger = match &status {
            AccountStatus::SignedOut => {
                let label = tr(cx, "accounts-sign-in");
                let tip = tr(cx, "accounts-sign-in-tooltip");
                div()
                    .id("title-bar-account-button")
                    .role(accesskit::Role::Button)
                    .aria_label(tip.clone())
                    .relative()
                    .flex()
                    .flex_row_for(dir)
                    .flex_none()
                    .items_center()
                    .gap(px(5.0))
                    .h(px(BUTTON_HEIGHT_PX))
                    .px(px(8.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .children(icon(
                        "account",
                        14.0,
                        roles.text(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(div().whitespace_nowrap().child(label))
                    .child(record)
                    .tooltip(text_tooltip(tip.to_string()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_or_sign_in(cx)))
            }
            AccountStatus::SigningIn { .. } => {
                let label = tr(cx, "accounts-signing-in");
                div()
                    .id("title-bar-account-button")
                    .role(accesskit::Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(open)
                    .relative()
                    .flex()
                    .flex_row_for(dir)
                    .flex_none()
                    .items_center()
                    .gap(px(5.0))
                    .h(px(BUTTON_HEIGHT_PX))
                    .px(px(8.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .when(open, |d| d.bg(raised))
                    .hover(move |s| s.bg(raised))
                    .children(icon(
                        "account",
                        14.0,
                        roles.muted(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(label),
                    )
                    .child(record)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_or_sign_in(cx)))
            }
            AccountStatus::SignedIn(profile) => {
                let initials: SharedString = profile.initials().into();
                let tip: SharedString = format!("@{}", profile.github_login).into();
                let aria = tr(cx, "accounts-account-menu-label");
                let avatar_bg = colour_to_rgba(roles.accent());
                let avatar_fg = colour_to_rgba(roles.on_accent());
                let warn_col = colour_to_rgba(roles.warning());
                let bg_col = colour_to_rgba(roles.background());

                let avatar = if let Some(image) = avatar_image {
                    div()
                        .size(px(AVATAR_SIZE_PX))
                        .rounded_full()
                        .overflow_hidden()
                        .child(
                            img(image)
                                .size(px(AVATAR_SIZE_PX))
                                .rounded_full()
                                .object_fit(ObjectFit::Cover),
                        )
                } else {
                    div()
                        .size(px(AVATAR_SIZE_PX))
                        .rounded_full()
                        .bg(avatar_bg)
                        .text_color(avatar_fg)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(initials)
                };

                div()
                    .id("title-bar-account-button")
                    .role(accesskit::Role::Button)
                    .aria_label(aria)
                    .aria_expanded(open)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(BUTTON_HEIGHT_PX))
                    .rounded_full()
                    .cursor_pointer()
                    .when(open, |d| d.bg(raised))
                    .hover(move |s| s.bg(raised))
                    .child(avatar)
                    .when(needs_attention, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(1.0))
                                .right(px(1.0))
                                .size(px(7.0))
                                .rounded_full()
                                .bg(warn_col)
                                .border_1()
                                .border_color(bg_col),
                        )
                    })
                    .child(record)
                    .when(!open, |d| d.tooltip(text_tooltip(tip.to_string())))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_or_sign_in(cx)))
            }
        };

        let popover = if open {
            let entity = cx.entity().downgrade();
            let on_close: AccountActionCallback = Rc::new(move |_, cx| {
                let _ = entity.update(cx, |this, cx| this.close_menu(cx));
            });
            render_account_popover(controller, self.bounds.get(), on_close, window, cx)
        } else {
            None
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .child(trigger)
            .children(popover)
            .into_any_element()
    }
}
