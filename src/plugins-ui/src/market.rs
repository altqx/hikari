use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, Subscription, Task};
use hikari_i18n::I18n;
use hikari_plugin_protocol::install_link_id;
use hikari_plugin_protocol::registry::{Registry, Source};
use hikari_plugin_runtime::installer::InstallReview;
use hikari_plugin_runtime::marketplace::{
    IndexRefusalKind, ListedVersion, Listing, MarketIndex, load_highest_serial, save_highest_serial,
};
use hikari_plugin_runtime::net::HttpTransport;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    AppLinkRouter, I18nHandle, MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity,
    SettingsChanged, SettingsHandle, ToastButton, ToastHandle, ToastLevel,
};

use crate::installing::{
    edit_installed, install_update, locale, no_user_folder, offer_download, plugin_installer,
    reload_plugin, tell_not_installed, text,
};
use crate::manifest_text::say;
use crate::market_client::{IndexProblem, MarketClient, MediaKind};
use crate::marketplace::{
    MarketAction, MarketplaceController, Offer, RevocationChange, ShownListing, UpdateStep,
    update_step,
};
use crate::processes::{on_plugins_changed, plugin_is_busy};
use crate::question::Origin;
use crate::wiring::{
    PLUGIN_API_VERSION, PluginsPanelRequest, ask, notice, plugin_name, show_plugins_panel, tr,
};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const PLUGIN_LINK_HOST: &str = "plugin";
const MEDIA_AT_ONCE: usize = 6;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MarketStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(String),
}

enum Media {
    Waiting,
    Missing,
    Loaded(Arc<RenderImage>),
}

/// The marketplace as the app has fetched it.
pub struct Marketplace {
    client: MarketClient,
    controller: MarketplaceController,
    status: MarketStatus,
    listings: Rc<Vec<ShownListing>>,
    categories: Rc<Vec<String>>,
    downloading: Option<String>,
    link: Option<String>,
    texts_asked_for: Option<i64>,
    media: HashMap<(String, MediaKind), Media>,
    media_queue: VecDeque<(String, MediaKind)>,
    media_fetching: usize,
    offers: BTreeMap<String, Offer>,
    updates: BTreeSet<String>,
    update_queue: VecDeque<String>,
    updating: Option<String>,
    tried: BTreeSet<(String, String)>,
    waiting_until_idle: BTreeMap<String, InstallReview>,
    daily: Option<Task<()>>,
    _watches: Vec<Subscription>,
}

#[derive(Clone)]
pub struct MarketplaceHandle(pub Entity<Marketplace>);

impl Global for MarketplaceHandle {}

fn on_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (done, ended) = oneshot::channel();
    thread::spawn(move || {
        let _ = done.send(work());
    });
    ended
}

fn serial_file(cx: &App) -> Option<PathBuf> {
    let installer = plugin_installer(cx)?;
    let registry = &installer.folders().registry;
    Some(registry.with_file_name("marketplace.json"))
}

fn fetch_index(
    client: &MarketClient,
    serial_file: Option<PathBuf>,
) -> Result<MarketIndex, IndexProblem> {
    let highest = serial_file.as_deref().map_or(0, load_highest_serial);
    let index = client.index(highest)?;
    if let Some(file) = serial_file.filter(|_| index.serial > highest) {
        save_highest_serial(&file, index.serial);
    }
    Ok(index)
}

fn index_problem_text(problem: &IndexProblem, i18n: &I18n) -> String {
    let refusal = match problem {
        IndexProblem::Unreachable(why) => {
            return say(i18n, "plugins-hikarisub-couldn-t-reach-the", &[why]);
        }
        IndexProblem::Refused(refusal) => refusal,
    };
    match refusal.kind {
        IndexRefusalKind::Signature => say(i18n, "plugins-the-marketplace-s-list-isn", &[]),
        IndexRefusalKind::OtherFile => {
            say(i18n, "plugins-the-marketplace-s-signature-belongs", &[])
        }
        IndexRefusalKind::Older => say(i18n, "plugins-the-marketplace-sent-an-older", &[]),
        IndexRefusalKind::Malformed => {
            let id = "plugins-couldn-t-read-the-marketplace";
            say(i18n, id, &[&refusal.detail])
        }
    }
}

fn installed_plugins(cx: &App) -> Registry {
    let mut installed = plugin_installer(cx)
        .and_then(|installer| installer.registry().ok())
        .unwrap_or_default();
    installed.retain(|_, plugin| plugin.source != Source::Dev);
    installed
}

pub(crate) fn setting(id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|settings| settings.0.read(cx).boolean(id, WindowId(0)))
}

fn tell_revoked(change: &RevocationChange, reason: &str, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) else {
        return;
    };
    let plugin = change.plugin_id.clone();
    let title = [("arg1", plugin_name(&plugin, cx))];
    let title = tr(cx, "plugins-turned-off-104fb34a", &title);
    let why = [
        ("arg1", change.version.clone()),
        ("arg2", reason.to_owned()),
    ];
    let why = tr(cx, "plugins-the-marketplace-revoked-version", &why);
    let show = Arc::new(move |cx: &mut App| {
        cx.set_global(PluginsPanelRequest::Installed(plugin.clone()));
        show_plugins_panel(cx);
    });
    let actions = vec![ToastButton::new("plugins-show", Some(show))];
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Warning, title, why, actions, cx);
    });
}

fn tell_not_listed(id: &str, cx: &mut App) {
    let why = text(cx, |i18n| {
        say(i18n, "plugins-isn-t-in-the-marketplace", &[id])
    });
    tell_not_installed(why, cx);
}

impl Marketplace {
    pub fn new(client: MarketClient, cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        let rebuild = move |cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let waiting: Vec<String> = this.waiting_until_idle.keys().cloned().collect();
                for plugin in waiting {
                    this.plugin_idle(&plugin, cx);
                }
                this.rebuild(cx);
                this.fetch_updates(false, cx);
            });
        };
        let mut watches: Vec<_> = on_plugins_changed(cx, rebuild).into_iter().collect();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) {
            watches.push(cx.observe(&i18n, |this, _, cx| {
                this.rebuild(cx);
                this.fetch_texts(cx);
            }));
        }
        Self {
            client,
            controller: MarketplaceController::new(PLUGIN_API_VERSION, APP_VERSION),
            status: MarketStatus::Idle,
            listings: Rc::default(),
            categories: Rc::default(),
            downloading: None,
            link: None,
            texts_asked_for: None,
            media: HashMap::new(),
            media_queue: VecDeque::new(),
            media_fetching: 0,
            offers: BTreeMap::new(),
            updates: BTreeSet::new(),
            update_queue: VecDeque::new(),
            updating: None,
            tried: BTreeSet::new(),
            waiting_until_idle: BTreeMap::new(),
            daily: None,
            _watches: watches,
        }
    }

    pub fn status(&self) -> &MarketStatus {
        &self.status
    }

    pub fn listings(&self) -> &Rc<Vec<ShownListing>> {
        &self.listings
    }

    pub fn categories(&self) -> &Rc<Vec<String>> {
        &self.categories
    }

    /// The plugin whose package is being downloaded.
    pub fn downloading(&self) -> Option<&str> {
        self.downloading.as_deref()
    }

    pub(crate) fn client(&self) -> MarketClient {
        self.client.clone()
    }

    pub(crate) fn index(&self) -> Option<&MarketIndex> {
        self.controller.index()
    }

    pub(crate) fn runnable(&self, id: &str) -> Option<(Listing, ListedVersion)> {
        self.controller
            .runnable(id)
            .map(|(listing, listed)| (listing.clone(), listed.clone()))
    }

    /// Fetches the index again. It never says which plugins are installed.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.status == MarketStatus::Loading {
            return;
        }
        self.status = MarketStatus::Loading;
        self.media
            .retain(|_, media| !matches!(media, Media::Missing));
        cx.notify();
        let client = self.client.clone();
        let serial_file = serial_file(cx);
        let fetched = on_thread(move || fetch_index(&client, serial_file));
        cx.spawn(async move |this, cx| {
            let index = fetched
                .await
                .unwrap_or_else(|err| Err(IndexProblem::Unreachable(err.to_string())));
            let _ = this.update(cx, |this, cx| this.take_index(index, cx));
        })
        .detach();
    }

    fn take_index(&mut self, index: Result<MarketIndex, IndexProblem>, cx: &mut Context<Self>) {
        let index = match index {
            Ok(index) => index,
            Err(problem) => {
                let why = text(cx, |i18n| index_problem_text(&problem, i18n)).unwrap_or_default();
                self.status = MarketStatus::Failed(why.clone());
                cx.notify();
                if self.link.take().is_some() {
                    tell_not_installed(Some(why), cx);
                }
                return;
            }
        };
        self.controller.set_index(index);
        self.status = MarketStatus::Ready;
        self.tried.clear();
        self.apply_revocations(cx);
        self.rebuild(cx);
        self.fetch_updates(false, cx);
        self.follow_link(cx);
        self.fetch_texts(cx);
    }

    fn fetch_texts(&mut self, cx: &mut Context<Self>) {
        let Some(serial) = self.controller.index().map(|index| index.serial) else {
            return;
        };
        let locale = locale(cx);
        if locale.is_empty() || locale == "en" || self.texts_asked_for == Some(serial) {
            return;
        }
        self.texts_asked_for = Some(serial);
        let client = self.client.clone();
        let fetched = on_thread(move || client.texts(serial));
        cx.spawn(async move |this, cx| {
            if let Ok(Some(texts)) = fetched.await {
                let _ = this.update(cx, |this, cx| {
                    this.controller.set_texts(serial, texts);
                    this.rebuild(cx);
                });
            }
        })
        .detach();
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.controller.set_update_switches(
            setting(ids::PLUGINS_CHECK_UPDATES, cx),
            setting(ids::PLUGINS_AUTO_UPDATE, cx),
        );
        let installed = installed_plugins(cx);
        self.offers = self.controller.offers(&installed);
        self.updates = self.controller.waiting_updates(&installed);
        let locale = locale(cx);
        let controller = &self.controller;
        let listings = text(cx, |i18n| {
            controller.shown_listings(&installed, &locale, i18n)
        });
        let listings = listings.unwrap_or_default();
        let categories: BTreeSet<&String> = listings
            .iter()
            .flat_map(|listing| &listing.categories)
            .collect();
        self.categories = Rc::new(categories.into_iter().cloned().collect());
        self.listings = Rc::new(listings);
        cx.notify();
    }

    /// What the marketplace has for the installed plugin `id`.
    pub fn offer(&self, id: &str) -> Offer {
        self.offers.get(id).cloned().unwrap_or_default()
    }

    /// How many updates wait for the user.
    pub fn updates(&self) -> usize {
        self.updates.len()
    }

    pub fn has_waiting_update(&self, id: &str) -> bool {
        self.updates.contains(id)
    }

    /// Checks for updates now and once a day, while the setting is on.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            let watch = cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                let changed = |id| event.full_reload || event.changed_ids.contains(&id);
                if changed(ids::PLUGINS_CHECK_UPDATES) {
                    this.schedule(cx);
                }
                if changed(ids::PLUGINS_CHECK_UPDATES) || changed(ids::PLUGINS_AUTO_UPDATE) {
                    this.rebuild(cx);
                    this.fetch_updates(false, cx);
                }
            });
            self._watches.push(watch);
        }
        self.schedule(cx);
        if self.daily.is_some() {
            self.refresh(cx);
        }
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        if !setting(ids::PLUGINS_CHECK_UPDATES, cx) {
            self.daily = None;
        } else if self.daily.is_none() {
            self.daily = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(DAY).await;
                    if this.update(cx, Self::refresh).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn apply_revocations(&mut self, cx: &mut Context<Self>) {
        let Some(installer) = plugin_installer(cx) else {
            return;
        };
        for change in self
            .controller
            .apply_revocations(&installer)
            .unwrap_or_default()
        {
            if let Some(problem) = &change.problem {
                let title = tr(cx, "plugins-plugin-not-changed", &[]);
                notice(&change.plugin_id, ToastLevel::Error, &title, problem, cx);
                continue;
            }
            reload_plugin(&change.plugin_id, cx);
            if let Some(reason) = &change.newly_revoked {
                tell_revoked(&change, reason, cx);
            }
        }
    }

    /// Installs every newer version signed with the installed key. One that asks for more waits for the user.
    pub fn update_all(&mut self, cx: &mut Context<Self>) {
        self.fetch_updates(true, cx);
    }

    fn fetch_updates(&mut self, by_user: bool, cx: &mut Context<Self>) {
        let installed = installed_plugins(cx);
        for (id, version) in self.controller.updates_to_fetch(&installed, by_user) {
            let under_way = self.update_queue.contains(&id)
                || self.waiting_until_idle.contains_key(&id)
                || self.updating.as_ref() == Some(&id);
            if !under_way && (by_user || self.tried.insert((id.clone(), version))) {
                self.update_queue.push_back(id);
            }
        }
        self.next_update(cx);
    }

    fn next_update(&mut self, cx: &mut Context<Self>) {
        if self.updating.is_some() {
            return;
        }
        let Some((listing, listed)) = std::iter::from_fn(|| self.update_queue.pop_front())
            .find_map(|id| self.controller.runnable(&id))
            .map(|(listing, listed)| (listing.clone(), listed.clone()))
        else {
            return;
        };
        let Some(installer) = plugin_installer(cx) else {
            return;
        };
        self.updating = Some(listing.id.clone());
        let version = listed.version.clone();
        let client = self.client.clone();
        let reviewed = on_thread(move || {
            let files = client.package(&listed).ok()?;
            installer
                .review_listed(files, &listing, &listed, false)
                .ok()
        });
        cx.spawn(async move |this, cx| {
            let reviewed = reviewed.await;
            let _ = this.update(cx, |this, cx| {
                this.updating = None;
                if let Ok(Some(review)) = reviewed {
                    this.take_update(review, version, cx);
                }
                this.next_update(cx);
            });
        })
        .detach();
    }

    fn take_update(&mut self, review: InstallReview, version: String, cx: &mut Context<Self>) {
        let Some(installer) = plugin_installer(cx) else {
            return;
        };
        let id = review.package.manifest.id.as_str();
        let current = installer.installed_manifest(id).ok();
        match update_step(&review, current.as_ref(), plugin_is_busy(id, cx)) {
            UpdateStep::Hold => {
                let _ = edit_installed(id, cx, |plugin| plugin.held = version);
            }
            UpdateStep::WaitUntilIdle => {
                self.waiting_until_idle.insert(id.to_owned(), review);
            }
            UpdateStep::Install => install_update(review, cx),
        }
    }

    fn plugin_idle(&mut self, plugin: &str, cx: &mut Context<Self>) {
        if !plugin_is_busy(plugin, cx)
            && let Some(review) = self.waiting_until_idle.remove(plugin)
        {
            install_update(review, cx);
        }
    }

    /// Downloads the newest version of `id` that runs here, and asks before installing it.
    pub fn download(&mut self, id: &str, cx: &mut Context<Self>) {
        let newest = self.controller.runnable(id);
        let newest = newest.map(|(listing, listed)| (listing.clone(), listed.clone()));
        self.fetch_offer(id, newest, false, cx);
    }

    /// [`download`](Self::download) for the version the marketplace names in place of a revoked one.
    pub fn download_last_good(&mut self, id: &str, cx: &mut Context<Self>) {
        let last_good = installed_plugins(cx)
            .remove(id)
            .and_then(|plugin| Some(plugin.revoked?.last_good));
        let listed = last_good
            .and_then(|version| self.controller.listed_version(id, &version))
            .map(|(listing, listed)| (listing.clone(), listed.clone()));
        self.fetch_offer(id, listed, true, cx);
    }

    fn fetch_offer(
        &mut self,
        id: &str,
        wanted: Option<(Listing, ListedVersion)>,
        allow_downgrade: bool,
        cx: &mut Context<Self>,
    ) {
        if self.downloading.is_some() {
            return;
        }
        let Some((listing, listed)) = wanted else {
            return tell_not_listed(id, cx);
        };
        let Some(installer) = plugin_installer(cx) else {
            return tell_not_installed(Some(no_user_folder(cx)), cx);
        };
        self.downloading = Some(id.to_owned());
        cx.notify();
        let client = self.client.clone();
        let origin = Origin::Marketplace {
            signed_by: listing.author_name.clone(),
            changelog: listed.changelog.clone(),
        };
        let reviewed = on_thread(move || {
            client
                .package(&listed)
                .map(|files| installer.review_listed(files, &listing, &listed, allow_downgrade))
        });
        cx.spawn(async move |this, cx| {
            let reviewed = reviewed.await;
            let _ = this.update(cx, |this, cx| {
                this.downloading = None;
                cx.notify();
                if let Ok(reviewed) = reviewed {
                    offer_download(reviewed, origin, cx);
                }
            });
        })
        .detach();
    }

    fn follow(&mut self, id: &str, cx: &mut Context<Self>) {
        self.link = Some(id.to_owned());
        self.refresh(cx);
    }

    fn follow_link(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.link.take() else {
            return;
        };
        let installed = self
            .listings
            .iter()
            .any(|listing| listing.id == id && listing.action == MarketAction::Installed);
        if !installed {
            self.download(&id, cx);
        }
    }

    /// The icon or screenshot at `url`, once it has arrived; asks for it the first time.
    pub fn media(
        &mut self,
        url: &str,
        kind: MediaKind,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        if url.is_empty() {
            return None;
        }
        let key = (url.to_owned(), kind);
        match self.media.get(&key) {
            Some(Media::Loaded(picture)) => return Some(picture.clone()),
            Some(Media::Waiting | Media::Missing) => return None,
            None => {}
        }
        self.media.insert(key.clone(), Media::Waiting);
        self.media_queue.push_back(key);
        self.fetch_media(cx);
        None
    }

    fn fetch_media(&mut self, cx: &mut Context<Self>) {
        while self.media_fetching < MEDIA_AT_ONCE
            && let Some((url, kind)) = self.media_queue.pop_front()
        {
            self.media_fetching += 1;
            let client = self.client.clone();
            let svg = cx.svg_renderer();
            let wanted = url.clone();
            let fetched = on_thread(move || client.media(&wanted, kind, &svg));
            cx.spawn(async move |this, cx| {
                let media = match fetched.await {
                    Ok(Some(picture)) => Media::Loaded(picture),
                    _ => Media::Missing,
                };
                let _ = this.update(cx, |this, cx| {
                    this.media_fetching -= 1;
                    this.media.insert((url, kind), media);
                    this.fetch_media(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

/// Offers HikariSub's marketplace, reached through `transport`, in the Plugins panel.
pub fn install_marketplace(transport: Arc<dyn HttpTransport>, cx: &mut App) {
    let client = MarketClient::hikarisub(transport, APP_VERSION);
    let market = cx.new(|cx| Marketplace::new(client, cx));
    cx.set_global(MarketplaceHandle(market));
    if cx.has_global::<AppLinkRouter>() {
        cx.global_mut::<AppLinkRouter>()
            .register_host(PLUGIN_LINK_HOST, |link, cx| {
                let Some(id) = install_link_id(&link.raw) else {
                    return false;
                };
                follow_install_link(&id, cx);
                true
            });
    }
}

/// Checks for updates from now on. For when the first window is up.
pub fn start_marketplace(cx: &mut App) {
    if let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) {
        market.update(cx, Marketplace::start);
    }
}

/// Installs the update that waited for `plugin` to finish what it was doing.
pub(crate) fn tell_plugin_idle(plugin: &str, cx: &mut App) {
    let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) else {
        return;
    };
    let plugin = plugin.to_owned();
    cx.defer(move |cx| market.update(cx, |market, cx| market.plugin_idle(&plugin, cx)));
}

fn ask_to_turn_on_updates(id: String, market: &Entity<Marketplace>, cx: &mut App) {
    let name = market
        .read(cx)
        .listings
        .iter()
        .find(|listing| listing.id == id)
        .map_or_else(|| id.clone(), |listing| listing.name.clone());
    let spec = text(cx, |i18n| MessageBoxSpec {
        title: say(i18n, "plugins-install-plugin", &[]),
        text: say(i18n, "plugins-can-t-be-installed-while", &[&name]),
        detail: Some(say(i18n, "plugins-the-link-came-from-the", &[])),
        severity: NoticeSeverity::Question,
        choices: vec![
            MessageChoice::new(
                "turnOn",
                say(i18n, "plugins-turn-on-plugin-updates", &[]),
                MessageChoiceRole::Accept,
                true,
            ),
            MessageChoice::new(
                "close",
                say(i18n, "plugins-close", &[]),
                MessageChoiceRole::Reject,
                false,
            ),
        ],
        ..Default::default()
    });
    let Some(spec) = spec else {
        return;
    };
    let answered = move |answer: &str, cx: &mut App| {
        if answer != "turnOn" {
            return;
        }
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
            return;
        };
        let turned_on = settings.update(cx, |settings, cx| {
            settings.set(ids::PLUGINS_CHECK_UPDATES, SettingValue::Bool(true), cx)
        });
        if turned_on.is_ok() {
            follow_install_link(&id, cx);
        }
    };
    ask(spec, Box::new(answered), cx);
}

/// Follows an install link to the plugin `id`: shows its listing, and offers to install it.
pub fn follow_install_link(id: &str, cx: &mut App) {
    let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) else {
        return;
    };
    if !setting(ids::PLUGINS_CHECK_UPDATES, cx) {
        return ask_to_turn_on_updates(id.to_owned(), &market, cx);
    }
    cx.set_global(PluginsPanelRequest::Market {
        search: String::new(),
        category: String::new(),
        listing: Some(id.to_owned()),
    });
    show_plugins_panel(cx);
    market.update(cx, |market, cx| market.follow(id, cx));
}
