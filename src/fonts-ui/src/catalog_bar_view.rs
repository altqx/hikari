use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit,
    canvas, div, point, prelude::FluentBuilder as _, px,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    FontCatalogBarFonts, FontCatalogBarHandle, FontCatalogBarProvider, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, SettingsEntity, SettingsHandle,
    controls::{
        CONTROL_HEIGHT, ComboPopupList, ControlColours, control_focus, focus_outline, icon_element,
        over, paint_chevron, rgba, tab_focused, with_opacity, with_tooltip,
    },
    program_direction,
};

use crate::catalogs::{FolderFonts, FontCatalogsEntity, FontCatalogsEvent};
use crate::collector_view::tr;
use crate::project_fonts::ProjectFontsChanged;
use crate::widgets::{below, check_glyph, menu_row, menu_separator, popup_frame};

const BAR_SPACING: f32 = 6.0;
const PILL_RADIUS: f32 = CONTROL_HEIGHT / 2.0;

struct BarPillSpec {
    id: &'static str,
    icon: &'static str,
    label: String,
    tip: Option<String>,
    active: bool,
    toggle: bool,
}

fn bar_pill_button(
    spec: BarPillSpec,
    c: &ControlColours,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let base = spec.active.then_some(c.select);
    let hover = over(c.hover, base);
    let down = over(c.pressed, base);
    let rest_border = rgba(if spec.active {
        if c.high_contrast {
            c.accent
        } else {
            with_opacity(c.accent, 0.55)
        }
    } else {
        with_opacity(c.line, 0.0)
    });
    let hover_border = rgba(if spec.active {
        c.accent
    } else if c.high_contrast {
        c.line
    } else {
        with_opacity(c.line, 0.9)
    });
    let icon_ink = if spec.active && !c.high_contrast {
        c.accent
    } else {
        c.text
    };
    let focus = control_focus(&spec.id.into(), None, true, window, cx);
    let ring = tab_focused(&focus, window, cx).then(|| focus_outline(PILL_RADIUS, 1.0, c));
    let on_click = Rc::new(on_click);
    let on_key = Rc::clone(&on_click);
    let button = div()
        .id(spec.id)
        .role(accesskit::Role::Button)
        .aria_label(spec.label.clone())
        .when(spec.toggle, |d| d.aria_toggled(spec.active.into()))
        .track_focus(&focus)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(CONTROL_HEIGHT))
        .rounded_full()
        .bg(rgba(base.unwrap_or_else(|| with_opacity(c.panel, 0.0))))
        .border_1()
        .border_color(rest_border)
        .cursor_pointer()
        .hover(move |s| s.bg(rgba(hover)).border_color(hover_border))
        .active(move |s| s.bg(rgba(down)))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if !event.is_held
                && !event.keystroke.modifiers.modified()
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                on_key(window, cx);
                cx.stop_propagation();
            }
        })
        .on_click(move |event: &ClickEvent, window, cx| {
            if !matches!(event, ClickEvent::Keyboard(_)) {
                on_click(window, cx);
            }
        })
        .children(icon_element(spec.icon, 15.0, icon_ink, false, window, cx))
        .children(ring);
    with_tooltip(
        button,
        Some(SharedString::from(spec.tip.unwrap_or(spec.label))),
    )
    .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarPopup {
    Choice,
    Add,
}

/// A catalogue choice with Add, Manage and the character filter toggle; it fills a [`FontCatalogBarFonts`].
pub struct FontCatalogBarView {
    catalogs: Entity<FontCatalogsEntity>,
    settings: Option<Entity<SettingsEntity>>,
    fonts: Entity<FontCatalogBarFonts>,
    choices: Vec<String>,
    choice: Option<usize>,
    // MUST KILL: stale_text emulates legacy's choice text going stale past the list's new end
    stale_text: String,
    filter_on: bool,
    filter_text_at_open: String,
    popup: Option<BarPopup>,
    add_target: String,
    choice_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    project_window: Option<WindowId>,
    project_fonts: Arc<FolderFonts>,
    _subs: Vec<Subscription>,
}

impl FontCatalogBarView {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        settings: Option<Entity<SettingsEntity>>,
        fonts: Entity<FontCatalogBarFonts>,
        cx: &mut Context<Self>,
    ) -> Self {
        let project_fonts = catalogs.read(cx).project_fonts().clone();
        let mut subs = vec![
            cx.subscribe(
                &catalogs,
                |this, _, event: &FontCatalogsEvent, cx| match event {
                    FontCatalogsEvent::CatalogsChanged => this.catalogs_changed(cx),
                    FontCatalogsEvent::FacesUpdated | FontCatalogsEvent::FontsChanged(_) => {
                        this.change_catalog(false, cx)
                    }
                    _ => {}
                },
            ),
            cx.observe(&fonts, |this, fonts, cx| {
                let window = fonts.read(cx).project_window();
                if window != this.project_window {
                    this.project_window = window;
                    this.show_project_fonts(cx);
                }
                cx.notify();
            }),
            cx.subscribe(
                &project_fonts,
                |this, _, event: &ProjectFontsChanged, cx| {
                    if this.project_window == Some(event.window) {
                        this.show_project_fonts(cx);
                    }
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                this.choices = this.catalogs.read(cx).catalog_choices(cx);
                cx.notify();
            }));
        }
        let mut bar = Self {
            catalogs,
            settings,
            fonts,
            choices: Vec::new(),
            choice: Some(0),
            stale_text: String::new(),
            filter_on: false,
            filter_text_at_open: String::new(),
            popup: None,
            add_target: String::new(),
            choice_bounds: Rc::new(Cell::new(None)),
            project_window: None,
            project_fonts: Arc::default(),
            _subs: subs,
        };
        bar.reset(cx);
        bar
    }

    pub fn fonts(&self) -> &Entity<FontCatalogBarFonts> {
        &self.fonts
    }

    fn show_project_fonts(&mut self, cx: &mut Context<Self>) {
        self.project_fonts = self
            .project_window
            .map(|window| {
                let catalogs = self.catalogs.read(cx);
                catalogs.project_fonts().read(cx).listed(window)
            })
            .unwrap_or_default();
        self.change_catalog(false, cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.catalogs.update(cx, |c, cx| c.scan_fonts_once(cx));
        let (filter_text, filter_on) = self
            .settings
            .as_ref()
            .map(|s| {
                let s = s.read(cx);
                (
                    s.text(ids::STYLES_EDIT_FILTER_TEXT, WindowId(0)),
                    s.boolean(ids::STYLES_EDIT_FILTER_TEXT_ON, WindowId(0)),
                )
            })
            .unwrap_or_default();
        self.filter_text_at_open = filter_text;
        self.choices = self.catalogs.read(cx).catalog_choices(cx);
        self.choice = Some(0);
        self.stale_text.clear();
        self.filter_on = filter_on;
        self.change_catalog(false, cx);
    }

    fn change_catalog(&mut self, save: bool, cx: &mut Context<Self>) {
        if save && let Some(settings) = &self.settings {
            let on = self.filter_on;
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::STYLES_EDIT_FILTER_TEXT_ON, SettingValue::Bool(on), cx);
            });
        }
        let value = if self.stale_text.is_empty() {
            self.choice_text()
        } else {
            self.stale_text.clone()
        };
        let list = {
            let catalogs = self.catalogs.read(cx);
            let characters = if self.filter_on {
                self.filter_text_at_open.as_str()
            } else {
                ""
            };
            let installed = catalogs.families_with(&self.project_fonts, characters);
            catalogs.catalog_view_of(self.choice.unwrap_or(usize::MAX), &value, &installed)
        };
        self.fonts.update(cx, |f, cx| f.set_fonts(list, cx));
        cx.notify();
    }

    fn choice_text(&self) -> String {
        self.choice
            .and_then(|i| self.choices.get(i))
            .cloned()
            .unwrap_or_default()
    }

    fn catalogs_changed(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::take(&mut self.choices);
        self.choices = self.catalogs.read(cx).catalog_choices(cx);
        match self.choice {
            Some(sel) if sel >= self.choices.len() => {
                let names = self.catalogs.read(cx).catalog_names();
                let was = before.get(sel).cloned().unwrap_or_default();
                let mut text = if self.stale_text.is_empty() {
                    was.clone()
                } else {
                    self.stale_text.clone()
                };
                let mut c = Some(sel);
                if names.is_empty() {
                    c = None;
                } else if !was.is_empty() {
                    let mut at = sel;
                    if at >= names.len() {
                        at = 0;
                        text = names[0].clone();
                    }
                    if was != names[at] {
                        at = names.iter().position(|n| *n == was).unwrap_or(0);
                        text = names[at].clone();
                    }
                    c = Some(at);
                }
                self.choice = c;
                let matches = c.and_then(|i| self.choices.get(i)) == Some(&text);
                self.stale_text = if matches { String::new() } else { text };
            }
            _ => self.stale_text.clear(),
        }
        self.change_catalog(false, cx);
        self.catalogs.update(cx, |c, cx| c.save_if_dirty(cx));
    }

    fn collected_into(&mut self, catalog: &str, cx: &mut Context<Self>) {
        if catalog.is_empty() {
            return;
        }
        let lower = catalog.to_lowercase();
        let (choices, at) = {
            let catalogs = self.catalogs.read(cx);
            let at = catalogs
                .catalog_names()
                .iter()
                .position(|n| n.to_lowercase() == lower);
            (catalogs.catalog_choices(cx), at)
        };
        self.choices = choices;
        self.choice = at.map(|i| i + 2);
        self.stale_text.clear();
        self.change_catalog(false, cx);
    }

    fn toggle_popup(&mut self, popup: BarPopup, cx: &mut Context<Self>) {
        self.popup = (self.popup != Some(popup)).then_some(popup);
        if self.popup == Some(BarPopup::Add) {
            self.add_target = self.fonts.read(cx).font_name().to_owned();
        }
        cx.notify();
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    fn choice_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let anchor = self.choice_bounds.get()?;
        let bar = cx.entity().downgrade();
        let dismiss = bar.clone();
        let items: Vec<SharedString> = self
            .choices
            .iter()
            .cloned()
            .map(SharedString::from)
            .collect();
        Some(
            ComboPopupList::new("font-catalog-choice-popup", anchor, items, self.choice)
                .on_select(move |index, _, cx| {
                    bar.update(cx, |this, cx| {
                        this.popup = None;
                        this.choice = Some(index);
                        this.stale_text.clear();
                        this.change_catalog(false, cx);
                    })
                    .ok();
                })
                .on_dismiss(move |_, cx| {
                    dismiss.update(cx, |this, cx| this.close_popup(cx)).ok();
                })
                .into_any_element(),
        )
    }

    fn add_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let family = self.add_target.clone();
        let names = self.catalogs.read(cx).catalog_names();
        let c = ControlColours::active(cx);
        let mut menu = popup_frame("font-catalog-bar-add-menu", cx).min_w(px(200.0));
        if names.is_empty() {
            menu = menu.child(
                menu_row("font-catalog-bar-no-catalogues", false, cx)
                    .pl(px(32.0))
                    .child(tr(cx, "fonts-no-catalogues-yet")),
            );
        }
        for (index, name) in names.into_iter().enumerate() {
            let checked = self.catalogs.read(cx).is_font_in_catalog(&name, &family);
            let family = family.clone();
            let catalog = name.clone();
            menu = menu.child(
                menu_row(("font-catalog-bar-add-item", index), true, cx)
                    .child(
                        div()
                            .w(px(14.0))
                            .when(checked, |el| el.child(check_glyph(rgba(c.text)))),
                    )
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_popup(cx);
                        this.catalogs.update(cx, |cats, cx| {
                            if checked {
                                cats.remove_font_from_catalog(&catalog, &family, cx);
                            } else {
                                cats.add_font_to_catalog(&catalog, &family, cx);
                            }
                        });
                    })),
            );
        }
        let icon_row = |id: &'static str, icon: &str, text: String, window: &Window, cx: &App| {
            menu_row(id, true, cx)
                .pl(px(26.0))
                .when_some(
                    icon_element(icon, 16.0, c.text, false, window, cx),
                    |el, i| el.child(i),
                )
                .child(text)
        };
        menu.child(menu_separator(cx))
            .child(
                icon_row(
                    "font-catalog-bar-new-catalogue",
                    "add",
                    tr(cx, "fonts-new-catalogue-90b076cb"),
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_popup(cx);
                    let family = this.fonts.read(cx).font_name().to_owned();
                    crate::catalog_window_view::start_new_font_catalog(family, cx);
                })),
            )
            .child(
                icon_row(
                    "font-catalog-bar-from-subtitles",
                    "fonts-from-subtitles",
                    tr(cx, "fonts-add-fonts-from-subtitles-4fbe3f2c"),
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_popup(cx);
                    let bar = cx.entity().downgrade();
                    crate::from_subtitles_view::open_fonts_from_subtitles_then(
                        String::new(),
                        Some(Rc::new(move |catalog: String, cx: &mut App| {
                            bar.update(cx, |this, cx| this.collected_into(&catalog, cx))
                                .ok();
                        })),
                        cx,
                    );
                })),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_popup(cx)))
            .into_any_element()
    }
}

impl Render for FontCatalogBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let display = if self.stale_text.is_empty() {
            self.choice_text()
        } else {
            self.stale_text.clone()
        };
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let rtl = dir.is_rtl();
        let open = self.popup == Some(BarPopup::Choice);
        let add_open = self.popup == Some(BarPopup::Add);
        let recorder = self.choice_bounds.clone();
        let chevron = rgba(if open { c.text } else { c.muted });
        let face_base = if open { c.select } else { c.raised };
        let face_hover = over(c.hover, Some(face_base));
        let face_down = over(c.pressed, Some(face_base));
        let face_border = if open { c.accent } else { c.field_border() };
        let face_hover_border = if open {
            c.accent
        } else {
            c.field_border_hover()
        };
        let face_focus = control_focus(&"font-catalog-choice".into(), None, true, window, cx);
        let face_ring =
            tab_focused(&face_focus, window, cx).then(|| focus_outline(PILL_RADIUS, 1.0, &c));
        let face = div()
            .id("font-catalog-choice")
            .role(accesskit::Role::ComboBox)
            .aria_label(tr(cx, "fonts-font-catalogues"))
            .aria_value(display.clone())
            .aria_expanded(open)
            .track_focus(&face_focus)
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .w_full()
            .min_w_0()
            .h(px(CONTROL_HEIGHT))
            .rounded_full()
            .bg(rgba(face_base))
            .border_1()
            .border_color(rgba(face_border))
            .ps_for(dir, px(10.0))
            .pe_for(dir, px(26.0))
            .text_color(rgba(c.text))
            .cursor_pointer()
            .hover(move |s| s.bg(rgba(face_hover)).border_color(rgba(face_hover_border)))
            .active(move |s| s.bg(rgba(face_down)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if !event.is_held
                    && !event.keystroke.modifiers.modified()
                    && matches!(event.keystroke.key.as_str(), "enter" | "space" | "down")
                {
                    this.toggle_popup(BarPopup::Choice, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(open, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(display),
            )
            .child(
                canvas(
                    move |bounds, _, _| recorder.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        let x = if rtl {
                            bounds.origin.x + px(9.0)
                        } else {
                            bounds.origin.x + bounds.size.width - px(19.0)
                        };
                        let at = Bounds::new(
                            point(x, bounds.origin.y + (bounds.size.height - px(5.0)) / 2.0),
                            gpui::size(px(10.0), px(5.0)),
                        );
                        paint_chevron(window, at, open, chevron);
                    },
                )
                .absolute()
                .top(px(-1.0))
                .bottom(px(-1.0))
                .left(px(-1.0))
                .right(px(-1.0)),
            )
            .children(face_ring)
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if !matches!(event, ClickEvent::Keyboard(_)) {
                    this.toggle_popup(BarPopup::Choice, cx);
                }
            }));
        let choice_popup = open.then(|| self.choice_popup(cx)).flatten();
        let add_menu = add_open.then(|| self.add_menu(window, cx));
        let bar = cx.entity().downgrade();
        let add = {
            let bar = bar.clone();
            bar_pill_button(
                BarPillSpec {
                    id: "font-catalog-add",
                    icon: "add",
                    label: tr(cx, "fonts-add"),
                    tip: Some(tr(cx, "fonts-adds-fonts-to-an-existing")),
                    active: add_open,
                    toggle: false,
                },
                &c,
                window,
                cx,
                move |_, cx| {
                    let _ = bar.update(cx, |this, cx| this.toggle_popup(BarPopup::Add, cx));
                },
            )
        };
        let manage = {
            let bar = bar.clone();
            bar_pill_button(
                BarPillSpec {
                    id: "font-catalog-manage",
                    icon: "font-catalogs",
                    label: tr(cx, "fonts-manage"),
                    tip: Some(tr(cx, "fonts-manages-font-catalogues")),
                    active: false,
                    toggle: false,
                },
                &c,
                window,
                cx,
                move |_, cx| {
                    let family = bar
                        .read_with(cx, |this, cx| this.fonts.read(cx).font_name().to_owned())
                        .unwrap_or_default();
                    crate::catalog_window_view::open_font_catalogs(Some(family), cx);
                },
            )
        };
        let filter = bar_pill_button(
            BarPillSpec {
                id: "font-filter",
                icon: "filter",
                label: tr(cx, "fonts-filters-fonts-to-those-containing"),
                tip: None,
                active: self.filter_on,
                toggle: true,
            },
            &c,
            window,
            cx,
            move |_, cx| {
                let _ = bar.update(cx, |this, cx| {
                    this.filter_on = !this.filter_on;
                    this.change_catalog(true, cx);
                });
            },
        );
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(BAR_SPACING))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .child(face)
                    .children(choice_popup),
            )
            .child(below(add, add_menu))
            .child(manage)
            .child(filter)
    }
}

struct FontsUiCatalogBarProvider;

impl FontCatalogBarProvider for FontsUiCatalogBarProvider {
    fn build(&self, _window: &mut Window, cx: &mut App) -> FontCatalogBarHandle {
        let catalogs = cx
            .try_global::<crate::FontCatalogsHandle>()
            .map(|h| h.0.clone())
            .expect("register_fonts_ui sets FontCatalogsHandle before the bar provider");
        let settings = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
        let fonts = cx.new(|_| FontCatalogBarFonts::default());
        let view = cx.new(|cx| FontCatalogBarView::new(catalogs, settings, fonts.clone(), cx));
        FontCatalogBarHandle {
            view: view.into(),
            fonts,
        }
    }
}

pub(crate) fn register_catalog_bar_provider(cx: &mut App) {
    hikari_shell::register_font_catalog_bar_provider(FontsUiCatalogBarProvider, cx);
}

#[cfg(test)]
mod tests {
    use gpui::{Keystroke, TestAppContext};
    use hikari_fonts::FontServicePort;
    use hikari_i18n::I18n;
    use hikari_seams::NoopFontResolver;
    use hikari_shell::{I18nEntity, ensure_theme_initialized};

    use super::*;
    use crate::FallbackFontService;

    #[gpui::test]
    fn keyboard_activation_toggles_bar_controls_once_and_ignores_held_keys(
        cx: &mut TestAppContext,
    ) {
        let dir =
            std::env::temp_dir().join(format!("hikari-catalog-bar-kb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let service: Arc<dyn FontServicePort> =
            Arc::new(FallbackFontService::new(Arc::new(NoopFontResolver)));

        cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
        });

        let (bar, cx) = cx.add_window_view(|_, cx| {
            let catalogs =
                cx.new(|cx| FontCatalogsEntity::new(dir.clone(), service, None, None, None, cx));
            let fonts = cx.new(|_| FontCatalogBarFonts::default());
            FontCatalogBarView::new(catalogs, None, fonts, cx)
        });
        cx.run_until_parked();

        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();

        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: true,
            prefer_character_input: false,
            numpad: false,
        });
        assert!(bar.read_with(cx, |v, _| v.popup.is_none()));

        cx.simulate_keystrokes("enter");
        assert!(bar.read_with(cx, |v, _| v.popup == Some(BarPopup::Choice)));
        bar.update(cx, |v, cx| v.close_popup(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();

        cx.simulate_keystrokes("space");
        assert!(bar.read_with(cx, |v, _| v.popup == Some(BarPopup::Choice)));
        bar.update(cx, |v, cx| v.close_popup(cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.focus_next(cx);
            window.focus_next(cx);
        });
        cx.run_until_parked();
        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
            is_held: true,
            prefer_character_input: false,
            numpad: false,
        });
        assert!(bar.read_with(cx, |v, _| v.popup.is_none()));
        cx.simulate_keystrokes("enter");
        assert!(bar.read_with(cx, |v, _| v.popup == Some(BarPopup::Add)));
        cx.simulate_keystrokes("space");
        assert!(bar.read_with(cx, |v, _| v.popup.is_none()));

        cx.update(|window, cx| {
            window.focus_next(cx);
            window.focus_next(cx);
        });
        cx.run_until_parked();

        assert!(!bar.read_with(cx, |v, _| v.filter_on));
        cx.simulate_keystrokes("space");
        assert!(bar.read_with(cx, |v, _| v.filter_on));

        cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse("space").unwrap(),
            is_held: true,
            prefer_character_input: false,
            numpad: false,
        });
        assert!(bar.read_with(cx, |v, _| v.filter_on));

        cx.simulate_keystrokes("enter");
        assert!(!bar.read_with(cx, |v, _| v.filter_on));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
