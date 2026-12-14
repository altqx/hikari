use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::SettingLink;
use hikari_shell::{
    ButtonRole, DialogWindowSpec, I18nHandle, SettingsHandle, SettingsTab, close_dialog_window,
    control_colours, open_dialog_window, open_dialog_window_handle, push_button,
};

use crate::panel::SettingsPanelView;

pub const SETTINGS_DIALOG_ID: &str = "settings";

/// The Settings window: search row, page tree and setting rows, then Reset all… and Close.
pub struct SettingsDialogView {
    panel: Entity<SettingsPanelView>,
    search: Entity<InputState>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SettingsDialogView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        let placeholder = i18n.read(cx).get("options-search-settings").into_owned();
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let panel_for_search = panel.clone();
        let search_sub = cx.subscribe_in(
            &search,
            window,
            move |_, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = state.read(cx).value().to_string();
                    panel_for_search.update(cx, |panel, cx| panel.set_search_query(query, cx));
                }
            },
        );
        let notify = cx.observe(&panel, |_, _, cx| cx.notify());
        search.update(cx, |state, cx| state.focus(window, cx));
        Self {
            panel,
            search,
            focus: cx.focus_handle(),
            _subscriptions: vec![search_sub, notify],
        }
    }

    pub fn panel(&self) -> &Entity<SettingsPanelView> {
        &self.panel
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        close_dialog_window(SETTINGS_DIALOG_ID, window, cx);
    }
}

impl Focusable for SettingsDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = control_colours(cx);
        let font = gpui_component::Theme::global(cx).font_family.clone();
        let font_size = crate::qt_page::body_text_px(cx);
        let (reset_all, reset_tip, close) = {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            (
                i18n.get("options-reset-all-992c28ad").into_owned(),
                i18n.get("options-resets-every-setting-but-the")
                    .into_owned(),
                i18n.get("options-close").into_owned(),
            )
        };
        let search = self.search.clone();
        let header = self.panel.update(cx, |panel, cx| {
            panel.render_qt_dialog_header(&search, window, cx)
        });
        let tabs = self
            .panel
            .update(cx, |panel, cx| panel.render_scope_tabs(cx));
        let panel_for_reset = self.panel.clone();
        div()
            .id("settings-dialog")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(c.panel)
            .text_color(c.text)
            .font_family(font)
            .text_size(font_size)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if this.panel.read(cx).open_combo.is_some() {
                        this.panel.update(cx, |p, cx| {
                            p.open_combo = None;
                            cx.notify();
                        });
                    } else {
                        this.close(window, cx);
                    }
                }
            }))
            .child(header)
            .children(tabs)
            .child(div().h(px(1.0)).flex_shrink_0().bg(c.line))
            .child(div().flex_1().min_h_0().child(self.panel.clone()))
            .child(div().h(px(1.0)).flex_shrink_0().bg(c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .h(px(49.0))
                    .flex_shrink_0()
                    .px(px(24.0))
                    .child(
                        push_button(
                            "settings-reset-all",
                            Some("restore-default"),
                            reset_all,
                            ButtonRole::Normal,
                            true,
                            window,
                            cx,
                        )
                        .tooltip(crate::qt_page::text_tooltip(reset_tip))
                        .on_click(move |_, window, cx| {
                            confirm_reset_all(panel_for_reset.clone(), window, cx);
                        }),
                    )
                    .child(
                        push_button(
                            "settings-close",
                            None,
                            close,
                            ButtonRole::Primary,
                            true,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
    }
}

fn confirm_reset_all(panel: Entity<SettingsPanelView>, window: &mut Window, cx: &mut App) {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    let title = i18n.get("options-reset-all-settings-7aabd440").into_owned();
    let text = i18n.get("options-reset-all-settings-to-their").into_owned();
    let detail = i18n
        .get("options-shortcuts-and-the-appearance-stay")
        .into_owned();
    let reset = i18n.get("options-reset-all-b4e682e5").into_owned();
    let cancel = i18n.get("options-cancel").into_owned();
    let answer = window.prompt(
        gpui::PromptLevel::Warning,
        &format!("{title}\n\n{text}"),
        Some(&detail),
        &[reset.as_str(), cancel.as_str()],
        cx,
    );
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            let _ = panel.update(cx, |panel, cx| panel.reset_all(cx));
        }
    })
    .detach();
}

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
            panel.set_tab(tab, cx);
            panel.select_page(&page_id, cx);
        })),
        cx,
    );
}

fn open_settings_with(step: Option<PanelStep>, cx: &mut App) {
    if let Some(handle) = open_dialog_window_handle(SETTINGS_DIALOG_ID, cx)
        .and_then(|h| h.downcast::<SettingsDialogView>())
    {
        let _ = handle.update(cx, |dialog, window, cx| {
            window.activate_window();
            if let Some(step) = &step {
                dialog.panel.update(cx, |panel, cx| step(panel, cx));
            }
        });
        return;
    }
    let title = cx
        .try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get("options-settings").into_owned())
        .unwrap_or_else(|| "Settings".to_owned());
    let spec = DialogWindowSpec {
        id: SETTINGS_DIALOG_ID,
        title: title.into(),
        size: size(px(960.0), px(644.0)),
        minimum: size(px(720.0), px(452.0)),
        modal: true,
        resizable: true,
    };
    open_dialog_window(
        spec,
        move |window, cx| {
            let view = cx.new(|cx| SettingsDialogView::new(window, cx));
            if let Some(step) = &step {
                let panel = view.read(cx).panel.clone();
                panel.update(cx, |panel, cx| step(panel, cx));
            }
            view
        },
        cx,
    );
}
