use std::sync::Arc;

use gpui::App;
use hikari_panel_workspace::app_log;
use hikari_shell::{
    BarCommand, InlineBarAction, InlineBarSeverity, InlineBarSpec, PanelAction, PushButtonKind,
    ToastButton, ToastHandle, ToastHostEvent, ToastLevel, inline_bar_order,
    menu_ids::VIEW_LAYOUT_RESTORE_PREVIOUS, register_inline_bar_source, request_panel,
};

use super::commands::VIEW_LAYOUT_DISMISS_NOTICE;
use super::{Panels, has_backup, ids, in_main_window, is_locked, set_locked};

pub(super) fn register_layout_bar(cx: &mut App) {
    register_inline_bar_source(
        inline_bar_order::LAYOUT_NOTICE,
        |_, cx| layout_bar(cx).into_iter().collect(),
        cx,
    );
}

fn layout_notice(cx: &App) -> Option<String> {
    let panels = cx.try_global::<Panels>()?;
    let i18n = panels.i18n.read(cx).runtime();
    let lines: Vec<String> = panels
        .saved
        .notices()
        .iter()
        .chain(&panels.panel_notices)
        .map(|notice| notice.text(i18n))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn layout_bar(cx: &App) -> Option<InlineBarSpec> {
    let text = layout_notice(cx)?;
    let i18n = cx.global::<Panels>().i18n.read(cx);
    let action =
        |icon_role: Option<&str>, label_ftl: &str, enabled, command: &str| InlineBarAction {
            icon_role: icon_role.map(str::to_owned),
            label: i18n.get(label_ftl).into_owned(),
            kind: PushButtonKind::Normal,
            enabled,
            command: BarCommand::new(command),
        };
    let restore = has_backup(cx).then(|| {
        action(
            Some("layout-restore"),
            "workspace-restore-the-previous-layout",
            !is_locked(cx),
            VIEW_LAYOUT_RESTORE_PREVIOUS,
        )
    });
    let dismiss = action(None, "workspace-dismiss", true, VIEW_LAYOUT_DISMISS_NOTICE);
    Some(InlineBarSpec {
        key: "layoutNotice".to_owned(),
        severity: InlineBarSeverity::Plain,
        icon_role: None,
        text,
        actions: restore.into_iter().chain([dismiss]).collect(),
        close: None,
    })
}

pub(super) fn open_log_from_toasts(cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) else {
        return;
    };
    cx.subscribe(&toasts, |_, event: &ToastHostEvent, cx| {
        if let ToastHostEvent::OpenLogRequested { entry } = event {
            if let Some(entry) = *entry {
                app_log(cx).lock().reveal(entry);
            }
            request_panel(ids::LOG, PanelAction::Show, cx);
            cx.refresh_windows();
        }
    })
    .detach();
}

pub(super) fn say_layout_is_locked(cx: &mut App) {
    if std::mem::replace(&mut cx.global_mut::<Panels>().lock_refusal_shown, true) {
        return;
    }
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) else {
        return;
    };
    let i18n = cx.global::<Panels>().i18n.read(cx);
    let title = i18n.get("workspace-layout-is-locked").into_owned();
    let text = i18n.get("workspace-unlock-it-to-move-panels").into_owned();
    let unlock = ToastButton::new(
        "workspace-unlock",
        Some(Arc::new(|cx: &mut App| {
            in_main_window(cx, |_, window, cx| set_locked(false, window, cx));
        })),
    );
    toasts.update(cx, |toasts, cx| {
        toasts.push_notice_with_actions(ToastLevel::Info, title, text, vec![unlock], cx)
    });
}
