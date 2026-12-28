use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _,
    Subscription, Window, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, SpinBox, SpinBoxEvent, TextField, drawn_radio,
    focus_outline, label_height, rgba, with_tooltip,
};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, Desktop, FontFamilyBoxEvent,
    FontFamilyBoxView, LayoutDirection, LocaleDirectionExt as _, SettingsChanged, TagColour,
    UiFont, builtin_theme_title, current_desktop, program_direction, system_title_bar_by_default,
    theme_pair_setting, uses_system_title_bar,
};
use hikari_theme::{
    AccentChoice, Colour, ColourTheme, IconBridge, ResolvedTheme, ThemeName, ThemePicks, ThemeRole,
    accent_choice_for, colour_themes, picks_from_settings, resolve, user_colours_from_setting_list,
    with_setting_entry, without_user_colours,
};

use crate::panel::SettingsPanelView;
use crate::qt_page::{ROW_PAD_X, ROW_PAD_Y, divided_card_rows};
use crate::sync::{SystemColorScheme, shown_theme};

const LABEL_GAP: f32 = 8.0;
const NOTE_TEXT: f32 = 12.0;
const NOTE_LINE: f32 = 17.0;
const CARD_HEIGHT: f32 = 68.0;
const CARD_MARGIN: f32 = 6.0;
const SWATCH: f32 = 24.0;
const HEX_WIDTH: f32 = 80.0;
const FAMILY_WIDTH: f32 = 200.0;
const SIZE_WIDTH: f32 = 120.0;
const PREVIEW_WIDTH: f32 = 260.0;
const FONT_SIZES: (i64, i64) = (1, 200);

/// The controls of the Appearance page that live longer than one frame.
pub(crate) struct AppearanceViews {
    family_box: Entity<FontFamilyBoxView>,
    size: Entity<SpinBox>,
    preview: Entity<InputState>,
    colour_popover: Entity<ColourPopover>,
    picking: Option<ColourPick>,
    _subscriptions: Vec<Subscription>,
}

struct ColourPick {
    theme_id: String,
    role: ThemeRole,
    before: Vec<String>,
}

fn accent_title(accent: &AccentChoice) -> Option<&'static str> {
    Some(match accent.id.as_str() {
        "red" => "options-red",
        "orange" => "options-orange",
        "gold" => "options-gold",
        "green" => "options-green",
        "blue" => "options-blue",
        "purple" => "options-purple",
        "pink" => "options-pink",
        _ => return None,
    })
}

fn role_title(role: ThemeRole) -> Option<&'static str> {
    Some(match role {
        ThemeRole::Accent => "options-accent-colour",
        ThemeRole::Text => "options-text-and-icons",
        ThemeRole::Line => "options-border-colour",
        ThemeRole::Background => "options-background",
        ThemeRole::Panel => "options-panels",
        ThemeRole::Raised => "options-buttons-and-headers",
        ThemeRole::Field => "options-fields",
        ThemeRole::Muted => "options-secondary-text",
        ThemeRole::Control => "options-control-outlines",
        ThemeRole::Disabled => "options-disabled-text",
        ThemeRole::Select => "options-selection",
        ThemeRole::Danger => "options-errors",
        ThemeRole::Warning => "options-warnings",
        ThemeRole::Success => "options-success",
        ThemeRole::OnAccent | ThemeRole::Hover | ThemeRole::Pressed | ThemeRole::Focus => {
            return None;
        }
    })
}

fn lowest_contrast(accent: Colour, plain: &ResolvedTheme) -> f64 {
    let roles = &plain.roles;
    [
        roles.background(),
        roles.panel(),
        roles.raised(),
        roles.field(),
    ]
    .into_iter()
    .map(|surface| accent.contrast_ratio(surface))
    .fold(21.0, f64::min)
}

fn title_bar_setting(system: bool, desktop: Desktop) -> &'static str {
    if system == system_title_bar_by_default(desktop) {
        "auto"
    } else if system {
        "system"
    } else {
        "custom"
    }
}

pub(crate) fn has_icon_themes(cx: &App) -> bool {
    IconBridge::try_global(cx).is_some_and(|bridge| !bridge.plugin_themes().is_empty())
}

fn controls(cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(8.0))
}

impl SettingsPanelView {
    pub(crate) fn shown_theme(&self, cx: &App) -> ColourTheme {
        let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
        shown_theme(self.settings.read(cx), scheme, WindowId::YOURS, cx)
    }

    pub(crate) fn stored_text(&self, id: &str, cx: &App) -> String {
        self.settings.read(cx).text(id, WindowId::YOURS)
    }

    pub(crate) fn stored_list(&self, id: &str, cx: &App) -> Vec<String> {
        self.settings.read(cx).list(id, WindowId::YOURS)
    }

    pub(crate) fn put(&mut self, id: &str, value: SettingValue, cx: &mut Context<Self>) {
        if self.settings.read(cx).value(id, WindowId::YOURS) != value {
            let _ = self.set_setting(id, value, cx);
        }
    }

    fn settings_row(
        &self,
        key: &'static str,
        label: SharedString,
        note: Option<SharedString>,
        body: impl IntoElement,
        window: &Window,
        cx: &App,
    ) -> Div {
        let c = ControlColours::active(cx);
        div()
            .group(key)
            .relative()
            .px(px(ROW_PAD_X))
            .py(px(ROW_PAD_Y))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .group_hover(key, move |s| s.bg(rgba(c.hover))),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .when(!label.is_empty(), |el| {
                        el.child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .line_height(px(label_height(window, cx)))
                                .text_color(rgba(c.text))
                                .child(label),
                        )
                    })
                    .children(note.map(|note| {
                        div()
                            .mt(px(3.0))
                            .text_size(px(NOTE_TEXT))
                            .line_height(px(NOTE_LINE))
                            .text_color(rgba(c.muted))
                            .child(note)
                    }))
                    .child(div().mt(px(LABEL_GAP)).child(body)),
            )
    }

    fn check_row(&self, key: &'static str, check: CheckBox, hint_id: &str, cx: &App) -> AnyElement {
        let c = ControlColours::active(cx);
        div()
            .group(key)
            .relative()
            .px(px(ROW_PAD_X))
            .py(px(ROW_PAD_Y))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .group_hover(key, move |s| s.bg(rgba(c.hover))),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(check)
                    .child(
                        div()
                            .ps_for(program_direction(cx), px(24.0))
                            .text_align_for(program_direction(cx))
                            .text_size(px(NOTE_TEXT))
                            .line_height(px(NOTE_LINE))
                            .text_color(rgba(c.muted))
                            .child(self.tr(hint_id, cx)),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn theme_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let shown = self.shown_theme(cx).id;
        let mut grid = div().flex().flex_col().gap(px(10.0));
        for pair in colour_themes(cx).chunks(2) {
            let mut line = div()
                .flex()
                .flex_row_for(program_direction(cx))
                .gap(px(10.0));
            for theme in pair {
                line = line.child(self.theme_card(theme, theme.id == shown, window, cx));
            }
            if pair.len() == 1 {
                line = line.child(div().flex_1());
            }
            grid = grid.child(line);
        }
        let following = self
            .settings
            .read(cx)
            .boolean(ids::APPEARANCE_FOLLOW_SYSTEM, WindowId::YOURS);
        let panel = cx.entity().downgrade();
        let follow = CheckBox::new(
            "appearance-follow-system",
            self.tr("options-follow-system-theme", cx),
        )
        .inset(1.0, 9.0)
        .checked(following)
        .on_toggle(move |on, _, cx| {
            let _ = panel.update(cx, |this, cx| {
                this.put(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(on), cx);
            });
        });
        divided_card_rows(
            vec![
                self.settings_row(
                    "appearance-themes",
                    self.tr("options-interface-theme", cx),
                    None,
                    grid,
                    window,
                    cx,
                )
                .into_any_element(),
                self.check_row(
                    "appearance-follow-row",
                    follow,
                    "options-light-or-dark-as-the",
                    cx,
                ),
            ],
            &c,
        )
    }

    fn theme_card(
        &self,
        theme: &ColourTheme,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let picks = picks_from_settings(
            &theme.id,
            &self.stored_list(ids::APPEARANCE_ACCENTS, cx),
            &self.stored_list(ids::APPEARANCE_COLOURS, cx),
        );
        let roles = resolve(&theme.file, &picks).roles;
        let (title, with_plugin) = match &theme.name {
            ThemeName::BuiltIn(theme) => (self.tr(builtin_theme_title(*theme), cx), None),
            ThemeName::Plugin { title, plugin } => (
                title.clone().into(),
                Some(SharedString::from(format!("{title} — {plugin}"))),
            ),
        };
        let choice = theme.clone();
        let line = px(label_height(window, cx));
        let panel = cx.entity().downgrade();
        let (card, ring) = drawn_radio(
            format!("appearance-theme-{}", theme.id),
            with_plugin.clone().unwrap_or_else(|| title.clone()),
            checked,
            move |_, cx| {
                let _ = panel.update(cx, |this, cx| this.pick_theme(&choice, cx));
            },
            window,
            cx,
        );
        let border = if checked { 2.0 } else { 1.0 };
        let bar = |width: f32| {
            div()
                .w(px(width))
                .h(px(3.0))
                .rounded(px(1.0))
                .bg(rgba(roles.muted()))
        };
        let card = card
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(CARD_HEIGHT))
            .rounded(px(6.0))
            .bg(rgba(roles.background()))
            .border(px(border))
            .border_color(rgba(if checked { c.accent } else { c.line }))
            .when(ring, |el| el.child(focus_outline(6.0, border, &c)))
            .child(
                div()
                    .absolute()
                    .inset(px(CARD_MARGIN - border))
                    .overflow_hidden()
                    .rounded(px(4.0))
                    .bg(rgba(roles.panel()))
                    .border_1()
                    .border_color(rgba(roles.line()))
                    .child(
                        div()
                            .absolute()
                            .left(px(6.0))
                            .right(px(6.0))
                            .top(px(4.0))
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .line_height(line)
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgba(roles.text()))
                                    .child(title),
                            )
                            .child(bar(48.0))
                            .child(bar(32.0)),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(6.0))
                            .bottom(px(6.0))
                            .w(px(28.0))
                            .h(px(14.0))
                            .rounded(px(3.0))
                            .bg(rgba(roles.accent())),
                    ),
            );
        with_tooltip(card, with_plugin).into_any_element()
    }

    pub(crate) fn pick_theme(&mut self, theme: &ColourTheme, cx: &mut Context<Self>) {
        let id = theme.id.clone();
        let _ = self.settings.update(cx, |settings, cx| {
            settings.apply_batch(
                [
                    (ids::APPEARANCE_THEME, SettingValue::Text(id.clone())),
                    (
                        theme_pair_setting(theme.file.theme_type),
                        SettingValue::Text(id),
                    ),
                    (ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(false)),
                ],
                cx,
            )
        });
    }

    pub(crate) fn accent_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let theme = self.shown_theme(cx);
        let is_built_in = matches!(theme.name, ThemeName::BuiltIn(_));
        let plain = resolve(&theme.file, &ThemePicks::default());
        let chosen = accent_choice_for(
            &self.stored_list(ids::APPEARANCE_ACCENTS, cx),
            &theme.id,
            &theme.file,
        );
        let mut swatches = controls(cx).flex_wrap().gap(px(10.0));
        for accent in theme.file.accents {
            let checked = accent.id == chosen;
            let title = match accent_title(&accent).filter(|_| is_built_in) {
                Some(id) => self.tr(id, cx),
                None => accent.title.clone().into(),
            };
            let mut args = FluentArgs::new();
            args.set("arg1", title.to_string());
            args.set(
                "arg2",
                format!("{:.1}", lowest_contrast(accent.accent, &plain)),
            );
            let tip = self.i18n.read(cx).format("options-contrast-1", &args);
            let border = if checked { 2.0 } else { 1.0 };
            let panel = cx.entity().downgrade();
            let key = accent.id.clone();
            let theme_id = theme.id.clone();
            let (swatch, ring) = drawn_radio(
                format!("appearance-accent-{}", accent.id),
                title,
                checked,
                move |_, cx| {
                    let _ = panel.update(cx, |this, cx| {
                        let list = this.stored_list(ids::APPEARANCE_ACCENTS, cx);
                        let list = with_setting_entry(&list, &theme_id, &key);
                        this.put(ids::APPEARANCE_ACCENTS, SettingValue::List(list), cx);
                    });
                },
                window,
                cx,
            );
            swatches = swatches.child(with_tooltip(
                swatch
                    .size(px(SWATCH))
                    .rounded(px(SWATCH / 2.0))
                    .bg(rgba(accent.accent))
                    .border(px(border))
                    .border_color(rgba(if checked { c.text } else { c.line }))
                    .when(ring, |el| el.child(focus_outline(SWATCH / 2.0, border, &c))),
                Some(tip.into()),
            ));
        }
        self.settings_row(
            "appearance-accent",
            self.tr("options-accent", cx),
            None,
            swatches,
            window,
            cx,
        )
        .into_any_element()
    }

    pub(crate) fn ui_colours_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let theme = self.shown_theme(cx);
        let plain = resolve(&theme.file, &ThemePicks::default());
        let picked = user_colours_from_setting_list(
            &self.stored_list(ids::APPEARANCE_COLOURS, cx),
            &theme.id,
        );
        let mut items = Vec::new();
        for role in theme.file.user_colours {
            let title = role_title(role).map_or_else(SharedString::default, |id| self.tr(id, cx));
            let colour = picked
                .get(&role)
                .copied()
                .unwrap_or_else(|| plain.roles.get(role));
            let mut args = FluentArgs::new();
            args.set("arg1", title.to_string());
            let choose_name = self.i18n.read(cx).format("options-choose-ea674c9e", &args);
            let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
            let drawn = Rc::clone(&bounds);
            let popover_title = title.clone();
            let theme_id = theme.id.clone();
            let choose = Button::new(
                format!("appearance-choose-{}", role.name()),
                self.tr("options-choose-f13a012b", cx),
            )
            .aria_label(choose_name)
            .on_click(cx.listener(move |this, _, window, cx| {
                let options = ColourPickerOptions {
                    title: popover_title.clone(),
                    has_alpha: false,
                    anchor: bounds.get(),
                    ..ColourPickerOptions::default()
                };
                this.choose_colour(theme_id.clone(), role, colour, options, window, cx);
            }));
            let row = controls(cx)
                .child(
                    div()
                        .size(px(SWATCH))
                        .rounded(px(4.0))
                        .bg(rgba(colour))
                        .border_1()
                        .border_color(rgba(c.line)),
                )
                .child(
                    div()
                        .w(px(HEX_WIDTH))
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                        .text_color(rgba(c.text))
                        .child(colour.to_rgb_hex()),
                )
                .child(
                    div().relative().child(choose).child(
                        canvas(move |bounds, _, _| drawn.set(Some(bounds)), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    ),
                );
            items.push(
                self.settings_row(role.name(), title, None, row, window, cx)
                    .into_any_element(),
            );
        }
        let reset = Button::new(
            "appearance-reset-colours",
            self.tr("options-reset-to-default", cx),
        )
        .icon("restore-default")
        .on_click(cx.listener(move |this, _, _, cx| {
            let list = this.stored_list(ids::APPEARANCE_COLOURS, cx);
            let list = without_user_colours(&list, &theme.id);
            this.put(ids::APPEARANCE_COLOURS, SettingValue::List(list), cx);
        }));
        items.push(
            div()
                .px(px(ROW_PAD_X))
                .py(px(ROW_PAD_Y))
                .child(controls(cx).child(reset))
                .into_any_element(),
        );
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(divided_card_rows(items, &c))
            .children(self.appearance.as_ref().map(|v| v.colour_popover.clone()))
            .into_any_element()
    }

    fn choose_colour(
        &mut self,
        theme_id: String,
        role: ThemeRole,
        colour: Colour,
        options: ColourPickerOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let popover = self.appearance_views(window, cx).colour_popover.clone();
        if let Some(unreported) = popover.update(cx, |popover, cx| popover.accept_for_reopen(cx)) {
            self.preview_picked_colour(unreported, cx);
        }
        let before = self.stored_list(ids::APPEARANCE_COLOURS, cx);
        self.appearance_views(window, cx).picking = Some(ColourPick {
            theme_id,
            role,
            before,
        });
        popover.update(cx, |popover, cx| {
            popover.open_with(
                TagColour::rgb(colour.r(), colour.g(), colour.b()),
                options,
                cx,
            );
        });
        cx.notify();
    }

    fn preview_picked_colour(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        let Some(pick) = self.appearance.as_ref().and_then(|v| v.picking.as_ref()) else {
            return;
        };
        let key = format!("{}/{}", pick.theme_id, pick.role.name());
        let value = Colour::from_rgb(colour.r, colour.g, colour.b).to_rgb_hex();
        let list = self.stored_list(ids::APPEARANCE_COLOURS, cx);
        let list = with_setting_entry(&list, &key, &value);
        self.put(ids::APPEARANCE_COLOURS, SettingValue::List(list), cx);
    }

    fn end_picking(&mut self, kept: bool, cx: &mut Context<Self>) {
        let pick = self.appearance.as_mut().and_then(|v| v.picking.take());
        if let Some(pick) = pick.filter(|_| !kept) {
            self.put(ids::APPEARANCE_COLOURS, SettingValue::List(pick.before), cx);
        }
    }

    pub(crate) fn font_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size_label = self.tr("options-font-size", cx);
        let preview_label = self.tr("options-preview-text", cx);
        let views = self.appearance_views(window, cx);
        let (family_box, size, preview) = (
            views.family_box.clone(),
            views.size.clone(),
            views.preview.clone(),
        );
        size.update(cx, |size, cx| size.set_aria_label(size_label, cx));
        let font = UiFont::current(cx);
        let c = ControlColours::active(cx);
        divided_card_rows(
            vec![
                self.settings_row(
                    "appearance-font",
                    self.tr("options-program-font", cx),
                    None,
                    controls(cx)
                        .child(family_box)
                        .child(div().w(px(SIZE_WIDTH)).flex().flex_col().child(size)),
                    window,
                    cx,
                )
                .into_any_element(),
                self.settings_row(
                    "appearance-preview",
                    preview_label.clone(),
                    Some(self.tr("options-the-sample-text-of-the", cx)),
                    div().w(px(PREVIEW_WIDTH)).child(
                        TextField::new("appearance-preview-text", &preview)
                            .aria_label(preview_label)
                            .font(font.family, f32::from(font.size)),
                    ),
                    window,
                    cx,
                )
                .into_any_element(),
            ],
            &c,
        )
    }

    pub(crate) fn window_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let desktop = current_desktop();
        let title_bar = self.stored_text(ids::APPEARANCE_TITLE_BAR, cx);
        let panel = cx.entity().downgrade();
        let system_title_bar = CheckBox::new(
            "appearance-system-title-bar",
            self.tr("options-use-system-title-bar", cx),
        )
        .inset(1.0, 9.0)
        .disabled(desktop == Desktop::Unsupported)
        .checked(uses_system_title_bar(&title_bar, desktop))
        .on_toggle(move |on, _, cx| {
            let value = title_bar_setting(on, desktop).to_owned();
            let _ = panel.update(cx, |this, cx| {
                this.put(ids::APPEARANCE_TITLE_BAR, SettingValue::Text(value), cx);
            });
        });

        let edges = match program_direction(cx) {
            LayoutDirection::Ltr => ["start", "end"],
            LayoutDirection::Rtl => ["end", "start"],
        };
        let stored = self.stored_text(ids::APPEARANCE_AI_SIDE_BAR, cx);
        let label = self.tr("options-ai-side-bar", cx);
        let panel = cx.entity().downgrade();
        let side = ComboBox::new(
            "appearance-ai-side-bar",
            vec![self.tr("options-left", cx), self.tr("options-right", cx)],
            edges.iter().position(|edge| *edge == stored),
        )
        .aria_label(label.clone())
        .on_select(move |index, _, cx| {
            let value = edges[index].to_owned();
            let _ = panel.update(cx, |this, cx| {
                this.put(ids::APPEARANCE_AI_SIDE_BAR, SettingValue::Text(value), cx);
            });
        });
        let c = ControlColours::active(cx);
        divided_card_rows(
            vec![
                self.check_row(
                    "appearance-title-bar-row",
                    system_title_bar,
                    "options-off-by-default-on-windows",
                    cx,
                ),
                self.settings_row(
                    "appearance-side-bar",
                    label,
                    Some(self.tr("options-the-other-side-bar-holds", cx)),
                    controls(cx).child(side),
                    window,
                    cx,
                )
                .into_any_element(),
            ],
            &c,
        )
    }

    fn appearance_views(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &mut AppearanceViews {
        if self.appearance.is_none() {
            self.appearance = Some(self.build_appearance_views(window, cx));
        }
        self.appearance.as_mut().expect("the views were just built")
    }

    fn build_appearance_views(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AppearanceViews {
        let settings = self.settings.clone();
        let mut families = cx.text_system().all_font_names();
        families.sort_by_key(|family| family.to_lowercase());
        families.dedup();
        let i18n = self.i18n.clone();
        let stored_family = self.stored_text(ids::PROGRAM_FONT, cx);
        let family_label = self.tr("options-program-font", cx);
        let family_box = cx.new(|cx| {
            let mut family_box = FontFamilyBoxView::new(families, window, cx)
                .with_width(px(FAMILY_WIDTH))
                .with_label(family_label);
            family_box.set_text(&stored_family, window, cx);
            family_box
        });
        let stored_size = settings
            .read(cx)
            .integer(ids::PROGRAM_FONT_SIZE, WindowId::YOURS);
        let size = cx.new(|cx| SpinBox::new(stored_size, FONT_SIZES.0, FONT_SIZES.1, window, cx));
        let stored_preview = self.stored_text(ids::STYLES_PREVIEW_TEXT, cx);
        let preview = cx.new(|cx| InputState::new(window, cx).default_value(stored_preview));
        let colour_popover =
            cx.new(|cx| ColourPopover::installed(i18n, settings.clone(), WindowId::YOURS, cx));

        let subscriptions = vec![
            cx.subscribe(&family_box, |this, _, event: &FontFamilyBoxEvent, cx| {
                if let FontFamilyBoxEvent::Picked(family) = event {
                    this.put(ids::PROGRAM_FONT, SettingValue::Text(family.clone()), cx);
                }
            }),
            cx.subscribe(&size, |this, _, event: &SpinBoxEvent, cx| {
                let SpinBoxEvent::Changed(points) = event;
                this.put(ids::PROGRAM_FONT_SIZE, SettingValue::Int(*points), cx);
            }),
            cx.subscribe(&preview, |this, preview, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = preview.read(cx).value().to_string();
                    this.put(ids::STYLES_PREVIEW_TEXT, SettingValue::Text(text), cx);
                }
            }),
            cx.subscribe(
                &colour_popover,
                |this, _, event: &ColourPopoverEvent, cx| match event {
                    ColourPopoverEvent::Preview(colour) => this.preview_picked_colour(*colour, cx),
                    ColourPopoverEvent::Accept(_) => this.end_picking(true, cx),
                    ColourPopoverEvent::Cancel => this.end_picking(false, cx),
                    ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => {}
                },
            ),
            cx.subscribe_in(
                &settings,
                window,
                |this, _, _: &SettingsChanged, window, cx| this.show_stored_fonts(window, cx),
            ),
        ];
        AppearanceViews {
            family_box,
            size,
            preview,
            colour_popover,
            picking: None,
            _subscriptions: subscriptions,
        }
    }

    fn show_stored_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stored_family = self.stored_text(ids::PROGRAM_FONT, cx);
        let stored_preview = self.stored_text(ids::STYLES_PREVIEW_TEXT, cx);
        let stored_size = self
            .settings
            .read(cx)
            .integer(ids::PROGRAM_FONT_SIZE, WindowId::YOURS);
        let Some(views) = self.appearance.as_ref() else {
            return;
        };
        let (family_box, size, preview) = (
            views.family_box.clone(),
            views.size.clone(),
            views.preview.clone(),
        );
        family_box.update(cx, |family_box, cx| {
            family_box.set_text(&stored_family, window, cx);
        });
        if size.read(cx).value() != stored_size {
            size.update(cx, |size, cx| size.set_value(stored_size, window, cx));
        }
        if preview.read(cx).value().as_ref() != stored_preview {
            preview.update(cx, |preview, cx| {
                preview.set_value(stored_preview, window, cx)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};
    use hikari_theme::BuiltinTheme;

    use super::*;

    #[gpui::test]
    fn picking_a_colour_writes_it_live_and_cancel_keeps_the_other_themes_rows(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let shown = settings.clone();
        let (panel, cx) = cx.add_window_view(move |_, cx| SettingsPanelView::new(shown, i18n, cx));
        let other = "highContrastBlack/text=#EEEEEE".to_owned();
        cx.update(|window, cx| {
            settings.update(cx, |settings, cx| {
                settings
                    .set(
                        ids::APPEARANCE_COLOURS,
                        SettingValue::List(vec![other.clone()]),
                        cx,
                    )
                    .unwrap();
            });
            panel.update(cx, |panel, cx| {
                panel.pick_theme(&BuiltinTheme::HighContrastWhite.into(), cx);
                assert_eq!(
                    panel.shown_theme(cx),
                    BuiltinTheme::HighContrastWhite.into()
                );
                panel.choose_colour(
                    BuiltinTheme::HighContrastWhite.id().to_owned(),
                    ThemeRole::Accent,
                    Colour::from_rgb(0, 0x37, 0xB3),
                    ColourPickerOptions::default(),
                    window,
                    cx,
                );
            });
        });
        let stored = |cx: &App| {
            settings
                .read(cx)
                .list(ids::APPEARANCE_COLOURS, WindowId::YOURS)
        };
        let popover = cx.update(|_, cx| {
            let views = panel.read(cx).appearance.as_ref().expect("views");
            views.colour_popover.clone()
        });
        popover.update(cx, |popover, cx| popover.set_rgb(0x12, 0x34, 0xAB, cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                stored(cx),
                [other.as_str(), "highContrastWhite/accent=#1234AB"]
            );
        });
        popover.update(cx, |popover, cx| popover.cancel(cx));
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(stored(cx), [other.as_str()]));
    }
}
