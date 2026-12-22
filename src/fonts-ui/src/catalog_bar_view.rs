use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, accesskit, canvas, div, point, prelude::FluentBuilder as _,
    px,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    FontCatalogBarFonts, FontCatalogBarHandle, FontCatalogBarProvider, I18nHandle, LocaleChanged,
    ProjectChanged, ProjectsHandle, SettingsEntity, SettingsHandle,
    controls::{
        ComboPopupList, ControlColours, FieldLook, ToolButton, field_frame, icon_element, over,
        paint_chevron, rgba,
    },
};
use hikari_workspace::project_file::ProjectFile;

use crate::catalogs::{FolderFonts, FontCatalogsEntity, FontCatalogsEvent};
use crate::collector_view::tr;
use crate::widgets::{below, check_glyph, menu_row, menu_separator, popup_frame};

const BAR_SPACING: f32 = 5.0;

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
    project_fonts: FolderFonts,
    _subs: Vec<Subscription>,
}

impl FontCatalogBarView {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        settings: Option<Entity<SettingsEntity>>,
        fonts: Entity<FontCatalogBarFonts>,
        cx: &mut Context<Self>,
    ) -> Self {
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
                    this.load_project_fonts(cx);
                }
                cx.notify();
            }),
        ];
        if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&projects, |this, _, event: &ProjectChanged, cx| {
                    if this.project_window == Some(event.window) {
                        this.load_project_fonts(cx);
                    }
                }),
            );
        }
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
            project_fonts: FolderFonts::default(),
            _subs: subs,
        };
        bar.reset(cx);
        bar
    }

    pub fn fonts(&self) -> &Entity<FontCatalogBarFonts> {
        &self.fonts
    }

    fn load_project_fonts(&mut self, cx: &mut Context<Self>) {
        let folders = self
            .project_window
            .and_then(|window| {
                let projects = cx.try_global::<ProjectsHandle>()?.0.read(cx);
                Some(ProjectFile::open(projects.root(window)?).font_folders())
            })
            .unwrap_or_default();
        if folders != self.project_fonts.folders {
            self.project_fonts = FolderFonts::load(folders);
            self.change_catalog(false, cx);
        }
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
        let open = self.popup == Some(BarPopup::Choice);
        let recorder = self.choice_bounds.clone();
        let chevron = rgba(c.muted);
        let down = over(c.pressed, Some(c.raised));
        let look = FieldLook {
            editing: open,
            hover_fill: Some(over(c.hover, Some(c.raised))),
            ..FieldLook::default()
        };
        let face = field_frame(look, &c)
            .id("font-catalog-choice")
            .role(accesskit::Role::ComboBox)
            .aria_label(tr(cx, "fonts-font-catalogues"))
            .aria_value(display.clone())
            .aria_expanded(open)
            .w_full()
            .bg(rgba(c.raised))
            .pl(px(8.0))
            .pr(px(26.0))
            .text_color(rgba(c.text))
            .active(move |s| s.bg(rgba(down)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(display),
            )
            .child(
                canvas(
                    move |bounds, _, _| recorder.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        let at = Bounds::new(
                            point(
                                bounds.origin.x + bounds.size.width - px(18.0),
                                bounds.origin.y + (bounds.size.height - px(5.0)) / 2.0,
                            ),
                            gpui::size(px(10.0), px(5.0)),
                        );
                        paint_chevron(window, at, false, chevron);
                    },
                )
                .absolute()
                .top(px(-1.0))
                .bottom(px(-1.0))
                .left(px(-1.0))
                .right(px(-1.0)),
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_popup(BarPopup::Choice, cx)));
        let choice_popup = open.then(|| self.choice_popup(cx)).flatten();
        let add_menu = (self.popup == Some(BarPopup::Add)).then(|| self.add_menu(window, cx));
        let add = ToolButton::new("font-catalog-add", "add", tr(cx, "fonts-add"))
            .tip(tr(cx, "fonts-adds-fonts-to-an-existing"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_popup(BarPopup::Add, cx)));
        let manage = ToolButton::new(
            "font-catalog-manage",
            "font-catalogs",
            tr(cx, "fonts-manage"),
        )
        .tip(tr(cx, "fonts-manages-font-catalogues"))
        .on_click(cx.listener(|this, _, _, cx| {
            let family = this.fonts.read(cx).font_name().to_owned();
            crate::catalog_window_view::open_font_catalogs(Some(family), cx);
        }));
        let filter = ToolButton::new(
            "font-filter",
            "filter",
            tr(cx, "fonts-filters-fonts-to-those-containing"),
        )
        .checked(self.filter_on)
        .on_click(cx.listener(|this, _, _, cx| {
            this.filter_on = !this.filter_on;
            this.change_catalog(true, cx);
        }));
        div()
            .flex()
            .flex_row()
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
            .child(below(add.into_any_element(), add_menu))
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
