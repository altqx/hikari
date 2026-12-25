use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use crate::banners::{self, BannerStrip};
use crate::lifecycle::{Wording, telemetry};
use crate::panels::{current_preset, current_saved_layout, edge_slot, is_locked, layout_rows};
use crate::quick_open::{QuickOpen, store_recent_commands};
use crate::translation_question::TranslationQuestion;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Bounds, Context, Entity, FocusHandle,
    Focusable as _, Image, ImageFormat, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowControlArea,
    accesskit, canvas, div, img, prelude::FluentBuilder as _, px,
};
use hikari_accounts_ui::{AccountHandle, AccountTitleBarButton};
use hikari_ai_ui::{AiReviewHub, ReviewHubChanged};
use hikari_dock::{CenterOverlay, DockWorkspace, set_tab_focus_marker};
use hikari_i18n::FluentArgs;
use hikari_panel_explorer::EXPLORER_PANEL_NAME;
use hikari_panel_home::{
    GettingStartedOutcome, GettingStartedSetup, HomeEvent, HomePageView, HomePluginsSummary,
    SAMPLE_FRAME_HEIGHT, SAMPLE_FRAME_WIDTH, open_getting_started, open_settings_import,
};
use hikari_panel_tabs::{DocumentTabBar, DocumentTabBarEvent};
use hikari_plugins_ui::{MarketplaceHandle, PluginRuntimeGlobal};
use hikari_settings::{OutputDeviceChoice, UserFolder, UserFolderEnv, WindowId, ids};
use hikari_shell::controls::mark_focused_as_tab;
use hikari_shell::menu_bar::{LiteralMenuItem, MenuItem};
use hikari_shell::widgets::icon;
use hikari_shell::window_frame::{FrameMode, current_desktop, granted_frame, resize_edges};
use hikari_shell::{
    CommandError, CommandRegistry, ContextMenuHost, ContextMenuSpec, I18nHandle, KeymapHandle,
    LAYOUT_PRESETS, LayoutDirection, LocaleDirectionExt as _, MenuBarEvent, MenuBarHost,
    SettingsHandle, TabId, ToastHandle, ToastLevel, ToolButtonState, VideoFullscreenControl,
    VideoFullscreenRequest, ViewTabId, WorkspaceChanged, WorkspaceHandle, active_theme,
    colour_to_rgba, command_window, icon_tool_button, keep_shell_keys_reachable, note_window_panel,
    panel_in, shell_window_handle, text_tooltip, type_role_size,
};
use hikari_spelling_ui::SpellingServiceHandle;
use hikari_theme::ThemeMetrics;
use serde_json::{Value, json};

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../../packaging/icons/dawn-peek/app.svg").to_vec(),
    ))
});
const SWITCHER_GAP: f32 = 8.0;
const TAB_GAP: f32 = 8.0;
const SIDE_BAR_TOOLS_GAP: f32 = 6.0;

fn draws_own_frame(window: &Window, cx: &App) -> bool {
    granted_frame(window, cx) == FrameMode::Custom
}

const HOME_STYLE_CATALOGUE: &str = "home.styleCatalogue";

fn open_setting(setting: &str, window: &mut Window, cx: &mut App) {
    let link = format!("hikarisub://settings/{setting}");
    if let Err(err) = CommandRegistry::dispatch_global(
        "GLOBAL_SETTINGS",
        &json!({ "link": link }),
        Some(window),
        cx,
    ) {
        eprintln!("GLOBAL_SETTINGS: {err}");
    }
}

/// The marketplace notifies its observers after every change to the installed plugins.
fn sync_home_plugins(home: &Entity<HomePageView>, cx: &mut App) {
    let Some(plugins) = cx.try_global::<PluginRuntimeGlobal>() else {
        return;
    };
    let market = cx.try_global::<MarketplaceHandle>();
    let updates = market.map_or(0, |market| market.0.read(cx).updates());
    let marketplace = market.is_some();
    let summary = plugins.with_state(|state| {
        let listed = state.listed_plugins();
        let mut asking = listed.values().filter(|plugin| !plugin.held.is_empty());
        HomePluginsSummary {
            marketplace,
            turned_on: listed
                .values()
                .filter(|plugin| plugin.is_switched_on())
                .map(|plugin| plugin.name.clone())
                .collect(),
            installed: listed.len(),
            updates,
            asking: asking.clone().count(),
            asking_plugin: asking.next().map(|plugin| plugin.id.clone()),
        }
    });
    home.update(cx, |home, cx| home.set_plugins(summary, cx));
}

/// Runs `act` with the chrome of the main window a command from `window` acts on, after the command.
fn with_chrome(
    window: Option<&Window>,
    cx: &mut App,
    act: impl FnOnce(&Entity<WindowChrome>, &mut Window, &mut App) + 'static,
) -> Result<(), CommandError> {
    let handle = command_window(window, cx)
        .and_then(|shell| shell_window_handle(shell, cx))
        .ok_or_else(|| CommandError::Execution("no main window".into()))?;
    cx.defer(move |cx| {
        handle
            .update(cx, |root, window, cx| {
                if let Ok(root) = root.downcast::<crate::ShellWindow>() {
                    let chrome = root.read(cx).chrome.clone();
                    act(&chrome, window, cx);
                }
            })
            .ok();
    });
    Ok(())
}

fn register_chrome_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_ADD_PAGE", |_, _, cx| {
            let ws = cx
                .try_global::<WorkspaceHandle>()
                .map(|h| h.0.clone())
                .ok_or_else(|| CommandError::Execution("no workspace".into()))?;
            let id = ws.update(cx, |ws, cx| ws.create_new(cx));
            Ok(json!({ "document": id.0 }))
        });
        for (command, prefix) in [("GLOBAL_QUICK_OPEN", ""), ("GLOBAL_COMMAND_PALETTE", ">")] {
            reg.register_handler(command, move |args, window, cx| {
                let typed = args.get("text").and_then(Value::as_str).unwrap_or_default();
                let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
                show_quick_open(prefix, typed, window, cx)?;
                Ok(Value::Null)
            });
        }
        reg.register_handler("GLOBAL_CLEAR_COMMAND_HISTORY", |_, _, cx| {
            store_recent_commands(Vec::new(), cx);
            Ok(Value::Null)
        });
        reg.register_handler(HOME_STYLE_CATALOGUE, |_, window, cx| {
            let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
            open_setting("new.styleCatalog", window, cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_MOVE_TAB_TO_WINDOW", |_, window, cx| {
            with_chrome(window.as_deref(), cx, |chrome, window, cx| {
                chrome.update(cx, |chrome, cx| chrome.open_move_tab_menu(window, cx));
            })?;
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_GETTING_STARTED", |_, window, cx| {
            let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
            show_getting_started(false, window, cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_IMPORT_LEGACY_SETTINGS", |args, window, cx| {
            let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
            let folder = UserFolder::current();
            let renderers = crate::sample_frame::SampleRenderers::discover().names();
            let roll_back = args["rollBack"] == true;
            let macros = Arc::new(hikari_automation_ui::imported_macro_problems(cx));
            open_settings_import(folder.root(), &renderers, macros, roll_back, window, cx);
            Ok(Value::Null)
        });
    });
    crate::tab_menu::register_tab_menu_commands(cx);
}

fn style_catalogue_item(cx: &App) -> MenuItem {
    let catalogue = cx
        .try_global::<SettingsHandle>()
        .map(|s| s.0.read(cx).text(ids::NEW_STYLE_CATALOG, WindowId::YOURS))
        .unwrap_or_default();
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let label = if catalogue.is_empty() {
        i18n.get("home-new-files-use-no-catalogue").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("arg1", catalogue);
        i18n.format("home-new-files-use", &args)
    };
    LiteralMenuItem::new(HOME_STYLE_CATALOGUE, label)
        .icon("styles")
        .enabled(true)
        .into()
}

pub fn mark_getting_started_on_first_start(cx: &mut App) {
    let settings = cx.global::<SettingsHandle>().0.clone();
    if !settings.read(cx).first_start() {
        return;
    }
    settings.update(cx, |s, cx| {
        let _ = s.set(
            ids::WORKSPACE_GETTING_STARTED,
            hikari_onboarding::GETTING_STARTED_DUE,
            cx,
        );
    });
}

fn getting_started_due(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        hikari_onboarding::is_getting_started_due_for_window(settings.0.read(cx).hub(), WindowId(0))
    })
}

/// Opens Getting started after the first frame when it is due: from the first start until it is answered.
pub fn open_getting_started_if_due(window: &mut Window, cx: &mut App) {
    if getting_started_due(cx) {
        show_getting_started(true, window, cx);
    }
}

fn show_getting_started(due: bool, window: &mut Window, cx: &mut App) {
    let open_anything_keys = cx
        .try_global::<KeymapHandle>()
        .and_then(|k| k.0.read(cx).display_shortcut_for("GLOBAL_QUICK_OPEN", None))
        .map(|keys| keys.replace('+', "-"))
        .unwrap_or_default();
    let samples = crate::sample_frame::SampleRenderers::discover();
    let renderers = samples.names();
    let (renderer_labels, sample_frames) = {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let labels = renderers
            .iter()
            .map(|name| {
                if hikari_video::selection::is_vsfilter_mod(name) {
                    let mut args = FluentArgs::new();
                    args.set("arg1", name.clone());
                    i18n.format("options-renderer-slow-only-for-vsfiltermod", &args)
                } else {
                    name.clone()
                }
            })
            .collect::<Vec<_>>();
        let frames = samples.frames(
            &i18n.get("getting-started-i-said-i-d-be"),
            SAMPLE_FRAME_WIDTH as u32,
            SAMPLE_FRAME_HEIGHT as u32,
        );
        (labels, frames)
    };
    let setup = GettingStartedSetup {
        due,
        desktop: current_desktop(),
        output_devices: vec![OutputDeviceChoice::default()],
        dictionaries: setup_dictionaries(cx),
        renderers,
        renderer_labels,
        macro_problem: Arc::new(hikari_automation_ui::imported_macro_problems(cx)),
        open_anything_keys,
        sample_frames,
        sample_spelling: crate::sample_frame::sample_spelling(crate::dictionary_folders(Some(
            UserFolder::locate(&UserFolderEnv::current()).root(),
        ))),
    };
    open_getting_started(setup, after_getting_started, window, cx);
}

fn setup_dictionaries(cx: &App) -> Vec<(String, String)> {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    cx.try_global::<SpellingServiceHandle>()
        .map(|spelling| spelling.0.read(cx).dictionary_choices(i18n.runtime()))
        .unwrap_or_default()
}

fn after_getting_started(outcome: GettingStartedOutcome, window: &mut Window, cx: &mut App) {
    match outcome {
        GettingStartedOutcome::Finished {
            layout,
            ai_on,
            setting_shown,
            pages_changed,
        } => {
            telemetry::with_analytics(cx, |a| {
                a.getting_started_finished(&pages_changed.into_iter().collect::<Vec<_>>());
            });
            let preset = if layout == "fullScreen" {
                if let Some(shell) = command_window(Some(window), cx) {
                    crate::video_open::full_screen_on_first_video(shell, cx);
                }
                "Typesetting"
            } else {
                layout
            };
            if let Some((_, command, _)) = LAYOUT_PRESETS
                .iter()
                .find(|(name, _, _)| !preset.is_empty() && *name == preset)
            {
                dispatch(command, window, cx);
            }
            if ai_on {
                dispatch("GLOBAL_SHOW_AI_AGENT", window, cx);
            }
            if let Some(setting) = setting_shown {
                open_setting(&setting, window, cx);
            }
        }
        GettingStartedOutcome::Skipped { due } => {
            telemetry::with_analytics(cx, |a| a.getting_started_skipped());
            if !due {
                return;
            }
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let title = i18n
                .get("getting-started-default-settings-in-use")
                .into_owned();
            let text = i18n
                .get("getting-started-help-getting-started-opens-the")
                .into_owned();
            if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
                toasts.update(cx, |t, cx| t.push_notice(ToastLevel::Info, title, text, cx));
            }
        }
    }
}

/// `HIKARI_PSEUDOLOCALE=accents|rtl` from docs/localisation.md.
fn apply_pseudolocale(cx: &mut App) {
    let pseudo = std::env::var("HIKARI_PSEUDOLOCALE")
        .map(|name| hikari_i18n::Pseudo::from_name(&name))
        .unwrap_or_default();
    if pseudo == hikari_i18n::Pseudo::None {
        return;
    }
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
        i18n.update(cx, |i18n, cx| i18n.set_pseudo(pseudo, cx));
    }
}

fn text_direction(cx: &App) -> LayoutDirection {
    cx.global::<I18nHandle>().0.read(cx).direction()
}

fn dispatch(command: &str, window: &mut Window, cx: &mut App) {
    if let Err(err) = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx) {
        eprintln!("{command}: {err}");
    }
}

const NODE_EFFECTS: &str = "GLOBAL_NODE_EFFECTS";
const LEFT_SIDE_BAR: &str = "GLOBAL_TOGGLE_LEFT_SIDE_BAR";
const RIGHT_SIDE_BAR: &str = "GLOBAL_TOGGLE_RIGHT_SIDE_BAR";

/// A title-row control the menu bar's keyboard mode steps through after the menu titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleStop {
    Switcher,
    Tool(&'static str),
}

/// Qt's `MainTitleBar`, plus the Home page over the dock while no document is open.
pub struct WindowChrome {
    shell: WindowId,
    dock: Entity<DockWorkspace>,
    menu_bar: Entity<MenuBarHost>,
    context_menu: Entity<ContextMenuHost>,
    tabs: Entity<DocumentTabBar>,
    account_button: Entity<AccountTitleBarButton>,
    quick_open: Entity<QuickOpen>,
    home_view: Entity<HomePageView>,
    strip: Entity<BannerStrip>,
    center: Option<Center>,
    custom: bool,
    switcher_bounds: Rc<Cell<Bounds<Pixels>>>,
    translation_question: Entity<TranslationQuestion>,
    lead_bounds: Rc<Cell<Bounds<Pixels>>>,
    tail_bounds: Rc<Cell<Bounds<Pixels>>>,
    title_stops: Vec<TitleStop>,
    fallback_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// What fills the window between its side bars.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Center {
    Documents,
    Home,
    View(ViewTabId),
}

impl Center {
    fn now(shell: WindowId, cx: &App) -> Self {
        let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx)) else {
            return Self::Home;
        };
        match ws.current_tab(shell) {
            Some(TabId::View(id)) => Self::View(id),
            _ if ws.tabs_in(shell).next().is_none() => Self::Home,
            _ => Self::Documents,
        }
    }
}

impl WindowChrome {
    pub fn new(
        shell: WindowId,
        dock: Entity<DockWorkspace>,
        menu_bar: Entity<MenuBarHost>,
        context_menu: Entity<ContextMenuHost>,
        version: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        register_chrome_commands(cx);
        apply_pseudolocale(cx);
        banners::install(cx);
        crate::file_bars::install(cx);
        set_tab_focus_marker(mark_focused_as_tab, cx);
        let strip = cx.new(BannerStrip::new);
        let tabs = cx.new(|cx| DocumentTabBar::new(shell, cx));
        let account_button = cx.new(AccountTitleBarButton::new);
        let home =
            cx.new(|cx| HomePageView::new(version, hikari_os_hooks::is_remote_drive, window, cx));
        let quick_open = cx.new(|cx| QuickOpen::new(window, cx));
        note_window_panel(&quick_open, window, cx);
        let mut subscriptions = vec![
            cx.subscribe(&tabs, move |this, _, event, cx| match event {
                DocumentTabBarEvent::CloseRequested(tab) => {
                    crate::tab_menu::close_tabs(vec![*tab], Wording::Tab, cx);
                }
                DocumentTabBarEvent::DroppedOutside { tab, position } => {
                    if let Some(source) = shell_window_handle(shell, cx) {
                        crate::tab_moves::drop_tab(*tab, source, *position, cx);
                    }
                }
                DocumentTabBarEvent::MenuRequested {
                    tab,
                    first_visible,
                    position,
                } => {
                    let items = crate::tab_menu::tab_menu_items(shell, *tab, *first_visible, cx);
                    let spec = ContextMenuSpec::new(*position, items);
                    let bounds = Bounds::new(*position, gpui::size(px(1.0), px(1.0)));
                    this.context_menu
                        .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
                }
            }),
            cx.subscribe_in(&home, window, |this, _, event, window, cx| {
                this.on_home(event, window, cx);
            }),
            cx.subscribe_in(&menu_bar, window, |this, _, event, window, cx| {
                if let MenuBarEvent::TrailingStopActivated(stop) = event {
                    this.open_stop(*stop, window, cx);
                }
            }),
            cx.observe(&menu_bar, |_, _, cx| cx.notify()),
        ];
        if let Some(hub) = AiReviewHub::global(cx) {
            subscriptions.push(cx.subscribe(&hub, |this, hub, _: &ReviewHubChanged, cx| {
                let reviews = crate::ai_review::tab_reviews(&hub, cx);
                this.tabs
                    .update(cx, |tabs, cx| tabs.set_reviews(reviews, cx));
            }));
        }
        if let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) {
            sync_home_plugins(&home, cx);
            let home = home.clone();
            subscriptions.push(cx.observe(&market, move |_, _, cx| sync_home_plugins(&home, cx)));
        }
        if let Some(account) = cx.try_global::<AccountHandle>().map(|a| a.0.clone()) {
            let signed_in = account.read(cx).state().is_signed_in();
            home.update(cx, |h, cx| h.set_account_signed_in(signed_in, cx));
            let home = home.clone();
            subscriptions.push(cx.observe(&account, move |_, account, cx| {
                let signed_in = account.read(cx).state().is_signed_in();
                home.update(cx, |h, cx| h.set_account_signed_in(signed_in, cx));
            }));
        }
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe_in(
                &ws,
                window,
                |this, _, _: &WorkspaceChanged, window, cx| {
                    this.sync_center(window, cx);
                    cx.notify();
                },
            ));
        }
        let fallback_focus = cx.focus_handle();
        subscriptions.push(keep_shell_keys_reachable(&fallback_focus, window, cx));
        subscriptions.push(cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                crate::file_bars::check_external_change(cx);
            }
            cx.notify();
        }));
        let switcher_bounds = Rc::new(Cell::new(Bounds::default()));
        Self {
            shell,
            dock,
            menu_bar,
            context_menu,
            tabs,
            account_button,
            quick_open,
            home_view: home,
            strip,
            center: None,
            custom: draws_own_frame(window, cx),
            translation_question: TranslationQuestion::new(Rc::clone(&switcher_bounds), shell, cx),
            switcher_bounds,
            lead_bounds: Rc::default(),
            tail_bounds: Rc::default(),
            title_stops: Vec::new(),
            fallback_focus,
            _subscriptions: subscriptions,
        }
    }

    pub fn quick_open(&self) -> Entity<QuickOpen> {
        self.quick_open.clone()
    }

    fn on_home(&mut self, event: &HomeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dispatch = |command: &str, args: Value, window: &mut Window, cx: &mut App| {
            if let Err(err) = CommandRegistry::dispatch_global(command, &args, Some(window), cx) {
                eprintln!("{command}: {err}");
            }
        };
        match event {
            HomeEvent::QuickOpen(typed) => {
                dispatch("GLOBAL_QUICK_OPEN", json!({ "text": typed }), window, cx)
            }
            HomeEvent::MoreMenu(bounds) => {
                let spec = ContextMenuSpec::new(
                    Point::new(bounds.left(), bounds.bottom()),
                    vec![
                        MenuItem::command(
                            "source_control.clone",
                            "source-control-clone-repository",
                        ),
                        MenuItem::command("GLOBAL_IMPORT_TEXT", "main-window-import-text"),
                        MenuItem::command(
                            "GLOBAL_IMPORT_LEGACY_SETTINGS",
                            "hotkeys-import-settings",
                        ),
                        MenuItem::command(
                            "GLOBAL_LOAD_EXTERNAL_SESSION",
                            "main-window-load-session-from-file-fc722e0b",
                        ),
                        MenuItem::Separator,
                        style_catalogue_item(cx),
                    ],
                );
                let bounds = *bounds;
                self.context_menu
                    .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
            }
            HomeEvent::RecentMenu { anchor, items } => {
                let spec = ContextMenuSpec::new(anchor.origin, items.clone());
                let bounds = *anchor;
                self.context_menu
                    .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
            }
            HomeEvent::ShowSetting(setting) => open_setting(setting, window, cx),
            HomeEvent::TurnOnAi => {
                if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
                    settings.update(cx, |s, cx| {
                        let _ = s.set(ids::AI_OFF, false, cx);
                    });
                }
            }
            HomeEvent::InstalledPlugins(plugin) => {
                dispatch("GLOBAL_PLUGINS", json!({ "plugin": plugin }), window, cx)
            }
            HomeEvent::UpdatePlugins => {
                if let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) {
                    market.update(cx, |market, cx| market.update_all(cx));
                }
            }
            HomeEvent::PluginMarketplace => {
                dispatch("GLOBAL_PLUGINS", json!({ "view": "market" }), window, cx)
            }
            HomeEvent::AllNews if crate::lifecycle::has_release_notes(cx) => {
                dispatch("app.whats_new", Value::Null, window, cx)
            }
            HomeEvent::AllNews => cx.open_url(&hikari_updates::WhatsNew::all_release_notes_url(
                &hikari_updates::UpdateFeed::github(),
            )),
        }
    }

    /// Covers the document panels with Home or the current view tab, or uncovers them.
    fn sync_center(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let center = Center::now(self.shell, cx);
        if self.center == Some(center) {
            return;
        }
        self.center = Some(center);
        let overlay = match center {
            Center::Documents => None,
            Center::Home => Some(CenterOverlay {
                view: self.home_view.clone().into(),
                focus: self.home_view.focus_handle(cx),
                beside: Some(EXPLORER_PANEL_NAME),
            }),
            Center::View(id) => cx
                .try_global::<WorkspaceHandle>()
                .and_then(|ws| ws.0.read(cx).view(id, cx))
                .map(|(view, focus)| CenterOverlay {
                    view,
                    focus,
                    beside: None,
                }),
        };
        let focus = overlay.as_ref().map(|overlay| overlay.focus.clone());
        self.dock
            .update(cx, |dock, cx| dock.set_center_overlay(overlay, window, cx));
        match center {
            Center::Documents => {}
            Center::Home => {
                let home = self.home_view.clone();
                window.defer(cx, move |window, cx| {
                    home.update(cx, |home, cx| home.show(window, cx))
                });
            }
            Center::View(_) => {
                if let Some(focus) = focus {
                    window.defer(cx, move |window, cx| window.focus(&focus, cx));
                }
            }
        }
    }

    pub(crate) fn tab_drop_index(&self, at: Point<Pixels>, cx: &App) -> Option<usize> {
        self.tabs.read(cx).drop_index(at, cx)
    }

    fn open_move_tab_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|ws| ws.0.read(cx).current_tab(self.shell));
        let Some((tab, bounds)) =
            current.and_then(|tab| Some((tab, self.tabs.read(cx).tab_bounds(tab)?)))
        else {
            return;
        };
        let rows = crate::tab_menu::other_window_rows(tab, cx);
        if !rows.is_empty() {
            let spec = ContextMenuSpec::new(bounds.bottom_left(), rows);
            let spec = if text_direction(cx).is_rtl() {
                spec.below_right(bounds)
            } else {
                spec.below(bounds)
            };
            window.activate_window();
            self.context_menu.update(cx, |menu, cx| menu.open(spec, cx));
        }
    }

    fn open_layout_menu(&mut self, cx: &mut Context<Self>) {
        let bounds = self.switcher_bounds.get();
        let spec = ContextMenuSpec::new(bounds.bottom_right(), layout_rows(cx)).below_right(bounds);
        self.context_menu.update(cx, |menu, cx| menu.open(spec, cx));
    }

    fn layout_label(shell: WindowId, cx: &App) -> (SharedString, bool) {
        let label = current_saved_layout(shell, cx).unwrap_or_else(|| {
            let preset = current_preset(shell, cx).unwrap_or_default();
            let ftl = LAYOUT_PRESETS
                .iter()
                .find(|(name, _, _)| *name == preset)
                .map_or(LAYOUT_PRESETS[0].2, |(_, _, ftl)| ftl);
            cx.global::<I18nHandle>().0.read(cx).get(ftl).into_owned()
        });
        (label.into(), is_locked(shell, cx))
    }

    fn render_switcher(
        &self,
        keyboard_current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let (label, locked) = Self::layout_label(self.shell, cx);
        let open = self
            .context_menu
            .read(cx)
            .is_open_below(self.switcher_bounds.get());
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let tip = i18n
            .get(if locked {
                "workspace-layout-of-this-tab-locked"
            } else {
                "workspace-layout-of-this-tab"
            })
            .into_owned();
        let mut args = FluentArgs::new();
        args.set("arg1", label.to_string());
        let name = i18n.format(
            if locked {
                "workspace-layout-locked"
            } else {
                "workspace-layout"
            },
            &args,
        );
        let raised = colour_to_rgba(roles.raised());
        let rtl = text_direction(cx).is_rtl();
        div()
            .id("layout-switcher")
            .role(accesskit::Role::Button)
            .aria_label(name)
            .aria_expanded(open)
            .relative()
            .flex()
            .flex_row_for(text_direction(cx))
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .when(!rtl, |d| d.ml(px(SWITCHER_GAP)).pl(px(6.0)).pr(px(4.0)))
            .when(rtl, |d| d.mr(px(SWITCHER_GAP)).pr(px(6.0)).pl(px(4.0)))
            .h(px(26.0))
            .py(px(2.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .when(open, |d| d.bg(raised))
            .hover(move |s| s.bg(raised))
            .children(icon(
                if locked { "layout-lock" } else { "layout" },
                16.0,
                roles.text(),
                roles.accent(),
                window,
                cx,
            ))
            .child(
                div()
                    .max_w(px(200.0))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
            .children(icon(
                "chevron-down",
                12.0,
                roles.text(),
                roles.accent(),
                window,
                cx,
            ))
            .child(record_bounds(&self.switcher_bounds))
            .when(keyboard_current, |d| {
                d.aria_overlay_focus().child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(colour_to_rgba(roles.focus())),
                )
            })
            .when(!open, |d| d.tooltip(text_tooltip(tip)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                if this.context_menu.read(cx).is_open() {
                    this.context_menu.update(cx, |menu, cx| {
                        menu.close(cx);
                    });
                } else {
                    this.open_layout_menu(cx);
                }
            }))
    }

    fn command_tool(
        id: &'static str,
        role: &'static str,
        command: &'static str,
        tip_ftl: &'static str,
        state: ToolButtonState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tip = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get(tip_ftl)
            .into_owned();
        let enabled = state.enabled;
        let keyboard_current = state.keyboard_current;
        icon_tool_button(id, role, state, window, cx)
            .role(accesskit::Role::Button)
            .aria_label(tip.clone())
            .when(keyboard_current, |d| d.aria_overlay_focus())
            .tooltip(text_tooltip(tip))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(enabled, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.run_tool(command, window, cx);
                }))
            })
    }

    fn open_stop(&mut self, stop: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.title_stops.get(stop) {
            Some(TitleStop::Switcher) => self.open_layout_menu(cx),
            Some(TitleStop::Tool(command)) => self.run_tool(command, window, cx),
            None => {}
        }
    }

    fn run_tool(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx)
        {
            eprintln!("{command}: {err}");
        }
        cx.notify();
    }

    fn render_window_buttons(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        let active = window.is_window_active();
        let maximized = window.is_maximized();
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let buttons = [
            (
                "window-minimize",
                i18n.get("main-window-minimise").into_owned(),
                WindowControlArea::Min,
            ),
            (
                if maximized {
                    "window-restore"
                } else {
                    "window-maximize"
                },
                i18n.get(if maximized {
                    "main-window-restore"
                } else {
                    "main-window-maximise"
                })
                .into_owned(),
                WindowControlArea::Max,
            ),
            (
                "window-close",
                i18n.get("main-window-close").into_owned(),
                WindowControlArea::Close,
            ),
        ];
        let hover_bg = colour_to_rgba(if high_contrast {
            roles.select()
        } else {
            roles.raised()
        });
        let pressed = colour_to_rgba(roles.pressed());
        let ink = if active {
            roles.text()
        } else {
            roles.disabled()
        };
        div()
            .flex()
            .flex_row_for(text_direction(cx))
            .h_full()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(buttons.into_iter().map(|(role, tip, area)| {
                div()
                    .id(role)
                    .role(accesskit::Role::Button)
                    .aria_label(tip.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.0))
                    .h_full()
                    .window_control_area(area)
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(pressed))
                    .children(icon(role, 16.0, ink, ink, window, cx))
                    .tooltip(text_tooltip(tip))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        _ => dispatch("GLOBAL_CLOSE_WINDOW", window, cx),
                    })
            }))
    }

    fn render_app_icon(&self, window: &mut Window, cx: &App) -> impl IntoElement {
        let name = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get("main-window-window-menu")
            .into_owned();
        let opacity = if window.is_window_active() { 1.0 } else { 0.55 };
        div()
            .id("title-bar-app-icon")
            .role(accesskit::Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ThemeMetrics::TITLE_BAR_HEIGHT))
            .child(img(APP_ICON.clone()).size(px(16.0)).opacity(opacity))
            .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.show_window_menu(event.position);
            })
            .on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.show_window_menu(event.position);
            })
    }
}

pub(crate) fn title_height(window: &Window, cx: &App) -> f32 {
    if draws_own_frame(window, cx) {
        ThemeMetrics::TITLE_BAR_HEIGHT
    } else {
        ThemeMetrics::HEADER_HEIGHT
    }
}

fn show_quick_open(
    prefix: &'static str,
    typed: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), CommandError> {
    let not_open = || CommandError::Execution("the main window is not open".into());
    let shell = command_window(Some(window), cx).ok_or_else(not_open)?;
    let main = shell_window_handle(shell, cx).ok_or_else(not_open)?;
    let quick_open = panel_in::<QuickOpen>(shell, cx).ok_or_else(not_open)?;
    let typed = typed.to_owned();
    let show = move |window: &mut Window, cx: &mut App| {
        let title_height = title_height(window, cx);
        quick_open.update(cx, |quick_open, cx| {
            quick_open.show(prefix, &typed, title_height, window, cx);
        });
    };
    if main == window.window_handle() {
        show(window, cx);
        return Ok(());
    }
    VideoFullscreenControl::request(VideoFullscreenRequest::Leave, Some(window), cx);
    cx.defer(move |cx| {
        let _ = main.update(cx, |_, window, cx| {
            window.activate_window();
            show(window, cx);
        });
    });
    Ok(())
}

/// Qt's `MainWindowEdges`: the boundary line and resize band around a custom-framed window.
pub fn window_edges(window: &Window, cx: &App) -> Option<impl IntoElement> {
    let edges = resize_edges(window, cx)?;
    let line = colour_to_rgba(active_theme(cx).roles.line());
    Some(
        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().border_1().border_color(line))
            .child(edges),
    )
}

fn record_bounds(slot: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement + use<> {
    let slot = Rc::clone(slot);
    canvas(move |bounds, _, _| slot.set(bounds), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

impl WindowChrome {
    fn give_menus_the_free_room(&self, cx: &App) -> impl IntoElement + use<> {
        let rtl = text_direction(cx).is_rtl();
        let (lead, switcher, tail) = (
            Rc::clone(&self.lead_bounds),
            Rc::clone(&self.switcher_bounds),
            Rc::clone(&self.tail_bounds),
        );
        let (shell, tabs, menu_bar) = (self.shell, self.tabs.clone(), self.menu_bar.clone());
        canvas(
            move |row, window, cx| {
                let (lead, switcher) = (lead.get(), switcher.get());
                let (lead_start, tools) = if rtl {
                    (row.right() - lead.right(), switcher.left() - lead.left())
                } else {
                    (lead.left() - row.left(), lead.right() - switcher.right())
                };
                let tabs = if DocumentTabBar::shown(shell, cx) {
                    tabs.read(cx).minimum_width(cx) + px(2.0 * TAB_GAP)
                } else {
                    px(0.0)
                };
                let room = row.size.width
                    - lead_start
                    - tail.get().size.width
                    - switcher.size.width
                    - tools
                    - tabs
                    - px(SIDE_BAR_TOOLS_GAP + 2.0 * SWITCHER_GAP);
                window.defer(cx, move |_, cx| {
                    menu_bar.update(cx, |bar, cx| bar.set_room(Some(room), cx));
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

impl Render for WindowChrome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_center(window, cx);
        banners::refresh_startup_offer(window, cx);
        let card = banners::home_continue(window, cx);
        self.home_view
            .update(cx, |home, cx| home.set_continue(card, cx));
        self.custom = draws_own_frame(window, cx);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let height = title_height(window, cx);
        let node_checked = cx.global::<CommandRegistry>().is_checked(NODE_EFFECTS, cx);
        let has_document = cx
            .try_global::<WorkspaceHandle>()
            .is_some_and(|ws| ws.0.read(cx).active_in(self.shell).is_some());
        let layout_locked = self.dock.read(cx).is_locked(cx);
        let node_enabled = node_checked || (has_document && !layout_locked);
        self.title_stops = [TitleStop::Switcher]
            .into_iter()
            .chain(node_enabled.then_some(TitleStop::Tool(NODE_EFFECTS)))
            .chain([
                TitleStop::Tool(LEFT_SIDE_BAR),
                TitleStop::Tool(RIGHT_SIDE_BAR),
            ])
            .collect();
        let stop_count = self.title_stops.len();
        self.menu_bar
            .update(cx, |bar, cx| bar.set_trailing_stops(stop_count, cx));
        let keyboard_stop = self
            .menu_bar
            .read(cx)
            .keyboard_trailing_stop()
            .and_then(|stop| self.title_stops.get(stop).copied());
        let is_current = |stop: TitleStop| keyboard_stop == Some(stop);
        let dir = text_direction(cx);
        let rtl = dir.is_rtl();
        let lead = div()
            .relative()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .h_full()
            .when(!self.custom && !rtl, |d| d.ml(px(2.0)))
            .when(!self.custom && rtl, |d| d.mr(px(2.0)))
            .child(div().flex_none().h_full().child(self.menu_bar.clone()))
            .child(self.render_switcher(is_current(TitleStop::Switcher), window, cx))
            .child(div().absolute().child(self.translation_question.clone()))
            .child(Self::command_tool(
                "node-effects-toggle",
                "node-editor",
                NODE_EFFECTS,
                "hotkeys-node-effects",
                ToolButtonState {
                    checked: node_checked,
                    enabled: node_enabled,
                    keyboard_current: is_current(TitleStop::Tool(NODE_EFFECTS)),
                },
                window,
                cx,
            ))
            .child(record_bounds(&self.lead_bounds));
        let side_bars = self.dock.read(cx).sidebars();
        let left_open = edge_slot(side_bars, true).open;
        let right_open = edge_slot(side_bars, false).open;
        let trail = div()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .when(!rtl, |d| d.mr(px(SIDE_BAR_TOOLS_GAP)))
            .when(rtl, |d| d.ml(px(SIDE_BAR_TOOLS_GAP)))
            .child(Self::command_tool(
                "left-side-bar-toggle",
                "side-bar-left",
                LEFT_SIDE_BAR,
                "workspace-left-side-bar",
                ToolButtonState {
                    checked: left_open,
                    enabled: true,
                    keyboard_current: is_current(TitleStop::Tool(LEFT_SIDE_BAR)),
                },
                window,
                cx,
            ))
            .child(Self::command_tool(
                "right-side-bar-toggle",
                "side-bar-right",
                RIGHT_SIDE_BAR,
                "workspace-right-side-bar",
                ToolButtonState {
                    checked: right_open,
                    enabled: true,
                    keyboard_current: is_current(TitleStop::Tool(RIGHT_SIDE_BAR)),
                },
                window,
                cx,
            ));
        let custom = self.custom;
        let tail = div()
            .relative()
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .h_full()
            .child(trail)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .when(!rtl, |d| d.mr(px(SIDE_BAR_TOOLS_GAP)))
                    .when(rtl, |d| d.ml(px(SIDE_BAR_TOOLS_GAP)))
                    .child(self.account_button.clone()),
            )
            .when(custom, |d| d.child(self.render_window_buttons(window, cx)))
            .child(record_bounds(&self.tail_bounds));
        let title_row = div()
            .id("main-title-bar")
            .relative()
            .role(accesskit::Role::TitleBar)
            .aria_label(if custom {
                crate::windows::title_of(window, cx)
            } else {
                cx.global::<I18nHandle>()
                    .0
                    .read(cx)
                    .get("main-window-menus")
                    .into_owned()
            })
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .w_full()
            .h(px(height))
            .bg(colour_to_rgba(roles.background()))
            .text_size(type_role_size(13.0, cx))
            .text_color(colour_to_rgba(roles.text()))
            .when(theme.theme_type.is_high_contrast(), |d| {
                d.border_b_1().border_color(colour_to_rgba(roles.line()))
            })
            .when(custom, |d| {
                d.window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, _| {
                        window.show_window_menu(event.position);
                    })
            })
            .when(custom, |d| d.child(self.render_app_icon(window, cx)))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .mx(px(TAB_GAP))
                    .child(self.tabs.clone()),
            )
            .child(tail)
            .child(self.give_menus_the_free_room(cx));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(title_row)
            .child(self.strip.clone())
            .child(div().absolute().track_focus(&self.fallback_focus))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{ShellWindow, build_service_registry, install_standard_globals};
    use gpui::{
        Decorations, Keystroke, Modifiers, MouseUpEvent, PlatformInput, TestAppContext, Tiling,
        point, size,
    };
    use hikari_plugins_ui::PluginRuntimeGlobal;
    use hikari_settings::Defaults;
    use hikari_test_support::{run_headless_no_gpu, viewport};

    struct FramedWindow {
        clicks: usize,
    }

    impl Render for FramedWindow {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size_full()
                .child(
                    div()
                        .id("content")
                        .size_full()
                        .on_click(cx.listener(|this, _, _, _| this.clicks += 1)),
                )
                .children(window_edges(window, cx))
        }
    }

    #[gpui::test]
    fn getting_started_is_due_from_a_first_start_until_answered(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("hikari-first-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (new, existing) = (root.join("new"), root.join("existing"));
        std::fs::create_dir_all(&new).expect("new profile");
        std::fs::create_dir_all(&existing).expect("existing profile");
        std::fs::write(existing.join("settings.toml"), "version = 1\n").expect("settings file");
        let due_after_opening = |folder: &Path| {
            cx.update(|cx| {
                let settings = cx.new(|_| crate::settings_start::open(folder, Defaults::default()));
                cx.set_global(SettingsHandle(settings));
                mark_getting_started_on_first_start(cx);
                getting_started_due(cx)
            })
        };
        assert!(due_after_opening(&new), "new profile");
        assert!(due_after_opening(&new), "stored as due");
        assert!(
            !due_after_opening(&existing),
            "existing profile without the value"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn the_resize_band_leaves_the_window_inside_it_clickable(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| FramedWindow { clicks: 0 });
        cx.simulate_resize(size(px(400.0), px(300.0)));
        let tiling = Tiling::default();
        cx.simulate_window_decorations_change(cx.windows()[0], Decorations::Client { tiling });
        cx.run_until_parked();
        for at in [
            point(px(200.0), px(150.0)),
            point(px(5.0), px(150.0)),
            point(px(200.0), px(295.0)),
            point(px(2.0), px(150.0)),
        ] {
            cx.simulate_click(at, Modifiers::none());
        }
        assert_eq!(view.read_with(cx, |view, _| view.clicks), 3);
    }

    #[test]
    fn quick_open_opens_in_its_window_from_home_and_from_itself() {
        run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let plugins = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugins, None);
                install_standard_globals(cx, None, services, plugins);
            });
            let window = session
                .open_window(viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            session
                .open_window(viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            let popup = session.update_window(window, |root, _, cx| {
                let shell = root.downcast::<ShellWindow>().ok().unwrap();
                shell.read(cx).chrome.read(cx).quick_open()
            })?;
            let shown = || session.update(|cx| popup.read(cx).shown_text(cx));
            let press = |key: &'static str| {
                session.draw_window(window)?;
                let key = Keystroke::parse(key).unwrap();
                session.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx))
            };
            session.draw_window(window)?;

            session.update_window(window, |_, window, cx| {
                let position = point(px(756.0), px(72.0));
                let button = MouseButton::Left;
                let down = MouseDownEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                let up = MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            })?;
            assert_eq!(shown().as_deref(), Some(""), "a click on Home's search box");
            press("escape")?;
            assert_eq!(shown(), None);

            session.update_window(window, |root, window, cx| {
                let shell = root.downcast::<ShellWindow>().ok().unwrap();
                let home = shell.read(cx).chrome.read(cx).home_view.clone();
                home.update(cx, |home, cx| home.show(window, cx));
                window.focus_prev(cx);
            })?;
            press("a")?;
            assert_eq!(shown().as_deref(), Some("a"), "a letter typed on it");
            press("escape")?;

            session.update_window(window, |_, window, cx| {
                popup.update(cx, |quick_open, cx| {
                    quick_open.show(">", "Command palette", 0.0, window, cx);
                });
            })?;
            press("enter")?;
            assert_eq!(shown().as_deref(), Some(">"), "a command picked in it");
            Ok(())
        })
        .expect("Quick Open opens");
    }

    #[test]
    fn each_window_shows_its_own_tabs_home_and_quick_open() {
        run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let plugins = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugins, None);
                install_standard_globals(cx, None, services, plugins);
            });
            let (first, second) = (WindowId(0), WindowId(1));
            let mut windows = Vec::new();
            for _ in [first, second] {
                let window = session
                    .open_window(viewport(1280, 800), |window, cx| {
                        cx.new(|cx| ShellWindow::new(window, cx))
                    })
                    .await?;
                windows.push(window);
            }
            let tabs = session.update(|cx| {
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                workspace.update(cx, |ws, cx| {
                    let tabs = [(); 2].map(|()| TabId::from(ws.create_new_in(first, cx)));
                    ws.activate_window(second, cx);
                    tabs
                })
            });
            for &window in &windows {
                session.draw_window(window)?;
            }
            let chrome_of = |window| {
                session.update_window(window, |root, _, cx| {
                    let shell = root.downcast::<ShellWindow>().ok().unwrap();
                    shell.read(cx).chrome.clone()
                })
            };
            let (first_chrome, second_chrome) = (chrome_of(windows[0])?, chrome_of(windows[1])?);
            session.update(|cx| {
                let center = |chrome: &Entity<WindowChrome>| chrome.read(cx).center;
                assert!(center(&first_chrome) == Some(Center::Documents));
                assert!(center(&second_chrome) == Some(Center::Home));
                let shown = |window| -> Vec<_> {
                    let tabs = DocumentTabBar::tabs(window, cx).into_iter();
                    tabs.map(|tab| (tab.id, tab.current)).collect()
                };
                assert_eq!(shown(first), [(tabs[0], false), (tabs[1], true)]);
                assert!(shown(second).is_empty());
                let switch_rows = |window, cx: &mut App| {
                    let items = crate::tab_menu::tab_menu_items(window, None, None, cx);
                    items.into_iter().find_map(|item| match item {
                        MenuItem::Submenu { id, items, .. } if id == "tabMenuSwitchTo" => {
                            Some(items.len())
                        }
                        _ => None,
                    })
                };
                assert_eq!(switch_rows(first, cx), Some(2));
                assert_eq!(switch_rows(second, cx), Some(0));
            });
            session.update_window(windows[0], |_, window, cx| {
                CommandRegistry::dispatch_global(
                    "GLOBAL_QUICK_OPEN",
                    &Value::Null,
                    Some(window),
                    cx,
                )
                .expect("runs");
            })?;
            session.update(|cx| {
                let visible = |chrome: &Entity<WindowChrome>| {
                    let quick_open = chrome.read(cx).quick_open();
                    quick_open.read(cx).shown_text(cx).is_some()
                };
                assert!(visible(&first_chrome) && !visible(&second_chrome));
            });
            Ok(())
        })
        .expect("both windows open");
    }

    #[test]
    fn move_tab_to_window_moves_the_tab_of_the_window_it_was_run_in() {
        run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let plugins = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugins, None);
                install_standard_globals(cx, None, services, plugins);
            });
            let workspace = session.update(|cx| cx.global::<WorkspaceHandle>().0.clone());
            let new_tab = |shell| {
                session.update(|cx| workspace.update(cx, |ws, cx| ws.create_new_in(shell, cx)))
            };
            let open = || {
                session.open_window(viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
            };
            let menu_opens = |shown| {
                session.draw_window(shown)?;
                session.update_window(shown, |_, window, cx| {
                    let command = "GLOBAL_MOVE_TAB_TO_WINDOW";
                    CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx)
                        .expect("runs");
                })?;
                session.update_window(shown, |root, _, cx| {
                    let shell = root.downcast::<ShellWindow>().ok().unwrap();
                    shell.read(cx).context_menu.read(cx).is_open()
                })
            };
            let (first, second) = (WindowId(0), WindowId(1));
            let shown = open().await?;
            let tab = new_tab(first);
            assert!(!menu_opens(shown)?, "there is no other window");

            open().await?;
            let other = new_tab(second);
            session.update(|cx| workspace.update(cx, |ws, cx| ws.activate_window(second, cx)));
            assert!(menu_opens(shown)?);
            for key in ["down", "enter"] {
                session.draw_window(shown)?;
                let key = Keystroke::parse(key).unwrap();
                session.update_window(shown, |_, window, cx| window.dispatch_keystroke(key, cx))?;
            }
            session.update(|cx| {
                let ws = workspace.read(cx);
                assert_eq!(ws.window_of(tab), Some(second));
                assert_eq!(ws.window_of(other), Some(second));
            });
            let emptied = session.update_window(shown, |_, _, _| ());
            assert!(emptied.is_err(), "a window without tabs closes");

            session
                .update(|cx| crate::tab_moves::move_to_new_window(tab.into(), None, cx))
                .await;
            session.update(|cx| {
                let ws = workspace.read(cx);
                let opened = ws.window_of(tab).expect("open");
                assert_eq!(ws.documents_in(opened).collect::<Vec<_>>(), [tab]);
                assert_eq!(ws.documents_in(second).collect::<Vec<_>>(), [other]);
                assert!(crate::windows::handle_of(opened, cx).is_some());
            });
            Ok(())
        })
        .expect("the shell opens");
    }
}
