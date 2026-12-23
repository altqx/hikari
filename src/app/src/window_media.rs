use std::time::Instant;

use gpui::{AnyWindowHandle, App, Entity, Global};
use hikari_audio_panel::{AudioPanelView, active_audio_panel, audio_panel_in};
use hikari_document::DocumentId;
use hikari_panel_video::{VideoPanelView, video_panel_in};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveShellWindow, MediaSessionEntity, WorkspaceChanged, WorkspaceHandle, active_shell_window,
    drop_window_values, is_shell_window_open, media_session_in, set_window_value, window_of_panel,
    window_value, window_value_mut, window_value_or_default, windows_with_value,
};

use crate::audio_player;
use crate::audio_wiring::{self, AppAudioHandle, main_dock_window};
use crate::chapters_wiring;
use crate::video_questions;
use crate::video_wiring::{self, LiveVideoHandle};

#[derive(Default)]
struct WorkingFor(Option<WindowId>);

impl Global for WorkingFor {}

/// The shell window whose media the running code works on: the one [`for_window`] was called with,
/// else the active one.
pub(crate) fn media_window(cx: &App) -> WindowId {
    cx.try_global::<WorkingFor>()
        .and_then(|working| working.0)
        .unwrap_or_else(|| active_shell_window(cx))
}

/// Runs `work` on `window`'s media, or not at all when the window has closed. Work that is put off
/// (`defer`, `spawn`, events) needs its own call.
pub(crate) fn for_window<R>(
    window: WindowId,
    cx: &mut App,
    work: impl FnOnce(&mut App) -> R,
) -> Option<R> {
    if window != active_shell_window(cx) && !is_shell_window_open(window, cx) {
        return None;
    }
    let before = cx.default_global::<WorkingFor>().0.replace(window);
    let done = work(cx);
    cx.default_global::<WorkingFor>().0 = before;
    Some(done)
}

/// Runs `work` on the media of the window that has `document`.
pub(crate) fn for_document<R>(
    document: DocumentId,
    cx: &mut App,
    work: impl FnOnce(&mut App) -> R,
) -> Option<R> {
    let window = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .window_of(document)?;
    for_window(window, cx, work)
}

pub(crate) fn for_every_window(cx: &mut App, work: impl Fn(&mut App)) {
    for window in windows_with_value::<LiveVideoHandle>(cx) {
        for_window(window, cx, &work);
    }
}

pub(crate) fn window_state<T: 'static>(cx: &App) -> Option<&T> {
    window_value(media_window(cx), cx)
}

pub(crate) fn window_state_mut<T: 'static>(cx: &mut App) -> Option<&mut T> {
    window_value_mut(media_window(cx), cx)
}

pub(crate) fn set_window_state<T: 'static>(state: T, cx: &mut App) {
    set_window_value(media_window(cx), state, cx);
}

pub(crate) fn default_window_state<T: 'static + Default>(cx: &mut App) -> &mut T {
    window_value_or_default(media_window(cx), cx)
}

pub(crate) fn window_session(cx: &App) -> Option<Entity<MediaSessionEntity>> {
    media_session_in(media_window(cx), cx)
}

pub(crate) fn window_video_panel(cx: &App) -> Option<Entity<VideoPanelView>> {
    video_panel_in(media_window(cx), cx)
}

pub(crate) fn window_audio_panel(cx: &App) -> Option<Entity<AudioPanelView>> {
    audio_panel_in(media_window(cx), cx)
        .or_else(|| active_audio_panel(cx).filter(|panel| window_of_panel(panel, cx).is_none()))
}

/// The main window that shows this media, or any window while there is no dock.
pub(crate) fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    let Some(id) = main_dock_window(cx) else {
        return cx.active_window().or_else(|| cx.windows().first().copied());
    };
    cx.windows()
        .into_iter()
        .find(|window| window.window_id() == id)
}

/// Follows windows that open, close and become the active one.
pub(crate) fn install(cx: &mut App) {
    cx.observe_global::<ActiveShellWindow>(|cx| {
        video_wiring::publish_window_video(cx);
        audio_wiring::publish_window_audio(cx);
        video_questions::check_waiting_video(cx);
    })
    .detach();
    cx.on_window_closed(|cx, _| cx.defer(forget_closed_windows))
        .detach();
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| {
            if let WorkspaceChanged::Opened(document) = *event {
                cx.defer(move |cx| {
                    for_document(document, cx, video_questions::check_waiting_video);
                });
            }
        })
        .detach();
    }
}

/// Gives a new shell window its own media, with nothing loaded.
pub(crate) fn open_window_media(window: WindowId, cx: &mut App) {
    for_window(window, cx, |cx| {
        if window_state::<AppAudioHandle>(cx).is_none() {
            video_wiring::add_window_video(cx);
            audio_wiring::add_window_audio(Default::default(), cx);
            chapters_wiring::add_window_chapters(cx);
        }
    });
}

fn forget_closed_windows(cx: &mut App) {
    let active = active_shell_window(cx);
    for window in windows_with_value::<AppAudioHandle>(cx) {
        if window == active || is_shell_window_open(window, cx) {
            continue;
        }
        if let Some(live) = window_value::<LiveVideoHandle>(window, cx) {
            live.0.close(Instant::now());
        }
        if let Some(audio) = window_value::<AppAudioHandle>(window, cx) {
            audio.unload();
        }
        audio_player::silence(window, cx);
        drop_window_values(window, cx);
    }
}
