use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use crate::banners::{self, BannerStrip};
use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Bounds, Context, CursorStyle,
    Decorations, Entity, Global, Image, ImageFormat, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render, ResizeEdge,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowControlArea, WindowOptions, canvas, div, img,
    prelude::FluentBuilder as _, px,
};
use hikari_dock::{DockWorkspace, SideBarEdge, SideBarFrameState};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_explorer::{
    QuickOpenController, QuickOpenOutcome, QuickOpenPopupView, QuickOpenShortcut,
    QuickOpenTabDocument,
};
use hikari_panel_home::{
    GettingStartedOutcome, GettingStartedSetup, HomeEvent, HomePageView, SAMPLE_FRAME_HEIGHT,
    SAMPLE_FRAME_WIDTH, open_getting_started,
};
use hikari_panel_tabs::{DocumentTabBar, DocumentTabBarEvent};
use hikari_settings::{OutputDeviceChoice, UserFolder, UserFolderEnv, WindowId, ids};
use hikari_shell::menu_bar::MenuItem;
use hikari_shell::widgets::icon;
use hikari_shell::window_frame::{FrameMode, current_desktop, frame_mode};
use hikari_shell::{
    CommandError, CommandRegistry, ContextMenuHost, ContextMenuSpec, DialogButton,
    DialogButtonRole, DialogHost, DialogSpec, I18nHandle, KeymapHandle, LAYOUT_PRESETS,
    LayoutDirection, LocaleDirectionExt as _, MenuBarEvent, MenuBarHost, SettingsHandle,
    ToastHandle, ToastLevel, ToolButtonState, WorkspaceChanged, WorkspaceHandle, active_theme,
    colour_to_rgba, icon_tool_button, layout_menu_items, text_tooltip, type_role_size,
};
use hikari_spelling_ui::SpellingServiceHandle;
use hikari_theme::ThemeMetrics;
use hikari_workspace::{RecentFiles, RecentKind};
use serde_json::{Value, json};

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../../packaging/icons/dawn-peek/app.svg").to_vec(),
    ))
});
const RESIZE_BAND: f32 = 4.0;
const RESIZE_CORNER: f32 = RESIZE_BAND + 6.0;
const SWITCHER_GAP: f32 = 8.0;
const TAB_GAP: f32 = 8.0;
const LAYOUT_MENU_WIDTH: f32 = 220.0;

fn custom_frame(cx: &App) -> bool {
    frame_mode(cx) == FrameMode::Custom
}

fn draws_own_frame(window: &Window, cx: &App) -> bool {
    // gpui reports the decorations the compositor granted only on Linux; Windows and macOS always say Server.
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        matches!(window.window_decorations(), Decorations::Client { .. })
    } else {
        custom_frame(cx)
    }
}

pub fn main_window_options(bounds: Bounds<Pixels>, cx: &App) -> WindowOptions {
    let custom = custom_frame(cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("HikariSub".into()),
            appears_transparent: custom,
            ..Default::default()
        }),
        window_decorations: Some(frame_mode(cx).decorations()),
        ..Default::default()
    }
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

struct ChromeHandle(WeakEntity<WindowChrome>);

impl Global for ChromeHandle {}

pub(crate) fn dialog_host(cx: &App) -> Option<Entity<DialogHost>> {
    let chrome = cx.try_global::<ChromeHandle>()?.0.upgrade()?;
    Some(chrome.read(cx).dialogs.clone())
}

fn with_chrome(
    cx: &mut App,
    f: impl FnOnce(&mut WindowChrome, &mut Context<WindowChrome>),
) -> Result<Value, CommandError> {
    let chrome = cx
        .try_global::<ChromeHandle>()
        .and_then(|h| h.0.upgrade())
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    chrome.update(cx, f);
    Ok(Value::Null)
}

fn logical_edge(sidebars: &SideBarFrameState, visual: SideBarEdge) -> SideBarEdge {
    match visual {
        SideBarEdge::Left => sidebars.visual_left_edge(),
        SideBarEdge::Right => sidebars.visual_right_edge(),
    }
}

// MUST KILL: W3's panels/commands.rs registers these with dock state; drop at integration.
fn register_side_bar_commands(dock: &Entity<DockWorkspace>, cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for (command, visual) in [
            (LEFT_SIDE_BAR, SideBarEdge::Left),
            (RIGHT_SIDE_BAR, SideBarEdge::Right),
        ] {
            let target = dock.downgrade();
            reg.register_handler(command, move |_, window, cx| {
                let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
                let width = f32::from(window.bounds().size.width);
                let dock = target
                    .upgrade()
                    .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
                dock.update(cx, |dock, cx| {
                    let edge = logical_edge(dock.sidebars(), visual);
                    dock.sidebars_mut().toggle(edge, width);
                    cx.notify();
                });
                Ok(Value::Null)
            });
            let probe = dock.downgrade();
            reg.set_checked(command, move |cx| {
                probe.upgrade().is_some_and(|dock| {
                    let sidebars = dock.read(cx).sidebars();
                    sidebars.slot(logical_edge(sidebars, visual)).open
                })
            });
        }
    });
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
        for (command, shortcut) in [
            ("GLOBAL_QUICK_OPEN", QuickOpenShortcut::QuickOpen),
            ("GLOBAL_COMMAND_PALETTE", QuickOpenShortcut::CommandPalette),
        ] {
            reg.register_handler(command, move |args, window, cx| {
                let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
                let typed = args
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let chrome = cx
                    .try_global::<ChromeHandle>()
                    .and_then(|h| h.0.upgrade())
                    .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
                chrome.update(cx, |chrome, cx| {
                    chrome.show_quick_open(shortcut, &typed, window, cx)
                });
                Ok(Value::Null)
            });
        }
        reg.register_handler(HOME_STYLE_CATALOGUE, |_, window, cx| {
            let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
            open_setting("new.styleCatalog", window, cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_GETTING_STARTED", |_, window, cx| {
            let window = window.ok_or_else(|| CommandError::Execution("no window".into()))?;
            show_getting_started(false, window, cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_CLOSE_PAGE", |_, _, cx| {
            let active = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|h| h.0.read(cx).active_document())
                .ok_or_else(|| CommandError::Execution("no active tab to close".into()))?;
            with_chrome(cx, |chrome, cx| chrome.request_close(active, cx))
        });
    });
    crate::tab_menu::register_tab_menu_commands(cx);
}

/// Opens Getting started after the first frame when `workspace.gettingStarted` is unset or due, as Qt's first start does.
pub fn open_getting_started_if_due(window: &mut Window, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let state = settings
        .read(cx)
        .text(ids::WORKSPACE_GETTING_STARTED, WindowId(0));
    if !state.is_empty() && state != hikari_onboarding::GETTING_STARTED_DUE {
        return;
    }
    settings.update(cx, |s, cx| {
        let _ = s.set(
            ids::WORKSPACE_GETTING_STARTED,
            hikari_onboarding::GETTING_STARTED_DUE,
            cx,
        );
    });
    show_getting_started(true, window, cx);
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
        open_anything_keys,
        sample_frames,
        sample_spelling: crate::sample_frame::sample_spelling(crate::dictionary_folders(Some(
            UserFolder::locate(&UserFolderEnv::current(false, None)).root(),
        ))),
    };
    let main = window.window_handle();
    open_getting_started(
        setup,
        window.bounds(),
        move |outcome, cx| {
            let _ = main.update(cx, |_, window, cx| {
                after_getting_started(outcome, window, cx)
            });
        },
        cx,
    );
}

fn setup_dictionaries(cx: &App) -> Vec<(String, String)> {
    cx.try_global::<SpellingServiceHandle>()
        .map(|spelling| spelling.0.read(cx).available_languages())
        .unwrap_or_default()
        .into_iter()
        .map(|symbol| (symbol.clone(), symbol))
        .collect()
}

fn after_getting_started(outcome: GettingStartedOutcome, window: &mut Window, cx: &mut App) {
    match outcome {
        GettingStartedOutcome::Finished {
            layout,
            ai_on,
            setting_shown,
        } => {
            let preset = if layout == "fullScreen" {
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
        GettingStartedOutcome::Skipped { due: true } => {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let message = format!(
                "{}\n{}",
                i18n.get("getting-started-default-settings-in-use"),
                i18n.get("getting-started-help-getting-started-opens-the")
            );
            if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
                toasts.update(cx, |t, cx| t.push(ToastLevel::Info, message, None, cx));
            }
        }
        GettingStartedOutcome::Skipped { due: false } => {}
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

fn remember_recent(id: DocumentId, cx: &mut App) {
    let Some(path) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).destination(id).map(|p| p.to_path_buf()))
    else {
        return;
    };
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let mut recent = RecentFiles::new();
    recent.load_from_hub(settings.read(cx).hub(), WindowId(0), RecentKind::Subtitles);
    let opened = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .ok();
    recent.add(path.display().to_string(), opened);
    let kind = RecentKind::Subtitles;
    let paths = recent.entries().to_vec();
    let records = recent.opened_records();
    settings.update(cx, |s, cx| {
        let _ = s.set(kind.paths_setting_id(), paths, cx);
        let _ = s.set(kind.opened_setting_id(), records, cx);
    });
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
    dock: Entity<DockWorkspace>,
    menu_bar: Entity<MenuBarHost>,
    context_menu: Entity<ContextMenuHost>,
    dialogs: Entity<DialogHost>,
    tabs: Entity<DocumentTabBar>,
    quick_open: Entity<QuickOpenPopupView>,
    home: Option<AnyView>,
    home_view: Entity<HomePageView>,
    strip: Entity<BannerStrip>,
    home_shown: Option<bool>,
    custom: bool,
    switcher_bounds: Rc<Cell<Bounds<Pixels>>>,
    title_stops: Vec<TitleStop>,
    _subscriptions: Vec<Subscription>,
}

impl WindowChrome {
    pub fn new(
        dock: Entity<DockWorkspace>,
        menu_bar: Entity<MenuBarHost>,
        context_menu: Entity<ContextMenuHost>,
        dialogs: Entity<DialogHost>,
        version: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let handle = ChromeHandle(cx.entity().downgrade());
        cx.set_global(handle);
        register_chrome_commands(cx);
        register_side_bar_commands(&dock, cx);
        apply_pseudolocale(cx);
        banners::install(cx);
        crate::file_bars::install(cx);
        let strip = cx.new(|_| BannerStrip);
        let tabs = cx.new(DocumentTabBar::new);
        let home = cx.new(|cx| HomePageView::new(version, cx));
        let quick_open = cx.new(|cx| QuickOpenPopupView::new(new_quick_open_controller(cx), cx));
        let mut subscriptions = vec![
            cx.subscribe(&tabs, |this, _, event, cx| match event {
                DocumentTabBarEvent::CloseRequested(id) => this.request_close(*id, cx),
                DocumentTabBarEvent::MenuRequested { tab, position } => {
                    let spec =
                        ContextMenuSpec::new(*position, crate::tab_menu::tab_menu_items(*tab, cx));
                    let bounds = Bounds::new(*position, gpui::size(px(1.0), px(1.0)));
                    this.context_menu
                        .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
                }
            }),
            cx.subscribe_in(&home, window, |this, _, event, window, cx| {
                this.on_home(event, window, cx);
            }),
            cx.subscribe_in(&quick_open, window, |_, _, outcome, window, cx| {
                run_quick_open_outcome(outcome, window, cx);
            }),
            cx.subscribe_in(&menu_bar, window, |this, _, event, window, cx| {
                if let MenuBarEvent::TrailingStopActivated(stop) = event {
                    this.open_stop(*stop, window, cx);
                }
            }),
            cx.observe(&menu_bar, |_, _, cx| cx.notify()),
        ];
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&ws, |this, _, change: &WorkspaceChanged, cx| {
                match change {
                    WorkspaceChanged::Opened(id) | WorkspaceChanged::Saved(id) => {
                        remember_recent(*id, cx);
                    }
                    _ => {}
                }
                this.sync_home(cx);
                cx.notify();
            }));
        }
        subscriptions.push(cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                crate::file_bars::check_external_change(cx);
            }
            cx.notify();
        }));
        Self {
            dock,
            menu_bar,
            context_menu,
            dialogs,
            tabs,
            quick_open,
            home: Some(home.clone().into()),
            home_view: home,
            strip,
            home_shown: None,
            custom: draws_own_frame(window, cx),
            switcher_bounds: Rc::new(Cell::new(Bounds::default())),
            title_stops: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn quick_open(&self) -> Entity<QuickOpenPopupView> {
        self.quick_open.clone()
    }

    fn title_height(&self) -> f32 {
        if self.custom {
            ThemeMetrics::TITLE_BAR_HEIGHT
        } else {
            ThemeMetrics::HEADER_HEIGHT
        }
    }

    fn show_quick_open(
        &mut self,
        shortcut: QuickOpenShortcut,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent: Vec<PathBuf> = {
            let mut files = RecentFiles::new();
            if let Some(settings) = cx.try_global::<SettingsHandle>() {
                files.load_from_hub(
                    settings.0.read(cx).hub(),
                    WindowId(0),
                    RecentKind::Subtitles,
                );
            }
            files.entries().iter().map(PathBuf::from).collect()
        };
        let document = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
            ws.0.read(cx)
                .active_session(cx)
                .map(|session| QuickOpenTabDocument::from_document(session.document().clone()))
        });
        let open_files: Vec<PathBuf> = cx
            .try_global::<WorkspaceHandle>()
            .map(|ws| {
                let ws = ws.0.read(cx);
                ws.open_documents()
                    .iter()
                    .filter_map(|id| ws.destination(*id).map(|p| p.to_path_buf()))
                    .collect()
            })
            .unwrap_or_default();
        let top_inset = self.title_height();
        self.quick_open.update(cx, |view, cx| {
            view.set_top_inset(top_inset);
            if !view.controller().visible() {
                let controller = view.controller_mut();
                controller.set_recent_files(recent);
                controller.set_open_files(open_files);
                controller.set_document(document);
            }
            view.show(shortcut, typed, window, cx);
        });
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
                        MenuItem::command(HOME_STYLE_CATALOGUE, "home-new-files-use-no-catalogue"),
                    ],
                );
                let bounds = *bounds;
                self.context_menu
                    .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
            }
            HomeEvent::RecentMenu { position, projects } => {
                let spec = ContextMenuSpec::new(
                    *position,
                    hikari_panel_home::recent_menu_items(*projects, cx),
                );
                let bounds = Bounds::new(*position, gpui::size(px(1.0), px(1.0)));
                self.context_menu
                    .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
            }
            HomeEvent::OpenRecent(path) => dispatch(
                "GLOBAL_OPEN_SUBS",
                json!({ "file": path.display().to_string() }),
                window,
                cx,
            ),
            HomeEvent::ShowSetting(setting) => open_setting(setting, window, cx),
            HomeEvent::TurnOnAi => {
                if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
                    settings.update(cx, |s, cx| {
                        let _ = s.set(ids::AI_OFF, false, cx);
                    });
                }
            }
            HomeEvent::Plugins => {
                dispatch("GLOBAL_PLUGINS", json!({ "view": "market" }), window, cx)
            }
            HomeEvent::AllNews => cx.open_url(&hikari_updates::WhatsNew::all_release_notes_url(
                &hikari_updates::UpdateFeed::github(),
            )),
        }
    }

    fn sync_home(&mut self, cx: &mut Context<Self>) {
        let shown = !DocumentTabBar::shown(cx);
        if self.home_shown == Some(shown) {
            return;
        }
        self.home_shown = Some(shown);
        let overlay = shown.then(|| self.home.clone()).flatten();
        self.dock
            .update(cx, |dock, cx| dock.set_center_overlay(overlay, cx));
    }

    pub fn request_close(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let (dirty, untitled, name) = {
            let ws = ws.read(cx);
            let dirty = ws.session(id, cx).is_some_and(|s| s.is_dirty());
            let destination = ws.destination(id);
            let name = destination
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".to_owned());
            (dirty, destination.is_none(), name)
        };
        if !dirty {
            close_document(id, cx);
            return;
        }
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let mut args = FluentArgs::new();
        args.set("arg1", name);
        let message = format!(
            "{}\n{}",
            i18n.format("documents-save-the-changes-to-before-395937c7", &args),
            i18n.get("documents-changes-you-don-t-save"),
        );
        let save_label = if untitled {
            "documents-save-as-094d6161"
        } else {
            "tabs-save"
        };
        let spec = DialogSpec::new("closeQuestion", "documents-close-tab")
            .message(message)
            .buttons(vec![
                DialogButton {
                    id: Cow::Borrowed("cancel"),
                    label_ftl: Cow::Borrowed("documents-cancel"),
                    role: DialogButtonRole::Cancel,
                },
                DialogButton {
                    id: Cow::Borrowed("discard"),
                    label_ftl: Cow::Borrowed("documents-don-t-save"),
                    role: DialogButtonRole::Danger,
                },
                DialogButton {
                    id: Cow::Borrowed("save"),
                    label_ftl: Cow::Borrowed(save_label),
                    role: DialogButtonRole::Primary,
                },
            ])
            .on_close(move |button, cx| match button {
                Some("discard") => close_document(id, cx),
                Some("save") => save_then_close(id, untitled, cx),
                _ => {}
            });
        self.dialogs
            .update(cx, |dialogs, cx| dialogs.open(spec, cx));
    }

    fn open_layout_menu(&mut self, cx: &mut Context<Self>) {
        let bounds = self.switcher_bounds.get();
        let anchor = if text_direction(cx).is_rtl() {
            Point::new(bounds.left(), bounds.bottom())
        } else {
            Point::new(bounds.right() - px(LAYOUT_MENU_WIDTH), bounds.bottom())
        };
        let spec = ContextMenuSpec::new(anchor, layout_menu_items());
        self.context_menu
            .update(cx, |menu, cx| menu.open_anchored(spec, bounds, cx));
    }

    fn layout_label(cx: &App) -> (SharedString, bool) {
        let reg = cx.global::<CommandRegistry>();
        let ftl = LAYOUT_PRESETS
            .iter()
            .find(|(_, command, _)| reg.is_checked(command, cx))
            .map_or(LAYOUT_PRESETS[0].2, |(_, _, ftl)| ftl);
        let locked = reg.is_checked("GLOBAL_TOGGLE_LOCK_LAYOUT", cx);
        let label = cx.global::<I18nHandle>().0.read(cx).get(ftl).into_owned();
        (label.into(), locked)
    }

    fn render_switcher(
        &self,
        keyboard_current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let (label, locked) = Self::layout_label(cx);
        let open = self.context_menu.read(cx).is_open();
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let tip = i18n
            .get(if locked {
                "workspace-layout-of-this-tab-locked"
            } else {
                "workspace-layout-of-this-tab"
            })
            .into_owned();
        let bounds_slot = Rc::clone(&self.switcher_bounds);
        let raised = colour_to_rgba(roles.raised());
        let rtl = text_direction(cx).is_rtl();
        div()
            .id("layout-switcher")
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
            .child(
                canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .when(keyboard_current, |d| {
                d.child(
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
        icon_tool_button(id, role, state, window, cx)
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
            .children(buttons.into_iter().map(|(role, tip, area)| {
                div()
                    .id(role)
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
                    .on_click(move |_, window, _| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        _ => window.remove_window(),
                    })
            }))
    }

    fn render_app_icon(&self, window: &mut Window) -> impl IntoElement {
        let opacity = if window.is_window_active() { 1.0 } else { 0.55 };
        div()
            .id("title-bar-app-icon")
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

fn new_quick_open_controller(cx: &App) -> QuickOpenController {
    let mut i18n = hikari_i18n::I18n::bundled();
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        i18n.set_language(handle.0.read(cx).language());
    }
    let keymap = cx
        .try_global::<hikari_shell::KeymapHandle>()
        .map(|k| k.0.read(cx).keymap().clone())
        .unwrap_or_else(hikari_shell::Keymap::with_defaults);
    QuickOpenController::new(
        hikari_settings::Settings::new(hikari_settings::MemoryStorage::default()),
        i18n,
        &keymap,
    )
}

fn run_quick_open_outcome(outcome: &QuickOpenOutcome, window: &mut Window, cx: &mut App) {
    let result = match outcome {
        QuickOpenOutcome::ExecutedCommand(command) => {
            CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx)
        }
        QuickOpenOutcome::OpenedFile(path) => CommandRegistry::dispatch_global(
            "GLOBAL_OPEN_SUBS",
            &json!({ "file": path.display().to_string() }),
            Some(window),
            cx,
        ),
        QuickOpenOutcome::SelectedLine { line_id, .. } => {
            if let Some(session) = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|ws| ws.0.read(cx).active_session_entity())
            {
                let line = *line_id;
                session.update(cx, |s, cx| s.navigate_to(line, cx));
            }
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    };
    if let Err(err) = result {
        eprintln!("quick open: {err}");
    }
}

fn close_document(id: DocumentId, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |ws, cx| ws.close(id, cx));
    }
}

fn save_then_close(id: DocumentId, untitled: bool, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |ws, cx| ws.set_active(id, cx));
    }
    let command = if untitled {
        "GLOBAL_SAVE_SUBS_AS"
    } else {
        "GLOBAL_SAVE_SUBS"
    };
    match CommandRegistry::dispatch_global(command, &Value::Null, None, cx) {
        Ok(_) => {
            let clean = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|ws| ws.0.read(cx).session(id, cx).map(|s| !s.is_dirty()))
                .unwrap_or(false);
            if clean {
                close_document(id, cx);
            }
        }
        Err(err) => eprintln!("{command}: {err}"),
    }
}

fn resize_strip(edge: ResizeEdge) -> gpui::Div {
    div()
        .absolute()
        .block_mouse_except_scroll()
        .cursor(match edge {
            ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
            ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
            ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
}

fn resize_edges(line: gpui::Rgba) -> impl IntoElement {
    let (band, corner) = (px(RESIZE_BAND), px(RESIZE_CORNER));
    let side = |edge| resize_strip(edge).top(corner).bottom(corner).w(band);
    let level = |edge| resize_strip(edge).left(corner).right(corner).h(band);
    let corners = [(corner, band), (band, corner)]
        .into_iter()
        .flat_map(move |(width, height)| {
            let piece = move |edge| resize_strip(edge).w(width).h(height);
            [
                piece(ResizeEdge::TopLeft).top_0().left_0(),
                piece(ResizeEdge::TopRight).top_0().right_0(),
                piece(ResizeEdge::BottomLeft).bottom_0().left_0(),
                piece(ResizeEdge::BottomRight).bottom_0().right_0(),
            ]
        });
    div()
        .absolute()
        .inset_0()
        .child(div().absolute().inset_0().border_1().border_color(line))
        .child(side(ResizeEdge::Left).left_0())
        .child(side(ResizeEdge::Right).right_0())
        .child(level(ResizeEdge::Top).top_0())
        .child(level(ResizeEdge::Bottom).bottom_0())
        .children(corners)
}

/// Qt's `MainWindowEdges`: the boundary line and resize band around a custom-framed window.
pub fn window_edges(window: &Window, cx: &App) -> Option<impl IntoElement> {
    let shown = draws_own_frame(window, cx)
        && !window.is_maximized()
        && !window.is_fullscreen()
        && !cfg!(windows);
    shown.then(|| resize_edges(colour_to_rgba(active_theme(cx).roles.line())))
}

impl Render for WindowChrome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_home(cx);
        banners::refresh_startup_offer(window, cx);
        let card = banners::home_continue(cx);
        self.home_view
            .update(cx, |home, cx| home.set_continue(card, cx));
        self.custom = draws_own_frame(window, cx);
        let theme = active_theme(cx);
        let roles = theme.roles;
        let height = self.title_height();
        let node_checked = cx.global::<CommandRegistry>().is_checked(NODE_EFFECTS, cx);
        let has_document = cx
            .try_global::<WorkspaceHandle>()
            .is_some_and(|ws| ws.0.read(cx).active_document().is_some());
        let layout_locked = cx
            .global::<CommandRegistry>()
            .is_checked("GLOBAL_TOGGLE_LOCK_LAYOUT", cx);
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
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .h_full()
            .when(!self.custom && !rtl, |d| d.ml(px(2.0)))
            .when(!self.custom && rtl, |d| d.mr(px(2.0)))
            .child(div().flex_none().h_full().child(self.menu_bar.clone()))
            .child(self.render_switcher(is_current(TitleStop::Switcher), window, cx))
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
            ));
        let reg = cx.global::<CommandRegistry>();
        let left_open = reg.is_checked(LEFT_SIDE_BAR, cx);
        let right_open = reg.is_checked(RIGHT_SIDE_BAR, cx);
        let trail = div()
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .gap(px(2.0))
            .when(!rtl, |d| d.mr(px(6.0)))
            .when(rtl, |d| d.ml(px(6.0)))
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
        let title_row = div()
            .id("main-title-bar")
            .flex()
            .flex_row_for(dir)
            .flex_none()
            .items_center()
            .w_full()
            .h(px(height))
            .bg(colour_to_rgba(roles.background()))
            .text_size(type_role_size(13.0))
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
            })
            .when(custom, |d| d.child(self.render_app_icon(window)))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .mx(px(TAB_GAP))
                    .child(self.tabs.clone()),
            )
            .child(trail)
            .when(custom, |d| d.child(self.render_window_buttons(window, cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(title_row)
            .child(self.strip.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, point, rgb, size};

    struct FramedWindow {
        clicks: usize,
    }

    impl Render for FramedWindow {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(
                    div()
                        .id("content")
                        .size_full()
                        .on_click(cx.listener(|this, _, _, _| this.clicks += 1)),
                )
                .child(resize_edges(rgb(0)))
        }
    }

    #[gpui::test]
    fn the_resize_band_leaves_the_window_inside_it_clickable(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, _| FramedWindow { clicks: 0 });
        cx.simulate_resize(size(px(400.0), px(300.0)));
        for at in [
            point(px(200.0), px(150.0)),
            point(px(5.0), px(150.0)),
            point(px(200.0), px(295.0)),
        ] {
            cx.simulate_click(at, Modifiers::none());
        }
        assert_eq!(view.read_with(cx, |view, _| view.clicks), 3);
    }
}
