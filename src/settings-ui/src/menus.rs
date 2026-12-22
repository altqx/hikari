use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, SharedString, Styled as _, Window, div, point,
    prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::ToolButton;
use hikari_shell::{ContextMenuSpec, LiteralMenuItem, MenuItem, show_context_menu};

use crate::panel::SettingsPanelView;

const RESET: &str = "settings-reset";
const COPY_ID: &str = "settings-copy-id";
const COPY_LINK: &str = "settings-copy-link";
const OPEN_FILE: &str = "settings-open-file";
const RESET_PAGE: &str = "settings-reset-page";
const ADD_TOKEN: &str = "settings-add-token";
const MODIFIED: &str = "@modified";
const FLASH: Duration = Duration::from_millis(2050);

/// Where a menu button was drawn, so its menu opens below it.
#[derive(Clone, Default)]
pub(crate) struct ButtonBounds(Rc<Cell<Option<Bounds<Pixels>>>>);

impl ButtonBounds {
    pub(crate) fn around(&self, button: ToolButton) -> gpui::Div {
        let bounds = self.0.clone();
        div()
            .flex_shrink_0()
            .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
            .child(button)
    }

    fn open(&self, spec: ContextMenuSpec, window: &mut Window, cx: &mut App) {
        let spec = match self.0.get() {
            Some(bounds) => spec.below(bounds),
            None => spec,
        };
        show_context_menu(window, cx, spec);
    }
}

fn origin() -> Point<Pixels> {
    point(px(0.0), px(0.0))
}

/// The search text after a filter such as `@modified` lost its last character: without the filter.
pub(crate) fn without_broken_filter(before: &str, after: &str) -> Option<String> {
    let at = before
        .char_indices()
        .zip(after.chars().map(Some).chain(std::iter::repeat(None)))
        .find(|((_, old), new)| Some(*old) != *new)
        .map(|((at, _), _)| at)?;
    let removed = before[at..].chars().next()?;
    let rest = &before[at + removed.len_utf8()..];
    if after[at..] != *rest {
        return None;
    }
    let upto = &before[..at + removed.len_utf8()];
    let filter = upto.strip_suffix(' ').unwrap_or(upto);
    let start = filter.rfind(' ').map_or(0, |space| space + 1);
    let name = filter[start..].strip_prefix('@')?;
    let name = name.split_once(':').map_or(name, |(name, _)| name);
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase()))
        .then(|| format!("{}{rest}", &before[..start]))
}

impl SettingsPanelView {
    fn menu_row(
        &self,
        id: &'static str,
        text: &str,
        icon: &'static str,
        cx: &App,
    ) -> LiteralMenuItem {
        LiteralMenuItem::new(id, self.tr(text, cx))
            .icon(icon)
            .enabled(true)
    }

    /// The row's ⋯ button: drawn while the pointer is on the row or the button has the focus.
    pub(crate) fn row_menu_button(
        &mut self,
        setting: &str,
        settings: &[String],
        label: SharedString,
        shown: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self
            .menu_focus
            .entry(setting.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let mut args = FluentArgs::new();
        args.set("arg1", label.to_string());
        let name = self.i18n.read(cx).format("options-options", &args);
        let bounds = ButtonBounds::default();
        let shown = shown || focus.is_focused(window);
        let opened = bounds.clone();
        let (id, settings) = (setting.to_owned(), settings.to_vec());
        let button = ToolButton::new(format!("setting-more-{setting}"), "menu-more", name)
            .track_focus(&focus)
            .on_click(cx.listener(move |this, _, window, cx| {
                let spec = this.row_menu(&id, &settings, cx);
                opened.open(spec, window, cx);
            }));
        bounds
            .around(button)
            .absolute()
            .right_0()
            .top(px(-4.0))
            .when(!shown, |el| el.opacity(0.0))
            .into_any_element()
    }

    fn row_menu(
        &self,
        setting: &str,
        settings: &[String],
        cx: &mut Context<Self>,
    ) -> ContextMenuSpec {
        let modified = self.settings.read(cx).modified_setting_ids(WindowId::YOURS);
        let changed = settings.iter().any(|id| modified.contains(&id.as_str()));
        let items: Vec<MenuItem> = vec![
            self.menu_row(RESET, "options-reset-5acca524", "restore-default", cx)
                .enabled(changed)
                .into(),
            self.menu_row(COPY_ID, "options-copy-setting-id", "edit-copy", cx)
                .into(),
            self.menu_row(COPY_LINK, "options-copy-link", "link", cx)
                .into(),
            self.menu_row(OPEN_FILE, "options-open-settings-file", "folder-open", cx)
                .into(),
        ];
        let panel = cx.weak_entity();
        let (setting, settings) = (setting.to_owned(), settings.to_vec());
        ContextMenuSpec::new(origin(), items).on_activate(move |chosen, _, _, cx| {
            let copied = match chosen {
                COPY_ID => setting.clone(),
                COPY_LINK => format!("hikarisub://settings/{setting}"),
                _ => {
                    let _ = panel.update(cx, |this, cx| match chosen {
                        RESET => this.reset_shown(&settings, cx),
                        _ => this.open_settings_file(cx),
                    });
                    return true;
                }
            };
            cx.write_to_clipboard(ClipboardItem::new_string(copied));
            true
        })
    }

    pub(crate) fn reset_shown(&mut self, settings: &[String], cx: &mut Context<Self>) {
        for id in settings {
            self.show_stored_value(id);
            self.reset_setting(id, cx);
        }
    }

    pub(crate) fn open_page_menu(
        &mut self,
        page: String,
        title: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reset = self.menu_row(
            RESET_PAGE,
            "options-reset-page-c4c0bc83",
            "restore-default",
            cx,
        );
        let panel = cx.weak_entity();
        let spec =
            ContextMenuSpec::new(at, vec![reset.into()]).on_activate(move |_, _, window, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.ask_reset_page(page.clone(), &title, window, cx);
                });
                true
            });
        show_context_menu(window, cx, spec);
    }

    fn ask_reset_page(
        &mut self,
        page: String,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut args = FluentArgs::new();
        args.set("arg1", title.to_owned());
        let question = self
            .i18n
            .read(cx)
            .format("options-reset-the-settings-on-to", &args);
        let [heading, reset, cancel] = [
            "options-reset-page-129ec0be",
            "options-reset-page-129ec0be",
            "options-cancel",
        ]
        .map(|id| self.tr(id, cx));
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("{heading}\n\n{question}"),
            None,
            &[&*reset, &*cancel],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.show_stored_values();
                    this.reset_page(&page, cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn filter_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let bounds = ButtonBounds::default();
        let opened = bounds.clone();
        let button = ToolButton::new("settings-filter", "filter", self.tr("options-filter", cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                let spec = this.filter_menu(cx);
                opened.open(spec, window, cx);
            }));
        bounds.around(button).into_any_element()
    }

    fn filter_menu(&self, cx: &mut Context<Self>) -> ContextMenuSpec {
        let filter = |label: String, icon: &'static str, token: String| -> MenuItem {
            let mut row = LiteralMenuItem::new(ADD_TOKEN, label)
                .icon(icon)
                .enabled(true);
            row.args = token.into();
            row.into()
        };
        let mut plugins: Vec<(&str, &str)> = self
            .plugin_rows()
            .iter()
            .map(|row| (row.plugin.as_str(), row.plugin_name.as_str()))
            .collect();
        plugins.dedup();
        let plugins: Vec<MenuItem> = plugins
            .into_iter()
            .map(|(id, name)| filter(name.to_owned(), "plugins", format!("@plugin:{id}")))
            .collect();
        let modified = self.tr("options-modified", cx).to_string();
        let items = vec![
            filter(modified, "document-modified", MODIFIED.to_owned()),
            MenuItem::submenu("settings-filter-plugin", "options-plugin", plugins)
                .submenu_icon("plugins"),
        ];
        let panel = cx.weak_entity();
        ContextMenuSpec::new(origin(), items).on_activate(move |_, token, window, cx| {
            if let Some(token) = token.as_str() {
                let _ = panel.update(cx, |this, cx| this.add_filter(token, window, cx));
            }
            true
        })
    }

    fn add_filter(&mut self, token: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search_field.clone() else {
            return;
        };
        let text = search.read(cx).value().to_string();
        if text.split(' ').any(|word| word == token) {
            return;
        }
        let text = format!("{} ", format!("{token} {}", text.trim()).trim());
        search.update(cx, |search, cx| {
            search.set_value(text.clone(), window, cx);
            search.focus(window, cx);
        });
        self.set_search_query(text, cx);
    }

    /// Lights the row of `setting` up for a moment.
    pub(crate) fn flash_row(&mut self, setting: &str, cx: &mut Context<Self>) {
        self.flashed_row = Some(setting.to_owned());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |this, cx| {
                this.flashed_row = None;
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::without_broken_filter;

    #[test]
    fn backspace_takes_a_whole_filter_and_only_a_filter() {
        for (before, after, left) in [
            ("@modified ", "@modified", Some("")),
            ("@modified font", "@modifiedfont", Some("font")),
            ("size @plugin:blur ", "size @plugin:blur", Some("size ")),
            ("é @modified", "é @modifie", Some("é ")),
            ("font", "fon", None),
            ("mail@modified", "mail@modifie", None),
            ("@", "", None),
            ("@modified x", "@modified xy", None),
            ("@modified font", "", None),
        ] {
            assert_eq!(
                without_broken_filter(before, after).as_deref(),
                left,
                "{before:?}"
            );
        }
    }
}
