use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, Div, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
    px,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_i18n::FluentArgs;
use hikari_settings::{
    SettingLink, catalogue_label, catalogue_page_of, catalogue_projectable, catalogue_section_of,
};
use hikari_shell::controls::{ControlColours, rgba};
use hikari_shell::{SettingsTab, context_menu_for};

use crate::catalogue_text;
use crate::column::Anchor;
use crate::panel::SettingsPanelView;
use crate::typed_fields::save_on_empty_click;

const FADE: Duration = Duration::from_secs(2);
const FLASH: Duration = Duration::from_millis(2050);
const SEARCH_SETTLE: Duration = Duration::from_millis(150);

#[derive(Clone)]
pub(crate) struct RowFocus {
    row: FocusHandle,
    controls: FocusHandle,
    pub(crate) more: FocusHandle,
}

impl RowFocus {
    pub(crate) fn around_controls(&self, controls: Div, cx: &Context<SettingsPanelView>) -> Div {
        controls
            .track_focus(&self.controls)
            .on_any_mouse_down(save_on_empty_click(cx.weak_entity()))
    }

    fn focus_first_control(&self, window: &mut Window, cx: &mut App) {
        let before = window.focused(cx);
        window.focus(&self.controls, cx);
        window.focus_next(cx);
        let found = !self.controls.is_focused(window) && self.controls.contains_focused(window, cx);
        if found {
            return;
        }
        match before {
            Some(before) => window.focus(&before, cx),
            None => window.blur(cx),
        }
    }
}

/// The lit row; `count` starts the fade again when a link leads to the same row twice.
pub(crate) struct Flash {
    setting: String,
    count: usize,
    _end: Task<()>,
}

fn around_row() -> Div {
    div()
        .absolute()
        .top(px(-4.0))
        .bottom(px(-4.0))
        .left(px(-8.0))
        .right(px(-8.0))
        .rounded(px(2.0))
}

fn fading_light(count: usize, c: &ControlColours) -> AnyElement {
    let select = rgba(c.select);
    around_row()
        .with_animation(
            ("settings-row-flash", count),
            Animation::new(FADE),
            move |el, done| {
                let mut fill = select;
                fill.a *= 1.0 - done;
                el.bg(fill)
            },
        )
        .into_any_element()
}

fn announce(text: String, cx: &mut App) {
    if let Some(host) = cx
        .try_global::<AnnouncementHostHandle>()
        .map(|handle| handle.0.clone())
    {
        host.update(cx, |host, cx| host.announce_polite(text, cx));
    }
}

impl SettingsPanelView {
    fn a_project_can_set(&self, setting: &str, cx: &App) -> bool {
        if setting.is_empty() || catalogue_projectable(setting) {
            return true;
        }
        self.find_external_setting(setting, cx)
            .is_some_and(|(page, _)| {
                self.external_page_metas(cx)
                    .iter()
                    .any(|meta| meta.id.as_str() == page && meta.supports_project_tab)
            })
    }

    /// Follows a parsed `hikarisub://settings` link to its row. One that asks for a Project that
    /// can't be shown opens the Yours tab with a note.
    pub fn open_link(&mut self, link: &SettingLink, cx: &mut Context<Self>) {
        self.show_search("", cx);
        let has_project = self.page_state.read(cx).project_root.is_some();
        let on_project = link.project && has_project && self.a_project_can_set(&link.setting, cx);
        self.landing_note = (link.project && !on_project).then(|| {
            if has_project {
                let mut args = FluentArgs::new();
                args.set("arg1", link.setting.clone());
                let i18n = self.i18n.read(cx);
                i18n.format("options-a-project-can-t-set-06448a36", &args)
                    .into()
            } else {
                self.tr("options-this-window-has-no-project", cx)
            }
        });
        self.set_tab(
            if on_project {
                SettingsTab::Project
            } else {
                SettingsTab::Yours
            },
            cx,
        );
        if !link.setting.is_empty() && !self.go_to_setting(&link.setting, cx) {
            self.show_search(&link.setting, cx);
        }
    }

    /// Scrolls to the row of `setting`, or to the section of that name; false when no page has it.
    pub(crate) fn go_to_setting(&mut self, setting: &str, cx: &mut Context<Self>) -> bool {
        let section = catalogue_section_of(setting);
        let page = catalogue_page_of(setting);
        if !page.is_empty() {
            self.active_page = page.to_owned();
            self.active_section = (!section.is_empty()).then(|| section.to_owned());
        } else if let Some((page, section)) = self.find_external_setting(setting, cx) {
            self.active_page = page;
            self.active_section = Some(section);
        } else if self.external_page_of_section(setting, cx).is_some() {
            self.select_section(setting, cx);
            return true;
        } else if let Some(section) = self.resolve_legacy_section_alias(setting, cx) {
            self.select_section(section, cx);
            return true;
        } else {
            return false;
        }
        self.expanded_pages.insert(self.active_page.clone());
        self.column.go_to(if section.is_empty() {
            Anchor::Page(self.active_page.clone())
        } else {
            Anchor::Row(setting.to_owned())
        });
        let focus_section = self.active_section.clone();
        self.page_state.update(cx, |state, cx| {
            state.focus_section = focus_section;
            state.focus_setting = Some(setting.to_owned());
            cx.notify();
        });
        cx.notify();
        true
    }

    /// Lights up the row scrolled to, focuses its first control and reads its name out.
    pub(crate) fn land_on_row(
        &mut self,
        setting: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.column.row_bounds.get().is_none() {
            return;
        }
        let count = self.flash.as_ref().map_or(0, |flash| flash.count + 1);
        self.flash = Some(Flash {
            setting: setting.to_owned(),
            count,
            _end: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FLASH).await;
                let _ = this.update(cx, |this, cx| {
                    this.flash = None;
                    cx.notify();
                });
            }),
        });
        self.row_focus(setting, cx).focus_first_control(window, cx);
        let name = {
            let i18n = self.i18n.read(cx);
            let tr = |id: &'static str| catalogue_text(i18n.runtime(), id);
            catalogue_label(setting, &tr)
        };
        announce(name, cx);
    }

    pub(crate) fn row_focus(&mut self, key: &str, cx: &mut Context<Self>) -> RowFocus {
        if let Some(focus) = self.row_focus.get(key) {
            return focus.clone();
        }
        let focus = RowFocus {
            row: cx.focus_handle(),
            controls: cx.focus_handle(),
            more: cx.focus_handle(),
        };
        self.row_focus.insert(key.to_owned(), focus.clone());
        focus
    }

    /// The key of the row that holds the focus.
    pub(crate) fn focused_row(&self, window: &Window, cx: &App) -> Option<&str> {
        self.row_focus
            .iter()
            .find(|(_, focus)| focus.row.contains_focused(window, cx))
            .map(|(key, _)| key.as_str())
    }

    fn row_menu_open(&self, key: &str, window: &Window, cx: &App) -> bool {
        self.open_row_menu.as_deref() == Some(key)
            && context_menu_for(window.window_handle().window_id(), cx)
                .is_some_and(|menu| menu.read(cx).is_open())
    }

    /// Whether the row's ⋯ button is drawn.
    pub(crate) fn row_in_use(&self, key: &str, window: &Window, cx: &App) -> bool {
        self.hovered_row.as_deref() == Some(key)
            || self
                .row_focus
                .get(key)
                .is_some_and(|focus| focus.row.contains_focused(window, cx))
            || self.row_menu_open(key, window, cx)
    }

    /// A setting row on either tab: its light under the pointer and after a link, around `body`.
    pub(crate) fn render_row_around(
        &mut self,
        key: String,
        body: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let focus = self.row_focus(&key, cx);
        self.column.place_row(&key);
        let light = self
            .flash
            .as_ref()
            .filter(|flash| flash.setting == key)
            .map(|flash| fading_light(flash.count, &c));
        let landing = (self.column.wanted_row() == Some(key.as_str()))
            .then(|| self.column.row_bounds.clone());
        let lit = self.hovered_row.as_ref() == Some(&key) || self.row_menu_open(&key, window, cx);
        div()
            .when_some(landing, |el, bounds| {
                el.on_children_prepainted(move |children, _, _| {
                    bounds.set(children.last().copied());
                })
            })
            .id(SharedString::from(format!("setting-row-{key}")))
            .relative()
            .track_focus(&focus.row)
            .on_any_mouse_down(save_on_empty_click(cx.weak_entity()))
            .child(around_row().when(lit, |el| el.bg(rgba(c.raised))))
            .children(light)
            .on_hover(cx.listener(move |this, hovering: &bool, _, cx| {
                this.set_hovered_row(hovering.then(|| key.clone()), cx);
            }))
            .child(body.relative())
            .into_any_element()
    }

    /// Puts `text` into the search field and searches for it.
    pub(crate) fn show_search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search_text_due = Some(text.to_owned());
        self.set_search_query(text, cx);
    }

    pub(crate) fn fill_search_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search_field.clone() else {
            return;
        };
        if let Some(text) = self.search_text_due.take() {
            search.update(cx, |search, cx| search.set_value(text, window, cx));
        }
    }

    pub(crate) fn announce_search_result(&mut self, cx: &mut Context<Self>) {
        if self.search_result().is_none() {
            self.search_announcement = None;
            return;
        }
        self.search_announcement = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                let Some(found) = this.search_result() else {
                    return;
                };
                let text = this.no_results(cx).unwrap_or_else(|| {
                    let mut args = FluentArgs::new();
                    args.set("count", found.count as i64);
                    this.i18n.read(cx).format("options-setting-s-match", &args)
                });
                announce(text, cx);
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext, size};
    use hikari_settings::{CATALOGUE_ROWS, Defaults, ids};
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn a_link_leaves_the_search_and_focuses_its_row(cx: &mut TestAppContext) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (panel, cx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));
        cx.simulate_resize(size(px(960.0), px(500.0)));
        let link = |setting: &str| SettingLink {
            setting: setting.to_owned(),
            project: false,
        };

        panel.update(cx, |panel, cx| {
            panel.set_search_query("zoom", cx);
            panel.open_link(&link(ids::AUTOSAVE_INTERVAL_SECONDS), cx);
            assert_eq!(panel.search_query(), "");
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.activate_window();
            panel.update(cx, |panel, cx| {
                panel.land_on_row(ids::AUTOSAVE_INTERVAL_SECONDS, window, cx);
                let focus = panel.row_focus(ids::AUTOSAVE_INTERVAL_SECONDS, cx);
                assert!(focus.controls.contains_focused(window, cx));
                assert!(!focus.controls.is_focused(window));
            });
        });

        panel.update(cx, |panel, cx| {
            panel.open_link(&link("no.such.setting"), cx);
            assert_eq!(panel.search_query(), "no.such.setting");
        });
    }

    #[gpui::test]
    fn a_project_link_opens_the_project_tab_only_where_the_project_can_set_it(
        cx: &mut TestAppContext,
    ) {
        let row = |projectable: bool| {
            CATALOGUE_ROWS
                .iter()
                .map(|row| row.setting)
                .find(|setting| catalogue_projectable(setting) == projectable)
                .expect("both kinds exist")
        };
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        let no_project = "This window has no project, so the link opens the Yours tab.";
        let not_settable = format!(
            "A project can’t set “{}”, so it opens on the Yours tab.",
            row(false)
        );
        let unknown_note = "A project can’t set “no.such”, so it opens on the Yours tab.";
        let cases = [
            (None, row(true), SettingsTab::Yours, no_project, ""),
            (Some("/p"), row(true), SettingsTab::Project, "", ""),
            (
                Some("/p"),
                row(false),
                SettingsTab::Yours,
                not_settable.as_str(),
                "",
            ),
            (Some("/p"), "", SettingsTab::Project, "", ""),
            (
                Some("/p"),
                "no.such",
                SettingsTab::Yours,
                unknown_note,
                "no.such",
            ),
        ];
        for (root, setting, tab, note, search) in cases {
            panel.update(cx, |panel, cx| {
                panel.set_project_root(root.map(std::path::PathBuf::from), cx);
                let link = SettingLink {
                    setting: setting.to_owned(),
                    project: true,
                };
                panel.open_link(&link, cx);
                let shown = panel.landing_note.clone().unwrap_or_default();
                let got = (panel.tab(cx), shown.as_ref(), panel.search_query());
                assert_eq!(got, (tab, note, search), "{root:?} {setting}");
            });
        }
    }
}
