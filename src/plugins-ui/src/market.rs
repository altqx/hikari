use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;

use futures::channel::oneshot;
use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, Subscription};
use hikari_i18n::I18n;
use hikari_plugin_runtime::marketplace::{
    IndexRefusalKind, MarketIndex, load_highest_serial, save_highest_serial,
};
use hikari_plugin_runtime::net::HttpTransport;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    I18nHandle, MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, SettingsHandle,
};

use crate::installing::{installer, locale, review_listed_package, tell_not_installed, text};
use crate::manifest_text::say;
use crate::market_client::{IndexProblem, MarketClient, MediaKind};
use crate::marketplace::{MarketAction, MarketplaceController, ShownListing};
use crate::processes::on_plugins_changed;
use crate::wiring::{PLUGIN_API_VERSION, PluginsPanelRequest, ask, show_plugins_panel};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const MEDIA_AT_ONCE: usize = 6;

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
    let registry = &installer(cx)?.folders().registry;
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
            let _ = this.update(cx, Self::rebuild);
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
        self.rebuild(cx);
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
        let installed = installer(cx)
            .and_then(|installer| installer.registry().ok())
            .unwrap_or_default();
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

    /// Downloads the newest version of `id` that runs here, and asks before installing it.
    pub fn download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.downloading.is_some() {
            return;
        }
        let Some((listing, listed)) = self.controller.runnable(id) else {
            return tell_not_listed(id, cx);
        };
        let (listing, listed) = (listing.clone(), listed.clone());
        self.downloading = Some(id.to_owned());
        cx.notify();
        let client = self.client.clone();
        let wanted = listed.clone();
        let fetched = on_thread(move || client.package(&wanted));
        cx.spawn(async move |this, cx| {
            let files = fetched.await;
            let _ = this.update(cx, |this, cx| {
                this.downloading = None;
                cx.notify();
                if let Ok(files) = files {
                    review_listed_package(files, &listing, &listed, cx);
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
    let may_check = cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        let settings = settings.0.read(cx);
        settings.boolean(ids::PLUGINS_CHECK_UPDATES, WindowId(0))
    });
    if !may_check {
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
