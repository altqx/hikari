mod connect;
mod dialog;
mod page;

use gpui::{App, AppContext as _, Context, Entity, Global, Task, Window};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::SettingsHandle;
use hikari_vcs::VcsFailure;
use hikari_vcs::hosts::shared::{AccountState, Hosts};
use hikari_vcs::hosts::{HostInstance, HostKind};

use crate::source_control::show_failure;

pub use connect::connect_host;
use connect::edit_host;
pub use dialog::sign_in_to;
pub use page::{ACCOUNTS_PAGE, AccountsPageRegistration};

/// A site and what is known about the user's account there.
#[derive(Clone)]
pub struct Site {
    pub instance: HostInstance,
    /// `None` until the credential store was read.
    pub account: Option<AccountState>,
}

impl Site {
    pub fn user(&self) -> Option<&str> {
        match self.account.as_ref()? {
            AccountState::SignedIn { username, .. } => Some(username),
            _ => None,
        }
    }

    fn is_built_in(&self) -> bool {
        let mut built_in = HostInstance::built_in().into_iter();
        built_in.any(|known| known.host == self.instance.host)
    }
}

/// The user's accounts at the Git sites, shared by every window. It never holds a token.
pub struct Accounts {
    hosts: Hosts,
    sites: Vec<Site>,
    reading: Option<Task<()>>,
}

/// The app's [`Accounts`].
#[derive(Clone)]
pub struct AccountsHandle(pub Entity<Accounts>);

impl Global for AccountsHandle {}

impl Accounts {
    pub fn new(hosts: Hosts) -> Self {
        let mut this = Self {
            hosts,
            sites: Vec::new(),
            reading: None,
        };
        this.take_instances();
        this
    }

    pub fn hosts(&self) -> &Hosts {
        &self.hosts
    }

    pub fn sites(&self) -> &[Site] {
        &self.sites
    }

    pub fn site(&self, host: &str) -> Option<&Site> {
        self.sites.iter().find(|site| site.instance.host == host)
    }

    fn take_instances(&mut self) {
        let mut known = std::mem::take(&mut self.sites);
        let instances = self.hosts.instances().into_iter();
        self.sites = instances
            .map(|instance| {
                let same = known.iter().position(|site| site.instance == instance);
                same.map(|index| known.swap_remove(index)).unwrap_or(Site {
                    instance,
                    account: None,
                })
            })
            .collect();
    }

    /// Takes over the `hosts.instances` setting.
    pub fn read_saved(&mut self, saved: &[String], cx: &mut Context<Self>) {
        let saved = saved.iter();
        self.hosts
            .set_saved(saved.filter_map(|text| HostInstance::read_saved(text)));
        self.take_instances();
        cx.notify();
    }

    /// Reads the accounts from the credential store, which some systems ask the user about.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let hosts = self.hosts.clone();
        let instances: Vec<HostInstance> =
            self.sites.iter().map(|it| it.instance.clone()).collect();
        let reading = cx.background_spawn(async move {
            let read = |instance: HostInstance| {
                let account = Some(hosts.account(&instance));
                Site { instance, account }
            };
            instances.into_iter().map(read).collect::<Vec<Site>>()
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                for site in &mut this.sites {
                    let found = read.iter().find(|it| it.instance == site.instance);
                    if let Some(found) = found {
                        site.account.clone_from(&found.account);
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Reads the accounts if some site's was never read.
    pub fn read_new(&mut self, cx: &mut Context<Self>) {
        let is_new = self.sites.iter().any(|site| site.account.is_none());
        if is_new && self.reading.is_none() {
            self.refresh(cx);
        }
    }

    pub fn sign_out(&mut self, host: &str, cx: &mut Context<Self>) -> Task<Result<(), VcsFailure>> {
        let (hosts, host) = (self.hosts.clone(), host.to_owned());
        let leaving = cx.background_spawn(async move { hosts.sign_ins().sign_out(&host) });
        cx.spawn(async move |this, cx| {
            let left = leaving.await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
            left.map(|_| ())
        })
    }

    /// Saves `instance` in place of the site that it was `made_from`.
    fn save(&mut self, instance: &HostInstance, made_from: Option<&str>, cx: &mut Context<Self>) {
        let replaced = [
            Some(&*instance.host),
            made_from.filter(|it| *it != instance.host),
        ];
        let replaced: Vec<String> = replaced.into_iter().flatten().map(str::to_owned).collect();
        for host in &replaced {
            let before = self.site(host).map(|site| &site.instance);
            let loses_it = |before| *host != instance.host || !instance.keeps_sign_in_of(before);
            if before.is_some_and(loses_it) {
                self.sign_out(host, cx).detach();
            }
        }
        let mut saved = self.saved_except(&replaced);
        saved.push(instance.saved());
        write_saved(saved, cx);
    }

    fn forget(&self, host: &str, cx: &mut App) {
        write_saved(self.saved_except(&[host.to_owned()]), cx);
    }

    fn saved_except(&self, hosts: &[String]) -> Vec<String> {
        let saved = self.sites.iter().filter(|site| !site.is_built_in());
        let others = saved.filter(|site| !hosts.contains(&site.instance.host));
        others.map(|site| site.instance.saved()).collect()
    }
}

fn write_saved(saved: Vec<String>, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) {
        settings.update(cx, |settings, cx| {
            let _ = settings.set(ids::HOSTS_INSTANCES, SettingValue::List(saved), cx);
        });
    }
}

/// The `hosts.instances` setting. A project can't set it.
pub fn saved_instances(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|settings| {
            settings
                .0
                .read(cx)
                .list(ids::HOSTS_INSTANCES, WindowId::YOURS)
        })
        .unwrap_or_default()
}

pub(crate) fn accounts(cx: &App) -> Option<Entity<Accounts>> {
    cx.try_global::<AccountsHandle>().map(|it| it.0.clone())
}

pub(crate) fn kind_name(kind: HostKind) -> &'static str {
    match kind {
        HostKind::GitHub => "GitHub",
        HostKind::GitLab => "GitLab",
        HostKind::Forgejo => "Forgejo",
    }
}

fn sign_out(host: &str, window: &Window, cx: &mut App) {
    let Some(accounts) = accounts(cx) else {
        return;
    };
    let leaving = accounts.update(cx, |it, cx| it.sign_out(host, cx));
    window
        .spawn(cx, async move |cx| {
            if let Err(failure) = leaving.await {
                let title = "source-control-sign-out-failed";
                let _ = cx.update(|_, cx| show_failure(title, &failure, cx));
            }
        })
        .detach();
}
