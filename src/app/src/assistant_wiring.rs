use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div, px,
};
use hikari_dock::DockWorkspace;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogHost, DialogSpec,
    I18nHandle, PanelRegistrationStore, active_theme, colour_to_rgba,
};
use hikari_tools_ui::{
    ORIGINAL_PANEL_NAME, SHIFT_TIMES_PANEL_NAME, TIMING_ASSISTANT_COMMAND_ID,
    TRANSLATION_MODE_COMMAND_ID, open_timing_assistant, translation_mode_on,
    turn_off_translation_mode_now, turn_on_translation_mode,
};
use serde_json::json;

struct AssistantHosts {
    dock: WeakEntity<DockWorkspace>,
    dialogs: WeakEntity<DialogHost>,
}

impl Global for AssistantHosts {}

/// Lets the assistant commands show panels and ask questions in the main window.
pub fn bind_assistant_hosts(
    dock: &Entity<DockWorkspace>,
    dialogs: &Entity<DialogHost>,
    cx: &mut App,
) {
    cx.set_global(AssistantHosts {
        dock: dock.downgrade(),
        dialogs: dialogs.downgrade(),
    });
}

fn dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    cx.try_global::<AssistantHosts>()?.dock.upgrade()
}

fn show_panel(name: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(dock) = dock(cx) else {
        return false;
    };
    let catalog = dock.read(cx).catalog().clone();
    if !catalog.contains(name) {
        let (Some(factory), Some(i18n)) = (
            cx.try_global::<PanelRegistrationStore>()
                .and_then(|store| store.get(name).cloned()),
            cx.try_global::<I18nHandle>().map(|h| h.0.clone()),
        ) else {
            return false;
        };
        catalog.insert(factory.build_entry(&i18n, window, cx));
    }
    dock.update(cx, |d, cx| d.show_panel(name, window, cx).is_ok())
}

fn place_original(on: bool, window: Option<&mut Window>, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    let Some(window) = window else {
        return;
    };
    let shown = dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
    if on && !shown {
        show_panel(ORIGINAL_PANEL_NAME, window, cx);
    } else if !on && shown {
        dock.update(cx, |d, cx| {
            let _ = d.close_panel(ORIGINAL_PANEL_NAME, window, cx);
        });
    }
}

struct TurnOffBody {
    text: SharedString,
    detail: SharedString,
}

impl Render for TurnOffBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .max_w(px(480.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.text.clone()),
            )
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(self.detail.clone()),
            )
    }
}

fn confirm_turn_off(window: Option<&mut Window>, cx: &mut App) -> bool {
    let Some(dialogs) = cx
        .try_global::<AssistantHosts>()
        .and_then(|h| h.dialogs.upgrade())
    else {
        return turn_off_translation_mode_now(cx);
    };
    let (text, detail) = cx
        .try_global::<I18nHandle>()
        .map(|h| {
            let i18n = h.0.read(cx);
            (
                i18n.get("translation-turn-off-translation-mode")
                    .into_owned(),
                i18n.get("translation-each-translated-line-keeps-its")
                    .into_owned(),
            )
        })
        .unwrap_or_default();
    let body = cx.new(|_| TurnOffBody {
        text: text.into(),
        detail: detail.into(),
    });
    let window_handle = window.map(|w| w.window_handle());
    let spec = DialogSpec {
        id: "translatorModeOffConfirm".into(),
        title_ftl: "translation-translation-mode".into(),
        message: None,
        body: Some(body.into()),
        buttons: vec![
            DialogButton {
                id: "keepOn".into(),
                label_ftl: "translation-keep-it-on".into(),
                role: DialogButtonRole::Cancel,
            },
            DialogButton {
                id: "turnOff".into(),
                label_ftl: "translation-turn-off".into(),
                role: DialogButtonRole::Danger,
            },
        ],
        dismissible_with_escape: true,
        on_close: Some(Box::new(move |button, cx| {
            if button != Some("turnOff") || !turn_off_translation_mode_now(cx) {
                return;
            }
            if let Some(handle) = window_handle {
                let _ = handle.update(cx, |_, window, cx| place_original(false, Some(window), cx));
            }
        })),
    };
    dialogs.update(cx, |host, cx| host.open(spec, cx));
    true
}

/// Registers `GLOBAL_TIMING_ASSISTANT` and the `GLOBAL_TRANSLATION_MODE` toggle, which need the
/// main window's dock and dialog host.
pub fn register_assistant_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(TIMING_ASSISTANT_COMMAND_ID, |_args, window, cx| {
            let window = window.ok_or_else(|| {
                CommandError::WindowRequired(TIMING_ASSISTANT_COMMAND_ID.to_owned())
            })?;
            let shown = show_panel(SHIFT_TIMES_PANEL_NAME, window, cx);
            let opened = open_timing_assistant(window, cx);
            Ok(json!({ "panel": SHIFT_TIMES_PANEL_NAME, "shown": shown, "opened": opened }))
        });
        reg.register_handler(TRANSLATION_MODE_COMMAND_ID, |args, window, cx| {
            let confirmed = args.get("confirmed").and_then(serde_json::Value::as_bool);
            if translation_mode_on(cx) {
                if confirmed == Some(true) {
                    let off = turn_off_translation_mode_now(cx);
                    place_original(false, window, cx);
                    return Ok(json!({ "on": !off }));
                }
                let asked = confirm_turn_off(window, cx);
                return Ok(json!({ "on": true, "asked": asked }));
            }
            let on = turn_on_translation_mode(cx);
            if on {
                place_original(true, window, cx);
            }
            Ok(json!({ "on": on }))
        });
    });
}
