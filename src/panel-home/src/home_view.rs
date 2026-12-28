use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontFeatures,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, TextRun, Window, accesskit, canvas, div, font, img,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{
    Button, ControlColours, LinkButton, ScrollBar, ToolButton, control_focus, focus_outline,
    mark_focused_as_tab, over, tab_focused, with_opacity,
};
use hikari_shell::menu_bar::MenuItem;
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, KeymapHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, SettingsHandle, active_theme, colour_to_rgba, text_tooltip,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};
use serde_json::Value;

mod recent;

use recent::RecentState;

use crate::continue_card::{HomeContinue, render_continue_card};
use crate::home_page::{WhatsNewContent, WhatsNewItem};

const WIDE_PAGE: f32 = 1120.0;
const NARROW_BELOW: f32 = 1000.0;
const NEWS_WIDTH: f32 = 320.0;
const NARROW_NEWS_HEIGHT: f32 = 200.0;
const NEWS_GAP: f32 = 12.0;
const NEWS_ITEM_GAP: f32 = 10.0;
const NEWS_ITEM_DIVIDER: f32 = 1.0;
const NEWS_ITEM_TOP: f32 = 8.0;
const NEWS_NAME_GAP: f32 = 2.0;
const NEWS_ICON: f32 = 16.0;
const NEWS_ICON_GAP: f32 = 8.0;
const BORDER: f32 = 1.0;
pub(crate) const CARD_RADIUS: f32 = 8.0;
pub(crate) const CARD_INSET: f32 = 14.0 - BORDER;

const BRAND: TypeRole = TypeRole::new(20.0, FontWeight::SEMIBOLD);
const HEADING: TypeRole = TypeRole::new(14.0, FontWeight::SEMIBOLD);
pub(crate) const TEXT: TypeRole = TypeRole::new(12.5, FontWeight::NORMAL);
const SMALL: TypeRole = TypeRole::new(11.5, FontWeight::NORMAL);

pub(crate) fn tabular_figures() -> FontFeatures {
    static TNUM: OnceLock<FontFeatures> = OnceLock::new();
    TNUM.get_or_init(|| FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])))
        .clone()
}

/// What the Home page asks the window to do.
#[derive(Clone, Debug, PartialEq)]
pub enum HomeEvent {
    QuickOpen(String),
    MoreMenu(Bounds<Pixels>),
    RecentMenu {
        anchor: Bounds<Pixels>,
        items: Vec<MenuItem>,
    },
    ShowSetting(String),
    TurnOnAi,
    AllNews,
    /// The installed plugins, with this one chosen unless it is empty.
    InstalledPlugins(String),
    UpdatePlugins,
    PluginMarketplace,
}

/// Plugins the Home card reports, as Qt's `HomePluginsCard` reads the plugin manager.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomePluginsSummary {
    pub marketplace: bool,
    pub turned_on: Vec<String>,
    pub installed: usize,
    pub updates: usize,
    /// How many updates ask for more permissions, and the first plugin with one.
    pub asking: usize,
    pub asking_plugin: Option<String>,
}

/// Qt's `HomePage`: brand and version, the Quick-open field, the New / Open… / Open folder… /
/// Open video… / More tiles, the news cards and Recent. It covers the dock while no document is open.
pub struct HomePageView {
    version: String,
    whats_new: WhatsNewContent,
    plugins: HomePluginsSummary,
    focus: FocusHandle,
    new_focus: FocusHandle,
    width: Rc<Cell<f32>>,
    more_bounds: Rc<Cell<Bounds<Pixels>>>,
    news_scroll: [ScrollHandle; 3],
    continue_card: Option<HomeContinue>,
    restore_always: bool,
    account_signed_in: bool,
    recent: RecentState,
    is_remote_drive: fn(char) -> bool,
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
        .map(|s| s.0.read(cx).value(id, WindowId::YOURS))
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

pub(crate) fn direction(cx: &App) -> LayoutDirection {
    cx.global::<I18nHandle>().0.read(cx).direction()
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
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let language = i18n.locale().split(['-', '_']).next().unwrap_or("en");
    let mut args = FluentArgs::new();
    args.set("arg1", short_time(language, opened.hour(), opened.minute()));
    match days {
        0 => tr_with("home-today", &args, cx),
        1 => tr_with("home-yesterday", &args, cx),
        _ => opened.strftime(short_date_format(language)).to_string(),
    }
}

fn short_time(language: &str, hour: i8, minute: i8) -> String {
    let twelve = match hour % 12 {
        0 => 12,
        h => h,
    };
    let pm = hour >= 12;
    match language {
        "pl" | "th" => format!("{hour:02}:{minute:02}"),
        "ko" => format!("{} {twelve}:{minute:02}", if pm { "오후" } else { "오전" }),
        _ => format!("{twelve}:{minute:02} {}", if pm { "PM" } else { "AM" }),
    }
}

fn short_date_format(language: &str) -> &'static str {
    match language {
        "ko" => "%y. %-m. %-d.",
        "pl" => "%d.%m.%Y",
        "ta" | "th" => "%-d/%-m/%y",
        _ => "%-m/%-d/%y",
    }
}

fn key_cap(text: String, cx: &App) -> gpui::Div {
    let roles = active_theme(cx).roles;
    div()
        .flex_none()
        .px(px(6.0 - BORDER))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(colour_to_rgba(roles.panel()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .type_role(SMALL, cx)
        .font_features(tabular_figures())
        .text_color(colour_to_rgba(roles.muted()))
        .child(text)
}

fn flat_link(button: Button, cx: &App) -> gpui::Div {
    let row = div().flex().flex_row_for(direction(cx));
    if direction(cx).is_rtl() {
        row.mr(px(-12.0))
    } else {
        row.ml(px(-12.0))
    }
    .child(button.flat())
}

fn wrapped_height(
    text: String,
    role: TypeRole,
    width: f32,
    ui_font: &UiFont,
    window: &Window,
) -> f32 {
    let mut face = font(ui_font.family.clone());
    face.weight = role.weight;
    let run = TextRun {
        len: text.len(),
        font: face,
        ..Default::default()
    };
    let line_height = ui_font.role_line_height(role);
    window
        .text_system()
        .shape_text(
            text.into(),
            ui_font.role_size(role),
            &[run],
            Some(px(width)),
            None,
        )
        .unwrap_or_default()
        .iter()
        .map(|line| f32::from(line.size(line_height).height))
        .sum()
}

struct NarrowNews {
    item_heights: Vec<f32>,
    height_without_items: f32,
}

impl NarrowNews {
    fn measure(items: Vec<WhatsNewItem>, card_width: f32, window: &Window, cx: &App) -> Self {
        let ui_font = UiFont::current(cx);
        let inset = 2.0 * (CARD_INSET + BORDER);
        let text_width = (card_width - inset - NEWS_ICON - NEWS_ICON_GAP).max(1.0);
        let heading = ThemeMetrics::CONTROL_HEIGHT.max(f32::from(ui_font.line_height));
        let all_news =
            ThemeMetrics::CONTROL_HEIGHT.max(f32::from(ui_font.role_line_height(TEXT)) + 6.0);
        let item_heights = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let top = if index > 0 {
                    NEWS_ITEM_DIVIDER + NEWS_ITEM_TOP
                } else {
                    0.0
                };
                top + wrapped_height(
                    item.name,
                    TypeRole::BODY_STRONG,
                    text_width,
                    &ui_font,
                    window,
                ) + NEWS_NAME_GAP
                    + wrapped_height(item.text, TEXT, text_width, &ui_font, window)
            })
            .collect();
        Self {
            item_heights,
            height_without_items: inset + heading + all_news + 2.0 * NEWS_ITEM_GAP,
        }
    }

    fn row_height(&self) -> f32 {
        let gaps = NEWS_ITEM_GAP * self.item_heights.len().saturating_sub(1) as f32;
        (self.height_without_items + self.item_heights.iter().sum::<f32>() + gaps)
            .min(NARROW_NEWS_HEIGHT)
    }

    fn fitting_items(&self) -> usize {
        let room = self.row_height() - self.height_without_items + 0.5;
        let mut used = -NEWS_ITEM_GAP;
        self.item_heights
            .iter()
            .take_while(|height| {
                used += NEWS_ITEM_GAP + **height;
                used <= room
            })
            .count()
    }
}

fn news_column(spacing: f32) -> gpui::Div {
    div().flex().flex_col().gap(px(spacing))
}

impl HomePageView {
    /// Files on a drive that `is_remote_drive` knows never count as missing.
    pub fn new(
        version: impl Into<String>,
        is_remote_drive: fn(char) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let version = version.into();
        let whats_new = WhatsNewContent::for_version(&version);
        let mut subscriptions = Vec::new();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            subscriptions.push(cx.observe(&settings, |this, _, cx| {
                this.reload_recent_if_stored_changed(cx);
                cx.notify();
            }));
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
            focus: cx.focus_handle(),
            new_focus: cx.focus_handle().tab_stop(true),
            width: Rc::new(Cell::new(1280.0)),
            more_bounds: Rc::new(Cell::new(Bounds::default())),
            news_scroll: Default::default(),
            continue_card: None,
            restore_always: false,
            account_signed_in: false,
            recent: RecentState::new(window, cx),
            is_remote_drive,
            _subscriptions: subscriptions,
        }
    }

    /// Call when Home comes up: reads the recent files again and takes the focus.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_recent(cx);
        let first = if self.has_recent_rows(cx) {
            &self.recent.list
        } else {
            &self.new_focus
        };
        window.focus(first, cx);
    }

    pub fn set_continue(&mut self, card: Option<HomeContinue>, cx: &mut Context<Self>) {
        if self.continue_card != card {
            self.continue_card = card;
            cx.notify();
        }
    }

    pub fn set_plugins(&mut self, plugins: HomePluginsSummary, cx: &mut Context<Self>) {
        if self.plugins != plugins {
            self.plugins = plugins;
            cx.notify();
        }
    }

    pub fn set_account_signed_in(&mut self, signed_in: bool, cx: &mut Context<Self>) {
        if self.account_signed_in != signed_in {
            self.account_signed_in = signed_in;
            cx.notify();
        }
    }

    fn whats_new_shown(&self, cx: &App) -> bool {
        self.whats_new.item_count() > 0
            && setting("home.whatsNewClosed", cx) != SettingValue::from(self.version.clone())
    }

    fn ai_card_shown(cx: &App) -> bool {
        setting(ids::AI_OFF, cx) == SettingValue::Bool(true)
            && setting("home.aiCardClosed", cx) != SettingValue::Bool(true)
    }

    fn plugins_shown(&self) -> bool {
        self.plugins.marketplace || self.plugins.installed > 0
    }

    fn render_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let colours = ControlColours::from_theme(&theme);
        let keys = keys_for("GLOBAL_QUICK_OPEN", cx);
        let focus = colour_to_rgba(roles.focus());
        let field_focus = control_focus(&"home-quick-open".into(), None, true, window, cx);
        let ring = tab_focused(&field_focus, window, cx);
        let focus_ring = ring.then(|| focus_outline(6.0, BORDER, &colours));
        let hover_bg = colour_to_rgba(over(roles.hover(), Some(roles.field())));
        let pressed_bg = colour_to_rgba(over(roles.pressed(), Some(roles.field())));
        let hover_border = if ring {
            focus
        } else {
            colour_to_rgba(colours.field_border_hover())
        };
        let label = tr("home-search-files-projects-and-commands", cx);
        let field = div()
            .id("home-quick-open")
            .role(accesskit::Role::Button)
            .aria_label(tr("quick-pick-quick-open-28fdaa47", cx))
            .aria_description(label.clone())
            .track_focus(&field_focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                let m = event.keystroke.modifiers;
                let typed = event.keystroke.key_char.as_deref().filter(|text| {
                    !(m.control || m.alt || m.platform)
                        && text.chars().count() == 1
                        && !text.chars().any(char::is_control)
                });
                if let Some(typed) = typed {
                    cx.emit(HomeEvent::QuickOpen(typed.to_owned()));
                    cx.stop_propagation();
                }
            }))
            .relative()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(8.0))
            .w(px(360.0))
            .flex_shrink(1.0)
            .min_w_0()
            .h(px(30.0))
            .rounded(px(6.0))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(if ring {
                focus
            } else {
                colour_to_rgba(colours.field_border())
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(move |s| s.bg(pressed_bg))
            .child(
                div()
                    .ps_for(direction(cx), px(10.0))
                    .flex_none()
                    .children(icon(
                        "search",
                        14.0,
                        roles.muted(),
                        roles.muted(),
                        window,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .type_role(TEXT, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(label),
            )
            .when(!keys.is_empty(), |d| {
                let cap = key_cap(keys, cx);
                d.child(if direction(cx).is_rtl() {
                    cap.ml(px(6.0))
                } else {
                    cap.mr(px(6.0))
                })
            })
            .children(focus_ring)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::QuickOpen(String::new()))));
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(div().type_role(BRAND, cx).child("HikariSub"))
            .when(!self.version.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(8.0 - BORDER))
                        .py(px(1.0))
                        .rounded_full()
                        .bg(colour_to_rgba(roles.panel()))
                        .border_1()
                        .border_color(colour_to_rgba(roles.line()))
                        .type_role(SMALL, cx)
                        .font_features(tabular_figures())
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(self.version.clone()),
                )
            })
            .child(div().flex_1())
            .child(field)
    }

    fn render_tile(
        &self,
        id: &'static str,
        role: &'static str,
        label_ftl: &'static str,
        command: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let colours = ControlColours::from_theme(&theme);
        let default = id == "home-new";
        let narrow = command.is_none();
        let keys = command.map(|c| keys_for(c, cx)).unwrap_or_default();
        let given = default.then(|| self.new_focus.clone());
        let focus = control_focus(&id.into(), given, true, window, cx);
        let ring = tab_focused(&focus, window, cx)
            .then(|| focus_outline(CARD_RADIUS + 1.0, 2.0, &colours));
        let label = tr(label_ftl, cx);
        let base_bg = if default {
            over(theme.tint_fill(roles.accent(), 0.07), Some(roles.panel()))
        } else {
            roles.panel()
        };
        let rest_border = if default {
            if colours.high_contrast {
                roles.accent()
            } else {
                with_opacity(roles.accent(), 0.55)
            }
        } else {
            roles.line()
        };
        let hover_border = colour_to_rgba(if default {
            roles.accent()
        } else if colours.high_contrast {
            roles.text()
        } else {
            colours.field_border_hover()
        });
        let hover_bg = colour_to_rgba(over(roles.hover(), Some(base_bg)));
        let pressed_bg = colour_to_rgba(over(roles.pressed(), Some(base_bg)));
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
            .role(accesskit::Role::Button)
            .aria_label(label.clone())
            .aria_description(keys.clone())
            .track_focus(&focus)
            .on_key_down(|event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "left" => window.focus_prev(cx),
                    "right" => window.focus_next(cx),
                    _ => return,
                }
                mark_focused_as_tab(window, cx);
                cx.stop_propagation();
            })
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(CARD_INSET))
            .when(!narrow, |d| d.flex_1().flex_basis(px(1.0)).min_w_0())
            .when(narrow, |d| d.flex_none())
            .rounded(px(CARD_RADIUS))
            .bg(colour_to_rgba(base_bg))
            .border_1()
            .border_color(colour_to_rgba(rest_border))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(move |s| s.bg(pressed_bg))
            .child(
                line(div().relative().flex().flex_row_for(direction(cx))).children(icon(
                    role,
                    20.0,
                    icon_ink,
                    roles.accent(),
                    window,
                    cx,
                )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .w_full()
                    .child(
                        line(div().relative())
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colour_to_rgba(roles.text()))
                            .child(label),
                    )
                    .child(
                        line(div().relative())
                            .w_full()
                            .type_role(SMALL, cx)
                            .font_features(tabular_figures())
                            .text_color(colour_to_rgba(roles.muted()))
                            .when(keys.is_empty(), |d| d.opacity(0.0))
                            .child(if keys.is_empty() {
                                " ".to_owned()
                            } else {
                                keys
                            }),
                    ),
            )
            .children(ring)
    }

    fn render_tiles(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_tip = tr("home-new-subtitles-in-a-new", cx);
        let bounds_slot = Rc::clone(&self.more_bounds);
        div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(10.0))
            .w_full()
            .child(
                self.render_tile(
                    "home-new",
                    "new-subtitle-file",
                    "home-new",
                    Some("GLOBAL_ADD_PAGE"),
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
                    window,
                    cx,
                )
                .on_click(|_, window, cx| dispatch("GLOBAL_OPEN_FOLDER", window, cx)),
            )
            .when(self.account_signed_in, |d| {
                d.child(
                    self.render_tile(
                        "home-clone-repository",
                        "clone-repository",
                        "source-control-clone-repository",
                        Some("source_control.clone"),
                        window,
                        cx,
                    )
                    .on_click(|_, window, cx| dispatch("source_control.clone", window, cx)),
                )
            })
            .child(
                self.render_tile(
                    "home-open-video",
                    "open-video",
                    "home-open-video",
                    Some("GLOBAL_OPEN_VIDEO"),
                    window,
                    cx,
                )
                .on_click(|_, window, cx| dispatch("GLOBAL_OPEN_VIDEO", window, cx)),
            )
            .child(
                self.render_tile("home-more", "panel-menu", "home-more", None, window, cx)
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

    fn card(
        id: &'static str,
        name: String,
        column: gpui::Div,
        scroll: Option<&ScrollHandle>,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let roles = active_theme(cx).roles;
        let card = div()
            .id(id)
            .role(accesskit::Role::Group)
            .aria_label(name)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p(px(CARD_INSET))
            .overflow_hidden()
            .rounded(px(CARD_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()));
        let Some(scroll) = scroll else {
            return card.child(column);
        };
        card.relative()
            .child(
                div()
                    .id((id, 0usize))
                    .flex_auto()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(column),
            )
            .child(
                div()
                    .absolute()
                    .top(px(CARD_INSET))
                    .bottom(px(CARD_INSET))
                    .end_for(direction(cx), px(0.0))
                    .child(ScrollBar::vertical((id, 1usize), scroll).always_on()),
            )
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
            .flex_row_for(direction(cx))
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
                    .type_role(HEADING, cx)
                    .child(text),
            )
            .children(close.map(|(id, tip)| {
                ToolButton::new(id, "tab-close", tip).on_click(move |_, _, cx| {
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
        item_count: usize,
        scroll: Option<&ScrollHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let item_divider = colour_to_rgba(roles.line().with_alpha(
            if theme.theme_type.is_high_contrast() {
                255
            } else {
                150
            },
        ));
        let mut args = FluentArgs::new();
        args.set("arg1", self.version.clone());
        let heading = tr_with("home-new-in", &args, cx);
        let picture = scroll.is_none().then(|| self.whats_new.picture()).flatten();
        let (caption, items) = {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            (
                self.whats_new.caption(i18n.runtime()),
                self.whats_new.items(i18n.runtime()),
            )
        };
        let credit = self.whats_new.credit().to_owned();
        let mut column = news_column(NEWS_ITEM_GAP).child(self.card_heading(
            "whats-new",
            heading.clone(),
            Some((
                "whats-new-close",
                tr("home-close-until-the-next-version", cx),
            )),
            window,
            cx,
        ));
        if let Some(picture) = picture {
            column = column.child(
                div()
                    .id("home-whats-new-picture")
                    .role(accesskit::Role::Image)
                    .aria_label(caption.clone())
                    .when(!credit.is_empty(), |d| {
                        d.aria_description(credit.clone())
                            .tooltip(text_tooltip(credit))
                    })
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(px(108.0))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .child(
                        img(picture)
                            .size_full()
                            .rounded(px(6.0))
                            .object_fit(gpui::ObjectFit::Cover),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(40.0))
                            .rounded_b(px(6.0))
                            .bg(linear_gradient(
                                180.0,
                                linear_color_stop(gpui::rgba(0x0000_0000), 0.0),
                                linear_color_stop(gpui::rgba(0x0000_00A8), 1.0),
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(6.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .type_role(SMALL, cx)
                            .text_color(gpui::white())
                            .child(caption),
                    ),
            );
        }
        for (index, item) in items.into_iter().take(item_count).enumerate() {
            column = column.child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .flex_none()
                    .gap(px(NEWS_ICON_GAP))
                    .w_full()
                    .when(index > 0, |d| {
                        d.border_t_1()
                            .border_color(item_divider)
                            .pt(px(NEWS_ITEM_TOP))
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(NEWS_ICON))
                            .pt(px(1.0))
                            .children(icon(
                                &item.icon,
                                16.0,
                                roles.accent(),
                                roles.accent(),
                                window,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(NEWS_NAME_GAP))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(item.name))
                            .child(
                                div()
                                    .type_role(TEXT, cx)
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(item.text),
                            ),
                    ),
            );
        }
        let all_news = Button::new("whats-new-all", tr("home-all-that-s-new", cx))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::AllNews)));
        let column = column.child(flat_link(all_news, cx).type_role(TEXT, cx));
        Self::card("home-whats-new", heading, column, scroll, cx)
    }

    fn render_plugins(
        &self,
        scroll: Option<&ScrollHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
        let column = news_column(8.0)
            .child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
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
                            .type_role(HEADING, cx)
                            .child(tr("home-plugins", cx)),
                    )
                    .when(updates > 0, |d| {
                        d.child(
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(colour_to_rgba(roles.accent()))
                                .text_color(colour_to_rgba(roles.on_accent()))
                                .type_role(SMALL, cx)
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_features(tabular_figures())
                                .child(updates_text),
                        )
                    }),
            )
            .child(
                div()
                    .type_role(TEXT, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(parts.join(" ")),
            )
            .when(!checks_updates, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row_for(direction(cx))
                        .type_role(TEXT, cx)
                        .child(
                            LinkButton::new(
                                "home-plugins-update-checks",
                                tr("home-update-checks-are-off", cx),
                            )
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(HomeEvent::ShowSetting("plugins.checkUpdates".into()))
                            })),
                        ),
                )
            })
            .child(self.render_plugin_buttons(updates, cx));
        Self::card("home-plugins", tr("home-plugins", cx), column, scroll, cx)
    }

    fn render_plugin_buttons(&self, updates: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = &self.plugins;
        let mut buttons = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(8.0));
        if let Some(plugin) = summary.asking_plugin.clone() {
            buttons = buttons.child(
                Button::new("home-plugins-review", tr("home-review", cx)).on_click(cx.listener(
                    move |_, _, _, cx| cx.emit(HomeEvent::InstalledPlugins(plugin.clone())),
                )),
            );
        } else if updates > 0 {
            buttons = buttons.child(
                Button::new("home-plugins-update-all", tr("home-update-all", cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::UpdatePlugins))),
            );
        } else if summary.installed > 0 {
            let manage = Button::new("home-plugins-manage", tr("home-manage", cx))
                .min_width(0.0)
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(HomeEvent::InstalledPlugins(String::new()));
                }));
            buttons = buttons.child(flat_link(manage, cx));
        }
        if !summary.marketplace {
            return buttons;
        }
        let market = Button::new("home-plugins-marketplace", tr("home-marketplace", cx))
            .icon("marketplace")
            .min_width(0.0)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::PluginMarketplace)));
        if summary.installed == 0 {
            buttons.child(flat_link(market, cx))
        } else {
            buttons.child(market.flat())
        }
    }

    fn render_ai(
        &self,
        scroll: Option<&ScrollHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let column = news_column(8.0)
            .child(self.card_heading(
                "ai-assistant",
                tr("home-ai-is-off", cx),
                Some(("home-ai-close", tr("main-window-close", cx))),
                window,
                cx,
            ))
            .child(
                div()
                    .type_role(TEXT, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr("home-translation-help-review-and-the", cx)),
            )
            .child(flat_link(
                Button::new("home-ai-turn-on", tr("home-turn-on", cx))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(HomeEvent::TurnOnAi))),
                cx,
            ));
        Self::card("home-ai", tr("home-ai-is-off", cx), column, scroll, cx)
    }

    fn render_news(
        &self,
        narrow_width: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (whats_new, plugins, ai) = (
            self.whats_new_shown(cx),
            self.plugins_shown(),
            Self::ai_card_shown(cx),
        );
        let count = [whats_new, plugins, ai]
            .into_iter()
            .filter(|shown| *shown)
            .count();
        if count == 0 {
            return None;
        }
        let narrow_news = narrow_width.filter(|_| whats_new).map(|width| {
            let card_width = (width - NEWS_GAP * (count - 1) as f32) / count as f32;
            let items = self
                .whats_new
                .items(cx.global::<I18nHandle>().0.read(cx).runtime());
            NarrowNews::measure(items, card_width, window, cx)
        });
        let [whats_new_scroll, plugins_scroll, ai_scroll] = self
            .news_scroll
            .each_ref()
            .map(|scroll| narrow_width.map(|_| scroll));
        let mut cards: Vec<AnyElement> = Vec::new();
        if whats_new {
            let items = match &narrow_news {
                Some(news) => news.fitting_items(),
                None if self.continue_card.is_some() => 2,
                None => self.whats_new.item_count(),
            };
            cards.push(
                self.render_whats_new(items, whats_new_scroll, window, cx)
                    .into_any_element(),
            );
        }
        if plugins {
            cards.push(
                self.render_plugins(plugins_scroll, window, cx)
                    .into_any_element(),
            );
        }
        if ai {
            cards.push(self.render_ai(ai_scroll, window, cx).into_any_element());
        }
        let grid = if narrow_width.is_some() {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .flex_none()
                .gap(px(NEWS_GAP))
                .w_full()
                .max_h(px(NARROW_NEWS_HEIGHT))
                .when_some(narrow_news, |row, news| row.min_h(px(news.row_height())))
                .children(cards)
        } else {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(NEWS_GAP))
                .w(px(NEWS_WIDTH))
                .children(
                    cards
                        .into_iter()
                        .map(|card| div().flex().flex_none().child(card)),
                )
        };
        Some(grid.into_any_element())
    }
}

impl Render for HomePageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let width = self.width.get();
        let narrow = width < NARROW_BELOW;
        let side = ((width - WIDE_PAGE) / 2.0).max(24.0);
        let news = self.render_news(narrow.then_some(width - 2.0 * side), window, cx);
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
            .child(self.render_tiles(window, cx))
            .children(self.continue_card.as_ref().map(|card| {
                let view = entity.clone();
                render_continue_card(
                    card,
                    self.restore_always,
                    move |on, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.restore_always = on;
                            cx.notify();
                        });
                    },
                    window,
                    cx,
                )
            }));
        let wide_news = if narrow {
            main = main.children(news);
            None
        } else {
            news
        };
        main = main.child(self.render_recent(window, cx));
        div()
            .id("home-page")
            .text_align_for(direction(cx))
            .key_context("HomePage")
            .role(accesskit::Role::Pane)
            .aria_label(tr("home-home", cx))
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let m = event.keystroke.modifiers;
                let find = event.keystroke.key == "f" && m.secondary(cx) && !m.shift && !m.alt;
                if find && this.focus_filter(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .occlude()
            .relative()
            .size_full()
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .type_role(TypeRole::BODY, cx)
            .child(hikari_shell::covers_web_views())
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let width = f32::from(bounds.size.width);
                        if (width_slot.get() - width).abs() > 0.5 {
                            width_slot.set(width);
                            cx.defer(move |cx| {
                                let _ = entity.update(cx, |_, cx| cx.notify());
                            });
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
                    .flex_row_for(direction(cx))
                    .size_full()
                    .py(px(24.0))
                    .px(px(side))
                    .gap(px(20.0))
                    .child(main)
                    .children(wide_news),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narrow_card_shows_only_items_that_leave_room_for_all_that_s_new() {
        let news = |heights: &[f32]| {
            let news = NarrowNews {
                item_heights: heights.to_vec(),
                height_without_items: 92.0,
            };
            (news.row_height(), news.fitting_items())
        };
        assert_eq!(news(&[126.0, 40.0]), (200.0, 0));
        assert_eq!(news(&[92.0, 60.0]), (200.0, 1));
        assert_eq!(news(&[49.0, 49.0, 49.0]), (200.0, 2));
        assert_eq!(news(&[40.0]), (132.0, 1));
    }
}
