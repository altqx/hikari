use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window, canvas,
    div, img, prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, KeymapHandle, LocaleChanged, PushButtonKind, SettingsHandle,
    ToolButtonState, active_theme, colour_to_rgba, icon_tool_button, push_button, text_tooltip,
    type_role_size,
};
use hikari_theme::ThemeMetrics;
use hikari_workspace::{RecentFiles, RecentKind};
use serde_json::Value;

use crate::home_page::WhatsNewContent;

const WIDE_PAGE: f32 = 1120.0;
const NARROW_BELOW: f32 = 1000.0;
const NEWS_WIDTH: f32 = 320.0;
const NARROW_NEWS_HEIGHT: f32 = 200.0;

/// What the Home page asks the window to do.
#[derive(Clone, Debug, PartialEq)]
pub enum HomeEvent {
    QuickOpen(String),
    MoreMenu(Bounds<Pixels>),
    OpenRecent(PathBuf),
    ShowSetting(String),
    TurnOnAi,
    AllNews,
    Plugins,
}

/// Plugins the Home card reports, as Qt's `HomePluginsCard` reads the plugin manager.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomePluginsSummary {
    pub marketplace: bool,
    pub turned_on: Vec<String>,
    pub installed: usize,
    pub updates: usize,
    pub asking: usize,
}

#[derive(Clone, Debug)]
struct RecentRow {
    path: String,
    name: String,
    folder: String,
    missing: bool,
    opened: Option<i64>,
}

/// Qt's `HomePage`: brand and version, the Quick-open field, the New / Open… / Open folder… /
/// Open video… / More tiles, the news cards and Recent. It covers the dock while no document is open.
pub struct HomePageView {
    version: String,
    whats_new: WhatsNewContent,
    plugins: HomePluginsSummary,
    selected: Option<usize>,
    focus: FocusHandle,
    width: Rc<Cell<f32>>,
    more_bounds: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HomeEvent> for HomePageView {}

impl Focusable for HomePageView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn setting(id: &str, cx: &App) -> SettingValue {
    cx.try_global::<SettingsHandle>()
        .map(|s| s.0.read(cx).value(id, WindowId(0)))
        .unwrap_or(SettingValue::Bool(false))
}

fn set_setting(id: &str, value: impl Into<SettingValue>, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        let value = value.into();
        settings.update(cx, |s, cx| {
            let _ = s.set(id, value, cx);
        });
    }
}

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_with(id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).format(id, args)
}

/// Qt's `MenuKeys.text`: the command's first shortcut with `-` between keys ("Ctrl-Shift-O").
pub fn keys_for(command: &str, cx: &App) -> String {
    cx.try_global::<KeymapHandle>()
        .and_then(|k| k.0.read(cx).display_shortcut_for(command, None))
        .map(|keys| keys.replace('+', "-"))
        .unwrap_or_default()
}

fn dispatch(command: &str, window: &mut Window, cx: &mut App) {
    if let Err(err) = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx) {
        eprintln!("{command}: {err}");
    }
}

fn opened_text(opened_ms: Option<i64>, cx: &App) -> String {
    let Some(ms) = opened_ms else {
        return String::new();
    };
    let Ok(stamp) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let tz = jiff::tz::TimeZone::system();
    let opened = stamp.to_zoned_datetime(tz.clone());
    let today = jiff::Timestamp::now().to_zoned_datetime(tz).date();
    let days = (today - opened.date()).get_days();
    let mut args = FluentArgs::new();
    args.set("arg1", opened.strftime("%H:%M").to_string());
    match days {
        0 => tr_with("home-today", &args, cx),
        1 => tr_with("home-yesterday", &args, cx),
        _ => opened.strftime("%-m/%-d/%y").to_string(),
    }
}

fn recent_rows(cx: &App) -> Vec<RecentRow> {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return Vec::new();
    };
    let mut recent = RecentFiles::new();
    recent.load_from_hub(
        settings.0.read(cx).hub(),
        WindowId(0),
        RecentKind::Subtitles,
    );
    recent
        .entries()
        .iter()
        .map(|path| {
            let p = Path::new(path);
            RecentRow {
                path: path.clone(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone()),
                folder: p
                    .parent()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default(),
                missing: !p.exists(),
                opened: recent.opened(path),
            }
        })
        .collect()
}

fn key_cap(text: String, cx: &App) -> gpui::Div {
    let roles = active_theme(cx).roles;
    div()
        .flex_none()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .text_size(type_role_size(11.5))
        .text_color(colour_to_rgba(roles.muted()))
        .child(text)
}

fn flat_link(id: &'static str, label: String, cx: &App) -> gpui::Stateful<gpui::Div> {
    push_button(id, label, PushButtonKind::Flat, true, cx).ml(px(-12.0))
}

impl HomePageView {
    pub fn new(version: impl Into<String>, cx: &mut Context<Self>) -> Self {
        let version = version.into();
        let mut whats_new = WhatsNewContent::new();
        whats_new.set_version(version.clone());
        let mut subscriptions = Vec::new();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            subscriptions.push(cx.observe(&settings, |_, _, cx| cx.notify()));
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            version,
            whats_new,
            plugins: HomePluginsSummary {
                marketplace: true,
                ..Default::default()
            },
            selected: None,
            focus: cx.focus_handle(),
            width: Rc::new(Cell::new(1280.0)),
            more_bounds: Rc::new(Cell::new(Bounds::default())),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_plugins(&mut self, plugins: HomePluginsSummary, cx: &mut Context<Self>) {
        self.plugins = plugins;
        cx.notify();
    }

    fn whats_new_shown(&self, cx: &App) -> bool {
        !self.whats_new.items().is_empty()
            && setting("home.whatsNewClosed", cx) != SettingValue::from(self.version.clone())
    }

    fn ai_card_shown(cx: &App) -> bool {
        setting(ids::AI_OFF, cx) == SettingValue::Bool(true)
            && setting("home.aiCardClosed", cx) != SettingValue::Bool(true)
    }

    fn plugins_shown(&self) -> bool {
        self.plugins.marketplace || self.plugins.installed > 0
    }

    fn translate(text: &str, cx: &App) -> String {
        cx.global::<I18nHandle>()
            .0
            .read(cx)
            .gettext(text)
            .into_owned()
    }

    fn render_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let keys = keys_for("GLOBAL_QUICK_OPEN", cx);
        let focus = colour_to_rgba(roles.focus());
        let field = div()
            .id("home-quick-open")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .w(px(360.0))
            .flex_shrink(1.0)
            .min_w_0()
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.control()))
            .hover(move |s| s.border_color(focus))
            .child(div().pl(px(8.0)).flex_none().children(icon(
                "search",
                14.0,
                roles.muted(),
                roles.muted(),
                window,
                cx,
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(type_role_size(12.5))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr("home-search-files-projects-and-commands", cx)),
            )
            .when(!keys.is_empty(), |d| d.child(key_cap(keys, cx).mr(px(4.0))))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::QuickOpen(String::new()))));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(
                div()
                    .text_size(type_role_size(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("HikariSub"),
            )
            .when(!self.version.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded_full()
                        .border_1()
                        .border_color(colour_to_rgba(roles.line()))
                        .text_size(type_role_size(11.5))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(self.version.clone()),
                )
            })
            .child(div().flex_1())
            .child(field)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tile(
        &self,
        id: &'static str,
        role: &'static str,
        label_ftl: &'static str,
        command: Option<&'static str>,
        default: bool,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let roles = active_theme(cx).roles;
        let keys = command.map(|c| keys_for(c, cx)).unwrap_or_default();
        let hover = colour_to_rgba(roles.hover());
        let pressed = colour_to_rgba(roles.pressed());
        let icon_ink = if default {
            roles.accent()
        } else {
            roles.text()
        };
        let line = |d: gpui::Div| {
            if narrow { d.flex().justify_center() } else { d }
        };
        div()
            .id(id)
            .relative()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(12.0))
            .when(!narrow, |d| d.flex_1().flex_basis(px(1.0)).min_w_0())
            .when(narrow, |d| d.flex_none())
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(if default {
                roles.accent()
            } else {
                roles.line()
            }))
            .child(
                div()
                    .id("home-tile-state")
                    .absolute()
                    .inset_0()
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .group_hover("home-tile", move |s| s.bg(hover))
                    .group_active("home-tile", move |s| s.bg(pressed)),
            )
            .group("home-tile")
            .child(line(div().relative()).children(icon(
                role,
                20.0,
                icon_ink,
                roles.accent(),
                window,
                cx,
            )))
            .child(
                line(div().relative())
                    .w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(label_ftl, cx)),
            )
            .child(
                line(div().relative())
                    .w_full()
                    .text_size(type_role_size(11.5))
                    .text_color(colour_to_rgba(roles.muted()))
                    .when(keys.is_empty(), |d| d.opacity(0.0))
                    .child(if keys.is_empty() {
                        " ".to_owned()
                    } else {
                        keys
                    }),
            )
    }

    fn render_tiles(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_tip = tr("home-new-subtitles-in-a-new", cx);
        let bounds_slot = Rc::clone(&self.more_bounds);
        div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .w_full()
            .child(
                self.render_tile(
                    "home-new",
                    "new-subtitle-file",
                    "home-new",
                    Some("GLOBAL_ADD_PAGE"),
                    true,
                    false,
                    window,
                    cx,
                )
                .tooltip(text_tooltip(new_tip))
                .on_click(|_, window, cx| dispatch("GLOBAL_ADD_PAGE", window, cx)),
            )
            .child(
                self.render_tile(
                    "home-open",
                    "open-subtitles",
                    "home-open-10491278",
                    Some("GLOBAL_OPEN_SUBS"),
                    false,
                    false,
                    window,
                    cx,
                )
                .on_click(|_, window, cx| dispatch("GLOBAL_OPEN_SUBS", window, cx)),
            )
            .child(
                self.render_tile(
                    "home-open-folder",
                    "open-project",
                    "home-open-folder",
                    Some("GLOBAL_OPEN_FOLDER"),
                    false,
                    false,
                    window,
                    cx,
                )
                .on_click(|_, window, cx| dispatch("GLOBAL_OPEN_FOLDER", window, cx)),
            )
            .child(
                self.render_tile(
                    "home-open-video",
                    "open-video",
                    "home-open-video",
                    Some("GLOBAL_OPEN_VIDEO"),
                    false,
                    false,
                    window,
                    cx,
                )
                .on_click(|_, window, cx| dispatch("GLOBAL_OPEN_VIDEO", window, cx)),
            )
            .child(
                self.render_tile(
                    "home-more",
                    "panel-menu",
                    "home-more",
                    None,
                    false,
                    true,
                    window,
                    cx,
                )
                .child(
                    canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.emit(HomeEvent::MoreMenu(this.more_bounds.get()));
                })),
            )
    }

    fn card(id: &'static str, spacing: f32, cx: &App) -> gpui::Stateful<gpui::Div> {
        let roles = active_theme(cx).roles;
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap(px(spacing))
            .p(px(12.0))
            .overflow_hidden()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
    }

    fn card_heading(
        &self,
        role: &str,
        text: String,
        close: Option<(&'static str, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let version = self.version.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .children(icon(role, 16.0, roles.text(), roles.accent(), window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text),
            )
            .children(close.map(|(id, tip)| {
                icon_tool_button(
                    id,
                    "tab-close",
                    ToolButtonState {
                        enabled: true,
                        ..Default::default()
                    },
                    window,
                    cx,
                )
                .tooltip(text_tooltip(tip))
                .on_click(move |_, _, cx| {
                    if id == "whats-new-close" {
                        set_setting("home.whatsNewClosed", version.clone(), cx);
                    } else {
                        set_setting("home.aiCardClosed", true, cx);
                    }
                })
            }))
    }

    fn render_whats_new(
        &self,
        narrow: bool,
        item_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let mut args = FluentArgs::new();
        args.set("arg1", self.version.clone());
        let heading = tr_with("home-new-in", &args, cx);
        let picture = (!narrow)
            .then(|| self.whats_new.picture().map(Path::to_path_buf))
            .flatten();
        let caption = Self::translate(&self.whats_new.caption(), cx);
        let mut card = Self::card("home-whats-new", 10.0, cx).child(self.card_heading(
            "whats-new",
            heading,
            Some((
                "whats-new-close",
                tr("home-close-until-the-next-version", cx),
            )),
            window,
            cx,
        ));
        if let Some(path) = picture {
            card = card.child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(px(108.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .overflow_hidden()
                    .child(img(path).size_full().object_fit(gpui::ObjectFit::Cover))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .text_size(type_role_size(11.5))
                            .text_color(gpui::white())
                            .child(caption),
                    ),
            );
        }
        for (index, item) in self
            .whats_new
            .items()
            .into_iter()
            .take(item_count)
            .enumerate()
        {
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(8.0))
                    .w_full()
                    .when(index > 0, |d| {
                        d.border_t_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .pt(px(8.0))
                    })
                    .child(div().flex_none().w(px(16.0)).pt(px(1.0)).children(icon(
                        &item.icon,
                        16.0,
                        roles.accent(),
                        roles.accent(),
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(item.name))
                            .child(
                                div()
                                    .text_size(type_role_size(12.5))
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(item.text),
                            ),
                    ),
            );
        }
        card.child(
            div().flex().flex_row().child(
                flat_link("whats-new-all", tr("home-all-that-s-new", cx), cx)
                    .text_size(type_role_size(12.5))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::AllNews))),
            ),
        )
    }

    fn render_plugins(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let summary = &self.plugins;
        let checks_updates = setting("plugins.checkUpdates", cx) == SettingValue::Bool(true);
        let mut parts = Vec::new();
        if summary.installed == 0 {
            parts.push(tr("home-official-plugins-add-formats-presets", cx));
        } else {
            let mut args = FluentArgs::new();
            args.set("count", summary.turned_on.len() as i64);
            let mut line = tr_with("home-on", &args, cx);
            let names = summary
                .turned_on
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if !names.is_empty() {
                line.push_str(" · ");
                line.push_str(&names);
                if summary.turned_on.len() > 3 {
                    line.push('…');
                }
            }
            parts.push(line);
        }
        if summary.asking > 0 {
            let mut args = FluentArgs::new();
            args.set("count", summary.asking as i64);
            parts.push(tr_with("home-update-s-ask-s-for", &args, cx));
        }
        let updates = if checks_updates { summary.updates } else { 0 };
        let mut updates_args = FluentArgs::new();
        updates_args.set("count", updates as i64);
        let updates_text = tr_with("home-updates", &updates_args, cx);
        Self::card("home-plugins", 8.0, cx)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .children(icon(
                        "plugins",
                        16.0,
                        roles.text(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("home-plugins", cx)),
                    )
                    .when(updates > 0, |d| {
                        d.child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(colour_to_rgba(roles.accent()))
                                .text_color(colour_to_rgba(roles.on_accent()))
                                .text_size(type_role_size(11.5))
                                .child(updates_text),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(type_role_size(12.5))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(parts.join(" ")),
            )
            .when(!checks_updates && summary.installed > 0, |d| {
                d.child(
                    div()
                        .id("home-plugins-update-checks")
                        .text_size(type_role_size(12.5))
                        .text_color(colour_to_rgba(roles.accent()))
                        .cursor_pointer()
                        .child(tr("home-update-checks-are-off", cx))
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(HomeEvent::ShowSetting("plugins.checkUpdates".into()))
                        })),
                )
            })
            .when(summary.marketplace, |d| {
                d.child(
                    div().flex().flex_row().child(
                        push_button(
                            "home-plugins-marketplace",
                            "",
                            PushButtonKind::Flat,
                            true,
                            cx,
                        )
                        .when(summary.installed == 0, |d| d.ml(px(-12.0)))
                        .gap(px(6.0))
                        .children(icon(
                            "marketplace",
                            16.0,
                            roles.text(),
                            roles.accent(),
                            window,
                            cx,
                        ))
                        .child(tr("home-marketplace", cx))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::Plugins))),
                    ),
                )
            })
    }

    fn render_ai(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        Self::card("home-ai", 8.0, cx)
            .child(self.card_heading(
                "ai-assistant",
                tr("home-ai-is-off", cx),
                Some(("home-ai-close", tr("main-window-close", cx))),
                window,
                cx,
            ))
            .child(
                div()
                    .text_size(type_role_size(12.5))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr("home-translation-help-review-and-the", cx)),
            )
            .child(
                div().flex().flex_row().child(
                    flat_link("home-ai-turn-on", tr("home-turn-on", cx), cx)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::TurnOnAi))),
                ),
            )
    }

    fn render_news(
        &self,
        narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut cards: Vec<AnyElement> = Vec::new();
        if self.whats_new_shown(cx) {
            let count = if narrow {
                1
            } else {
                self.whats_new.items().len()
            };
            cards.push(
                self.render_whats_new(narrow, count, window, cx)
                    .into_any_element(),
            );
        }
        if self.plugins_shown() {
            cards.push(self.render_plugins(window, cx).into_any_element());
        }
        if Self::ai_card_shown(cx) {
            cards.push(self.render_ai(window, cx).into_any_element());
        }
        if cards.is_empty() {
            return None;
        }
        let grid = if narrow {
            div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(px(12.0))
                .w_full()
                .h(px(NARROW_NEWS_HEIGHT))
                .children(cards.into_iter().map(|card| {
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .flex_basis(px(1.0))
                        .min_w_0()
                        .h_full()
                        .child(card)
                }))
        } else {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(12.0))
                .w(px(NEWS_WIDTH))
                .children(cards)
        };
        Some(grid.into_any_element())
    }

    fn render_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let rows = recent_rows(cx);
        let heading = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
            .child(
                div()
                    .text_size(type_role_size(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("home-recent", cx)),
            );
        let framed = !rows.is_empty();
        let mut boxed = div()
            .id("home-recent-box")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(120.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .when(framed, |d| {
                d.bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
            });
        if rows.is_empty() {
            boxed = boxed.items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .children(icon(
                        "recent-subtitles",
                        32.0,
                        roles.muted(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(type_role_size(12.5))
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr("home-files-and-projects-you-open", cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .text_size(type_role_size(12.5))
                            .child(
                                push_button(
                                    "home-empty-import-text",
                                    tr("main-window-import-text", cx),
                                    PushButtonKind::Flat,
                                    true,
                                    cx,
                                )
                                .on_click(|_, window, cx| {
                                    dispatch("GLOBAL_IMPORT_TEXT", window, cx)
                                }),
                            )
                            .child(
                                push_button(
                                    "home-empty-import-settings",
                                    tr("hotkeys-import-settings", cx),
                                    PushButtonKind::Flat,
                                    true,
                                    cx,
                                )
                                .on_click(|_, window, cx| {
                                    dispatch("GLOBAL_IMPORT_LEGACY_SETTINGS", window, cx)
                                }),
                            ),
                    ),
            );
        } else {
            let hover = colour_to_rgba(roles.hover());
            let select = colour_to_rgba(roles.select());
            let divider = colour_to_rgba(roles.line().with_alpha(
                if theme.theme_type.is_high_contrast() {
                    255
                } else {
                    128
                },
            ));
            let count = rows.len();
            let focused = self.focus.is_focused(window);
            let mut list = div()
                .id("home-recent-list")
                .flex()
                .flex_col()
                .size_full()
                .p(px(1.0))
                .overflow_y_scroll();
            for (index, row) in rows.into_iter().enumerate() {
                let selected = focused && self.selected == Some(index);
                let opened = opened_text(row.opened, cx);
                let path = PathBuf::from(&row.path);
                let missing = row.missing;
                list = list.child(
                    div()
                        .id(("home-recent-row", index))
                        .relative()
                        .flex()
                        .flex_row()
                        .flex_none()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .when(selected, |d| d.bg(select))
                        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                        .when(index + 1 < count, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left(px(12.0))
                                    .right(px(12.0))
                                    .h(px(1.0))
                                    .bg(divider),
                            )
                        })
                        .children(icon(
                            "file-subtitles",
                            16.0,
                            roles.muted(),
                            roles.muted(),
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(colour_to_rgba(if missing {
                                                    roles.muted()
                                                } else {
                                                    roles.text()
                                                }))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .child(row.name),
                                        )
                                        .when(missing, |d| {
                                            d.child(
                                                div()
                                                    .text_size(type_role_size(11.5))
                                                    .text_color(colour_to_rgba(roles.warning()))
                                                    .child(tr("home-missing-706ad13d", cx)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .font_family("monospace")
                                        .text_size(type_role_size(11.5))
                                        .text_color(colour_to_rgba(roles.muted()))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(row.folder),
                                ),
                        )
                        .child(
                            div()
                                .min_w(px(110.0))
                                .flex()
                                .justify_end()
                                .text_size(type_role_size(12.5))
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(opened),
                        )
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                this.selected = Some(index);
                                window.focus(&this.focus, cx);
                                if event.click_count() >= 2 && !missing {
                                    cx.emit(HomeEvent::OpenRecent(path.clone()));
                                }
                                cx.notify();
                            },
                        )),
                );
            }
            boxed = boxed.child(list);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .child(heading)
            .child(boxed)
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let rows = recent_rows(cx);
        if rows.is_empty() {
            return;
        }
        let last = rows.len() - 1;
        let current = self.selected.unwrap_or(0).min(last);
        match event.keystroke.key.as_str() {
            "down" => self.selected = Some((current + 1).min(last)),
            "up" => self.selected = Some(current.saturating_sub(1)),
            "home" => self.selected = Some(0),
            "end" => self.selected = Some(last),
            "enter" if !rows[current].missing => {
                cx.emit(HomeEvent::OpenRecent(PathBuf::from(&rows[current].path)));
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for HomePageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let width = self.width.get();
        let narrow = width < NARROW_BELOW;
        let side = ((width - WIDE_PAGE) / 2.0).max(24.0);
        let news = self.render_news(narrow, window, cx);
        let width_slot = Rc::clone(&self.width);
        let entity = cx.entity().downgrade();
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(16.0))
            .child(self.render_header(window, cx))
            .child(self.render_tiles(window, cx));
        let wide_news = if narrow {
            main = main.children(news);
            None
        } else {
            news
        };
        main = main.child(self.render_recent(window, cx));
        div()
            .id("home-page")
            .key_context("HomePage")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .occlude()
            .relative()
            .size_full()
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .text_size(type_role_size(13.0))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let width = f32::from(bounds.size.width);
                        if (width_slot.get() - width).abs() > 0.5 {
                            width_slot.set(width);
                            let _ = entity.update(cx, |_, cx| cx.notify());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .size_full()
                    .py(px(24.0))
                    .px(px(side))
                    .gap(px(20.0))
                    .child(main)
                    .children(wide_news),
            )
    }
}
