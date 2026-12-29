use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, Global};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    MediaSessionHandle, SettingsHandle, ToastButton, ToastHandle, ToastLevel, WorkspaceHandle,
    dialog_host_for, menu_is_open,
};
use hikari_telemetry::star_prompt::TICK_MS;
use hikari_telemetry::{REPOSITORY_URL, StarPrompt, StarPromptConfig};

use super::dialog_window::{self, tr};
use super::local_time::local;
use super::telemetry::{self, EntitySettings};
use super::updates_ui::updates;

struct Star {
    prompt: Rc<RefCell<StarPrompt<EntitySettings>>>,
    editing: Rc<Cell<bool>>,
}

impl Global for Star {}

pub(super) fn install(cx: &mut App) {
    let Some(settings) = telemetry::settings(cx) else {
        return;
    };
    let editing = Rc::new(Cell::new(false));
    let is_editing = Rc::clone(&editing);
    let config = StarPromptConfig {
        editing: Box::new(move || is_editing.get()),
        today: Box::new(|ms| {
            let day = local(ms);
            format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
        }),
        ..StarPromptConfig::default()
    };
    let tick = Duration::from_millis(TICK_MS.unsigned_abs());
    let mut prompt = StarPrompt::new(settings, config);
    if first_run(cx) {
        prompt.quiet_run();
    }
    cx.set_global(Star {
        prompt: Rc::new(RefCell::new(prompt)),
        editing,
    });
    telemetry::sync_settings(cx);
    cx.intercept_keystrokes(|_, _, cx| {
        if let Some(star) = cx.try_global::<Star>() {
            star.prompt.borrow_mut().key_pressed();
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        if let Some(star) = cx.try_global::<Star>() {
            star.prompt.borrow_mut().save_editing();
            telemetry::sync_settings(cx);
        }
        async {}
    })
    .detach();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(tick).await;
            cx.update(offer_when_due);
        }
    })
    .detach();
}

fn first_run(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        let settings = settings.0.read(cx);
        settings.text(ids::WORKSPACE_GETTING_STARTED, WindowId::YOURS) == "due"
    })
}

fn offer_when_due(cx: &mut App) {
    let Some(prompt) = cx.try_global::<Star>().map(|star| {
        let document_open = cx
            .try_global::<WorkspaceHandle>()
            .is_some_and(|workspace| workspace.0.read(cx).active_document().is_some());
        star.editing
            .set(document_open && cx.active_window().is_some());
        Rc::clone(&star.prompt)
    }) else {
        return;
    };
    if updates(cx).is_some_and(|ui| ui.read(cx).whats_new.updated) {
        prompt.borrow_mut().quiet_run();
    }
    let due = prompt.borrow_mut().tick();
    telemetry::sync_settings(cx);
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if !due {
        return;
    }
    let playing = cx
        .try_global::<MediaSessionHandle>()
        .is_some_and(|media| media.0.read(cx).is_playing());
    let full_screen = dialog_window::main_window(cx)
        .and_then(|window| {
            window
                .update(cx, |_, window, _| window.is_fullscreen())
                .ok()
        })
        .unwrap_or(false);
    let busy = something_open(cx);
    let offered = telemetry::with_analytics(cx, |analytics| {
        prompt
            .borrow_mut()
            .offer(analytics, playing, full_screen, busy)
    });
    if offered != Some(true) {
        return;
    }
    let title = tr(cx, "main-window-enjoying-hikarisub");
    let text = tr(cx, "main-window-a-star-on-github-helps");
    let buttons = vec![
        ToastButton::new("main-window-star-on-github", Some(Arc::new(star))),
        ToastButton::new("main-window-not-now", None),
    ];
    toasts.update(cx, |toasts, cx| {
        toasts.push_notice_with_actions(ToastLevel::Info, title, text, buttons, cx);
    });
}

fn star(cx: &mut App) {
    let Some(prompt) = cx.try_global::<Star>().map(|star| Rc::clone(&star.prompt)) else {
        return;
    };
    telemetry::with_analytics(cx, |analytics| prompt.borrow_mut().star(analytics));
    cx.open_url(REPOSITORY_URL);
}

pub(super) fn something_open(cx: &App) -> bool {
    dialog_window::any_open(cx)
        || dialog_window::main_window(cx).is_some_and(|window| {
            let id = window.window_id();
            menu_is_open(id, cx)
                || dialog_host_for(id, cx).is_some_and(|dialogs| dialogs.read(cx).is_modal_open())
        })
}
