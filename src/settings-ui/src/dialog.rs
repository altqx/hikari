use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, WeakEntity, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::SettingLink;
use hikari_shell::controls::{Button, ControlColours, rgba};
use hikari_shell::keymap_data::HotkeyFilterMode;
use hikari_shell::{
    AppDialog, DialogAction, DialogContent, DialogWindowSpec, I18nHandle, LocaleChanged, Modality,
    SettingsHandle, SettingsTab, dialog_body, dialog_window_handle, shell_window_of,
    show_dialog_window,
};

use crate::menus::without_broken_filter;
use crate::open_notices::warn_of_missing_conversion_style;
use crate::panel::SettingsPanelView;

pub const SETTINGS_DIALOG_ID: &str = "settings";
const NATURAL_WIDTH: f32 = 960.0;

/// The Settings window: search row, page tree and setting rows, then Reset all… and Close.
pub struct SettingsDialogView {
    panel: Entity<SettingsPanelView>,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsDialogView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let placeholder = i18n.read(cx).get("options-search-settings").into_owned();
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n.clone(), cx));
        if let Some(shell) = shell_window_of(window.window_handle().window_id(), cx) {
            panel.update(cx, |panel, cx| panel.set_shell_window(shell, cx));
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        panel.update(cx, |panel, _| panel.search_field = Some(search.clone()));
        let panel_for_search = panel.clone();
        let search_sub = cx.subscribe_in(
            &search,
            window,
            move |_, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let mut query = state.read(cx).value().to_string();
                    let before = panel_for_search.read(cx).search_query().to_owned();
                    if let Some(rest) = without_broken_filter(&before, &query) {
                        query = rest;
                        state.update(cx, |state, cx| state.set_value(query.clone(), window, cx));
                    }
                    panel_for_search.update(cx, |panel, cx| panel.set_search_query(query, cx));
                }
            },
        );
        let notify = cx.observe(&panel, |_, _, cx| cx.notify());
        let locale = cx.subscribe_in(
            &i18n,
            window,
            |this, i18n, _: &LocaleChanged, window, cx| {
                let placeholder = i18n.read(cx).get("options-search-settings").into_owned();
                this.search.update(cx, |search, cx| {
                    search.set_placeholder(placeholder, window, cx);
                });
                if let Some(handle) = dialog_window_handle(SETTINGS_DIALOG_ID, cx) {
                    let title = i18n.read(cx).get("options-settings").into_owned();
                    handle.set_title(title, cx);
                }
            },
        );
        Self {
            panel,
            search,
            _subscriptions: vec![search_sub, notify, locale],
        }
    }

    pub fn panel(&self) -> &Entity<SettingsPanelView> {
        &self.panel
    }

    /// Empties the search field when the key was pressed in it and it holds text.
    fn clear_search(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let search = self.search.read(cx);
        if search.value().is_empty() || !search.focus_handle(cx).is_focused(window) {
            return false;
        }
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.panel
            .update(cx, |panel, cx| panel.set_search_query("", cx));
        true
    }

    fn close(&self, cx: &mut Context<Self>) {
        if let Some(handle) = dialog_window_handle(SETTINGS_DIALOG_ID, cx) {
            handle.accept(cx);
        }
    }
}

impl Focusable for SettingsDialogView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for SettingsDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let font = gpui_component::Theme::global(cx).font_family.clone();
        let font_size = crate::qt_page::body_text_px(cx);
        let search = self.search.clone();
        let header = self.panel.update(cx, |panel, cx| {
            panel.render_qt_dialog_header(&search, window, cx)
        });
        let tabs = self
            .panel
            .update(cx, |panel, cx| panel.render_scope_tabs(cx));
        let body = div()
            .id("settings-dialog")
            .flex()
            .flex_col()
            .h(px(596.0))
            .flex_grow_1()
            .min_h(px(360.0))
            .text_color(rgba(c.text))
            .font_family(font)
            .text_size(font_size)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    let undone = this.clear_search(window, cx)
                        || this
                            .panel
                            .update(cx, |panel, cx| panel.undo_typing(window, cx));
                    if !undone {
                        this.close(cx);
                    }
                } else if key.key == "f" && key.modifiers.secondary(cx) {
                    cx.stop_propagation();
                    this.search
                        .update(cx, |search, cx| search.focus(window, cx));
                }
            }))
            .child(header)
            .children(tabs)
            .child(div().h(px(1.0)).flex_shrink_0().bg(rgba(c.line)))
            .child(div().flex_1().min_h_0().child(self.panel.clone()))
            .child(div().h(px(1.0)).flex_shrink_0().bg(rgba(c.line)));
        dialog_body(NATURAL_WIDTH, body)
    }
}

impl AppDialog for SettingsDialogView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.close(cx);
    }
}

impl DialogContent for SettingsDialogView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.panel.read(cx).tab(cx) == SettingsTab::Project {
            return Vec::new();
        }
        let (reset_all, reset_tip) = {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            (
                i18n.get("options-reset-all-992c28ad").into_owned(),
                i18n.get("options-resets-every-setting-but-the")
                    .into_owned(),
            )
        };
        let panel = self.panel.clone();
        vec![
            Button::new("settings-reset-all", reset_all)
                .icon("restore-default")
                .tooltip(reset_tip)
                .on_click(move |_, _, cx| panel.update(cx, SettingsPanelView::ask_reset_all))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let close = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get("options-close")
            .into_owned();
        vec![
            Button::new("settings-close", close)
                .primary()
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                .into_any_element(),
        ]
    }
}

struct OpenSettingsDialog(WeakEntity<SettingsDialogView>);

impl Global for OpenSettingsDialog {}

type PanelStep = Rc<dyn Fn(&mut SettingsPanelView, &mut Context<SettingsPanelView>)>;

/// Opens Settings as a modal window over the main window (or raises it), at `link` when given.
pub fn open_settings_dialog(link: Option<SettingLink>, cx: &mut App) {
    let step: Option<PanelStep> =
        link.map(|link| -> PanelStep { Rc::new(move |panel, cx| panel.open_link(&link, cx)) });
    open_settings_with(step, cx);
}

/// Opens Settings (or raises it) on page `page_id` of the Yours or the Project tab.
pub fn open_settings_page(page_id: &str, project: bool, cx: &mut App) {
    let page_id = page_id.to_owned();
    let tab = if project {
        SettingsTab::Project
    } else {
        SettingsTab::Yours
    };
    open_settings_with(
        Some(Rc::new(move |panel, cx| {
            panel.landing_note = None;
            panel.show_search("", cx);
            panel.set_tab(tab, cx);
            panel.select_page(&page_id, cx);
        })),
        cx,
    );
}

/// Opens Settings (or raises it) on the Shortcuts page, listing only the shortcuts of `mode`.
pub fn open_shortcut_settings(mode: HotkeyFilterMode, cx: &mut App) {
    open_settings_with(
        Some(Rc::new(move |panel, cx| panel.show_shortcuts(mode, cx))),
        cx,
    );
}

fn open_settings_with(step: Option<PanelStep>, cx: &mut App) {
    warn_of_missing_conversion_style(cx);
    let open = dialog_window_handle(SETTINGS_DIALOG_ID, cx).zip(
        cx.try_global::<OpenSettingsDialog>()
            .and_then(|open| open.0.upgrade()),
    );
    if let Some((handle, dialog)) = open {
        handle.raise(cx);
        if let Some(step) = &step {
            let panel = dialog.read(cx).panel.clone();
            panel.update(cx, |panel, cx| step(panel, cx));
        }
        return;
    }
    let title = cx
        .try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get("options-settings").into_owned())
        .unwrap_or_else(|| "Settings".to_owned());
    let mut spec = DialogWindowSpec::new(SETTINGS_DIALOG_ID, title);
    spec.modality = Modality::Window;
    spec.resizable = true;
    spec.flush = true;
    spec.footer_margin = Some(12.0);
    let shown: Rc<RefCell<Option<Entity<SettingsDialogView>>>> = Rc::default();
    let on_close: DialogAction = {
        let shown = Rc::clone(&shown);
        Rc::new(move |_, cx| {
            if let Some(view) = shown.take() {
                let panel = view.read(cx).panel.clone();
                panel.update(cx, |panel, cx| panel.save_typed_fields(cx));
            }
        })
    };
    spec.on_accept = Some(Rc::clone(&on_close));
    spec.on_reject = Some(on_close);
    show_dialog_window(
        spec,
        move |window, cx| {
            let view = cx.new(|cx| SettingsDialogView::new(window, cx));
            shown.replace(Some(view.clone()));
            cx.set_global(OpenSettingsDialog(view.downgrade()));
            if let Some(step) = &step {
                let panel = view.read(cx).panel.clone();
                panel.update(cx, |panel, cx| step(panel, cx));
            }
            view
        },
        cx,
    );
}
