use std::borrow::Cow;

use gpui::{
    AnyView, App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use hikari_shell::controls::{Button, ControlColours, rgba};
use hikari_shell::{
    LocaleDirectionExt as _, SettingsPageId, SettingsPageMeta, SettingsPageRegistration,
    SettingsPageState, SettingsSectionMeta,
};
use hikari_vcs::hosts::shared::AccountState;

use super::{Accounts, Site, accounts, connect_host, kind_name, sign_in_to, sign_out};
use crate::source_control::{direction, tr, tr_name};

pub const ACCOUNTS_PAGE: &str = "accounts";
/// After Automation and Plugins, before Shortcuts.
const ORDER: u16 = 1160;
const GAP: f32 = 8.0;

/// Settings › Accounts: the Git sites and the user's sign-in at each.
pub struct AccountsPageRegistration;

impl SettingsPageRegistration for AccountsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(ACCOUNTS_PAGE),
            title_ftl: Cow::Borrowed("source-control-accounts"),
            icon: Some(Cow::Borrowed("account")),
            order: ORDER,
            supports_project_tab: false,
            sections: vec![SettingsSectionMeta {
                id: Cow::Borrowed("accounts.sites"),
                title_ftl: Cow::Borrowed("source-control-accounts-sites"),
                literal_title: None,
                keywords_ftl: Some(Cow::Borrowed("source-control-accounts-keywords")),
                project: false,
                setting_ids: Vec::new(),
            }],
        }
    }

    fn build(&self, _: Entity<SettingsPageState>, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(AccountsPage::new).into()
    }
}

struct AccountsPage {
    accounts: Option<Entity<Accounts>>,
    _changed: Option<Subscription>,
}

impl AccountsPage {
    fn new(cx: &mut Context<Self>) -> Self {
        let accounts = accounts(cx);
        if let Some(accounts) = &accounts {
            accounts.update(cx, |it, cx| it.refresh(cx));
        }
        let changed = accounts
            .as_ref()
            .map(|it| cx.observe(it, |_, _, cx| cx.notify()));
        Self {
            accounts,
            _changed: changed,
        }
    }

    fn site(&self, index: usize, site: &Site, cx: &Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let host = site.instance.host.clone();
        let state = match &site.account {
            None => SharedString::default(),
            Some(AccountState::SignedOut) => tr(cx, "source-control-account-signed-out"),
            Some(AccountState::CannotRead(failure)) => failure.message.clone().into(),
            Some(AccountState::SignedIn {
                username,
                is_only_in_memory: false,
            }) => tr_name(cx, "source-control-account-signed-in", username),
            Some(AccountState::SignedIn { username, .. }) => {
                tr_name(cx, "source-control-account-until-closed", username)
            }
        };
        let is_signed_in = site.user().is_some();
        let instance = site.instance.clone();
        let sign_in = Button::new(("sign-in", index), tr(cx, "source-control-account-sign-in"))
            .on_click(move |_, window, cx| sign_in_to(instance.clone(), window, cx, |_, _| {}));
        let left = host.clone();
        let leave = Button::new(
            ("sign-out", index),
            tr(cx, "source-control-account-sign-out"),
        )
        .on_click(move |_, window, cx| sign_out(&left, window, cx));
        let remove = (!site.is_built_in()).then(|| {
            let accounts = self.accounts.clone();
            let host = host.clone();
            Button::new(("remove-site", index), tr(cx, "source-control-remove-host")).on_click(
                move |_, window, cx| {
                    sign_out(&host, window, cx);
                    if let Some(accounts) = &accounts {
                        accounts.update(cx, |it, cx| it.forget(&host, cx));
                    }
                },
            )
        });
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{host} · {}", kind_name(site.instance.kind))),
            )
            .child(div().text_color(rgba(c.muted)).child(state));
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(GAP))
            .p(px(GAP))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.raised))
            .child(name)
            .child(if is_signed_in { leave } else { sign_in })
            .children(remove)
    }
}

impl Render for AccountsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let sites = self
            .accounts
            .as_ref()
            .map(|it| it.read(cx).sites().to_vec());
        let sites = sites.unwrap_or_default();
        let rows: Vec<Div> = sites
            .iter()
            .enumerate()
            .map(|(index, site)| self.site(index, site, cx))
            .collect();
        let connect = Button::new("connect-host", tr(cx, "source-control-connect-another"))
            .on_click(|_, window, cx| connect_host(None, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .w_full()
            .text_color(rgba(c.text))
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "source-control-accounts-about")),
            )
            .children(rows)
            .child(div().flex().flex_row_for(direction(cx)).child(connect))
    }
}
