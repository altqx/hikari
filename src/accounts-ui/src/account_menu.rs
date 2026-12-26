use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Entity, FontFeatures, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, accesskit, div, prelude::FluentBuilder as _, px,
};
use hikari_accounts::{AccountStatus, SyncBadgeStatus};
use hikari_shell::controls::{ControlColours, Popover, rgba};
use hikari_shell::widgets::icon;
use hikari_shell::{I18nHandle, LocaleDirectionExt as _, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

use crate::{
    AccountActionCallback, AccountController, open_manage_account, status_subtitle, tr, tr_args,
};

const MENU_MIN_WIDTH: f32 = 228.0;
const MENU_MAX_WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 28.0;

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// Renders the anchored account popover menu for signing-in or signed-in states (zero AI items).
pub fn render_account_popover(
    controller: Entity<AccountController>,
    anchor: Bounds<Pixels>,
    on_close: AccountActionCallback,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let status = controller.read(cx).status().clone();
    let dir = cx.global::<I18nHandle>().0.read(cx).direction();
    let title = tr(cx, "accounts-account-menu-label");

    let mut popover = Popover::new("account-title-bar-popover", Some(anchor), title)
        .padding(8.0)
        .on_keep({
            let on_close = Rc::clone(&on_close);
            move |window, cx| on_close(window, cx)
        })
        .on_revert({
            let on_close = Rc::clone(&on_close);
            move |window, cx| on_close(window, cx)
        });

    match status {
        AccountStatus::SignedOut => return None,
        AccountStatus::SigningIn { .. } => {
            let reopen = menu_row(
                "account-menu-open-browser",
                Some("open-link"),
                tr(cx, "accounts-open-browser-again"),
                None,
                dir,
                window,
                cx,
                {
                    let controller = controller.clone();
                    let on_close = Rc::clone(&on_close);
                    move |window, cx| {
                        if let Some(url) = controller.read(cx).authorize_url() {
                            cx.open_url(&url);
                        }
                        on_close(window, cx);
                    }
                },
            );
            let cancel = menu_row(
                "account-menu-cancel-sign-in",
                None,
                tr(cx, "accounts-cancel-sign-in"),
                None,
                dir,
                window,
                cx,
                move |window, cx| {
                    controller.update(cx, |c, cx| c.cancel_sign_in(cx));
                    on_close(window, cx);
                },
            );
            popover = popover.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(MENU_MIN_WIDTH))
                    .gap(px(2.0))
                    .child(reopen)
                    .child(cancel),
            );
        }
        AccountStatus::SignedIn(profile) => {
            let c = ControlColours::active(cx);
            let sync_status = controller.read(cx).state().sync_status();
            let cloud_usage = controller.read(cx).state().cloud_style_usage();
            let subtitle = status_subtitle(sync_status, cx);
            let handle_text: SharedString = format!("@{}", profile.github_login).into();
            let name_text: SharedString = profile.best_name().to_owned().into();
            let subtitle_colour = if sync_status == SyncBadgeStatus::Conflict
                || sync_status == SyncBadgeStatus::SessionExpired
            {
                rgba(active_theme(cx).roles.warning())
            } else {
                rgba(c.muted)
            };

            let header = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(2.0))
                .px(px(8.0))
                .py(px(6.0))
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(c.text))
                        .child(name_text),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(rgba(c.muted))
                        .child(handle_text),
                )
                .child(div().text_color(subtitle_colour).child(subtitle));

            let sync_row = menu_row(
                "account-menu-sync",
                Some("sync"),
                tr(cx, "accounts-menu-sync"),
                None,
                dir,
                window,
                cx,
                {
                    let controller = controller.clone();
                    let on_close = Rc::clone(&on_close);
                    move |window, cx| {
                        on_close(window, cx);
                        AccountController::trigger_sync(&controller, window, cx);
                    }
                },
            );

            let cloud_badge = cloud_usage.map(|(count, limit)| {
                tr_args(
                    cx,
                    "accounts-menu-cloud-styles-count",
                    [("count", count.into()), ("limit", limit.into())],
                )
            });
            let cloud_styles_row = menu_row(
                "account-menu-cloud-styles",
                Some("styles"),
                tr(cx, "accounts-menu-cloud-styles"),
                cloud_badge,
                dir,
                window,
                cx,
                {
                    let controller = controller.clone();
                    let on_close = Rc::clone(&on_close);
                    move |window, cx| {
                        on_close(window, cx);
                        AccountController::open_cloud_styles(&controller, window, cx);
                    }
                },
            );

            let manage_row = menu_row(
                "account-menu-manage",
                Some("account"),
                tr(cx, "accounts-menu-manage"),
                None,
                dir,
                window,
                cx,
                {
                    let on_close = Rc::clone(&on_close);
                    move |window, cx| {
                        on_close(window, cx);
                        open_manage_account(window, cx);
                    }
                },
            );

            let separator = div().h(px(1.0)).w_full().my(px(4.0)).bg(rgba(c.line));

            let sign_out_row = menu_row(
                "account-menu-sign-out",
                Some("exit"),
                tr(cx, "accounts-menu-sign-out"),
                None,
                dir,
                window,
                cx,
                move |window, cx| {
                    on_close(window, cx);
                    controller.update(cx, |c, cx| c.sign_out(cx));
                },
            );

            popover = popover.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(MENU_MIN_WIDTH))
                    .max_w(px(MENU_MAX_WIDTH))
                    .gap(px(2.0))
                    .child(header)
                    .child(div().h(px(1.0)).w_full().my(px(2.0)).bg(rgba(c.line)))
                    .child(sync_row)
                    .child(cloud_styles_row)
                    .child(manage_row)
                    .child(separator)
                    .child(sign_out_row),
            );
        }
    }

    Some(popover.into_any_element())
}

#[allow(clippy::too_many_arguments)]
fn menu_row(
    id: &'static str,
    icon_name: Option<&'static str>,
    label: SharedString,
    badge: Option<SharedString>,
    dir: hikari_shell::LayoutDirection,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let hover_bg = colour_to_rgba(roles.raised());
    let text_col = colour_to_rgba(roles.text());
    let muted_col = colour_to_rgba(roles.muted());

    div()
        .id(id)
        .role(accesskit::Role::MenuItem)
        .aria_label(label.clone())
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(8.0))
        .h(px(ROW_HEIGHT))
        .px(px(8.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .text_color(text_col)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .when_some(icon_name, |row, name| {
            row.children(icon(name, 14.0, roles.text(), roles.accent(), window, cx))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label),
        )
        .when_some(badge, |row, badge| {
            row.child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .font_features(tabular_figures())
                    .text_color(muted_col)
                    .child(badge),
            )
        })
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}
