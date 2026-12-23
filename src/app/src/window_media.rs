use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::time::Instant;

use gpui::{AnyWindowHandle, App, Entity, Global};
use hikari_audio_panel::{AudioPanelView, active_audio_panel, audio_panel_in};
use hikari_document::DocumentId;
use hikari_panel_video::{VideoPanelView, active_video_panel, video_panel_in};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveShellWindow, MediaSessionEntity, WorkspaceHandle, active_shell_window,
    is_shell_window_open, media_session_in, panel_window,
};

use crate::audio_wiring::{self, AppAudioHandle, main_dock_window};
use crate::chapters_wiring;
use crate::video_questions;
use crate::video_wiring::{self, LiveVideoHandle};

/// What each shell window has loaded: one value of a type per window.
#[derive(Default)]
struct WindowStates {
    kept: HashMap<(WindowId, TypeId), Box<dyn Any>>,
    working_for: Option<WindowId>,
}

impl Global for WindowStates {}

/// The shell window whose media the running code works on: the one [`for_window`] was called with,
/// else the active one.
pub(crate) fn media_window(cx: &App) -> WindowId {
    cx.try_global::<WindowStates>()
        .and_then(|states| states.working_for)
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
    let states = cx.default_global::<WindowStates>();
    let before = states.working_for.replace(window);
    let done = work(cx);
    cx.default_global::<WindowStates>().working_for = before;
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
    for window in windows_with::<LiveVideoHandle>(cx) {
        for_window(window, cx, &work);
    }
}

pub(crate) fn windows_with<T: 'static>(cx: &App) -> Vec<WindowId> {
    let Some(states) = cx.try_global::<WindowStates>() else {
        return Vec::new();
    };
    let mut windows: Vec<WindowId> = states
        .kept
        .keys()
        .filter(|(_, kind)| *kind == TypeId::of::<T>())
        .map(|(window, _)| *window)
        .collect();
    windows.sort_unstable();
    windows
}

pub(crate) fn state_in<T: 'static>(window: WindowId, cx: &App) -> Option<&T> {
    let states = cx.try_global::<WindowStates>()?;
    states
        .kept
        .get(&(window, TypeId::of::<T>()))?
        .downcast_ref()
}

pub(crate) fn window_state<T: 'static>(cx: &App) -> Option<&T> {
    state_in(media_window(cx), cx)
}

pub(crate) fn window_state_mut<T: 'static>(cx: &mut App) -> Option<&mut T> {
    let key = (media_window(cx), TypeId::of::<T>());
    let states = cx.default_global::<WindowStates>();
    states.kept.get_mut(&key)?.downcast_mut()
}

pub(crate) fn set_window_state<T: 'static>(state: T, cx: &mut App) {
    let key = (media_window(cx), TypeId::of::<T>());
    let states = cx.default_global::<WindowStates>();
    states.kept.insert(key, Box::new(state));
}

pub(crate) fn default_window_state<T: 'static + Default>(cx: &mut App) -> &mut T {
    let key = (media_window(cx), TypeId::of::<T>());
    let states = cx.default_global::<WindowStates>();
    states
        .kept
        .entry(key)
        .or_insert_with(|| Box::new(T::default()))
        .downcast_mut()
        .expect("a state is kept under its own type")
}

pub(crate) fn window_session(cx: &App) -> Option<Entity<MediaSessionEntity>> {
    media_session_in(media_window(cx), cx)
}

pub(crate) fn window_video_panel(cx: &App) -> Option<Entity<VideoPanelView>> {
    video_panel_of(media_window(cx), cx)
}

/// `window`'s Video panel, or one that was built for no window.
pub(crate) fn video_panel_of(window: WindowId, cx: &App) -> Option<Entity<VideoPanelView>> {
    video_panel_in(window, cx)
        .or_else(|| active_video_panel(cx).filter(|panel| panel_window(panel, cx).is_none()))
}

pub(crate) fn window_audio_panel(cx: &App) -> Option<Entity<AudioPanelView>> {
    audio_panel_in(media_window(cx), cx)
        .or_else(|| active_audio_panel(cx).filter(|panel| panel_window(panel, cx).is_none()))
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
    for window in windows_with::<AppAudioHandle>(cx) {
        if window == active || is_shell_window_open(window, cx) {
            continue;
        }
        if let Some(live) = state_in::<LiveVideoHandle>(window, cx) {
            live.0.close(Instant::now());
        }
        if let Some(audio) = state_in::<AppAudioHandle>(window, cx) {
            audio.unload();
        }
        let states = cx.default_global::<WindowStates>();
        states.kept.retain(|(kept, _), _| *kept != window);
    }
}
