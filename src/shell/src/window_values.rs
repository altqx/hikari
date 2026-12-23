use std::any::{Any, TypeId};
use std::collections::HashMap;

use gpui::{App, Entity, Global};
use hikari_settings::WindowId;

use crate::adapters::DocumentSessionEntity;
use crate::seams_adapters::WorkspaceHandle;
use crate::shell_windows::active_shell_window;

#[derive(Default)]
struct WindowValues(HashMap<(WindowId, TypeId), Box<dyn Any>>);

impl Global for WindowValues {}

/// Gives the shell window `window` its own `T`, in place of the one it had.
pub fn set_window_value<T: 'static>(window: WindowId, value: T, cx: &mut App) {
    let values = cx.default_global::<WindowValues>();
    values
        .0
        .insert((window, TypeId::of::<T>()), Box::new(value));
}

pub fn window_value<T: 'static>(window: WindowId, cx: &App) -> Option<&T> {
    let values = cx.try_global::<WindowValues>()?;
    values.0.get(&(window, TypeId::of::<T>()))?.downcast_ref()
}

pub fn window_value_mut<T: 'static>(window: WindowId, cx: &mut App) -> Option<&mut T> {
    let values = cx.default_global::<WindowValues>();
    values
        .0
        .get_mut(&(window, TypeId::of::<T>()))?
        .downcast_mut()
}

pub fn window_value_or_default<T: 'static + Default>(window: WindowId, cx: &mut App) -> &mut T {
    let values = cx.default_global::<WindowValues>();
    values
        .0
        .entry((window, TypeId::of::<T>()))
        .or_insert_with(|| Box::new(T::default()))
        .downcast_mut()
        .expect("a value is kept under its own type")
}

/// The shell windows that have a `T`, in the order they were opened.
pub fn windows_with_value<T: 'static>(cx: &App) -> Vec<WindowId> {
    let Some(values) = cx.try_global::<WindowValues>() else {
        return Vec::new();
    };
    let mut windows: Vec<WindowId> = values
        .0
        .keys()
        .filter(|(_, kind)| *kind == TypeId::of::<T>())
        .map(|(window, _)| *window)
        .collect();
    windows.sort_unstable();
    windows
}

/// Drops everything a closed window had.
pub fn drop_window_values(window: WindowId, cx: &mut App) {
    let values = cx.default_global::<WindowValues>();
    values.0.retain(|(kept, _), _| *kept != window);
}

/// The `T` of `window`. The app-wide one stands in for the active window's, never for another's.
pub fn window_or_app_value<T: Global>(window: WindowId, cx: &App) -> Option<&T> {
    window_value(window, cx).or_else(|| {
        cx.try_global()
            .filter(|_| window == active_shell_window(cx))
    })
}

pub fn shown_session(window: WindowId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace.active_session_in(window)
}

/// The shell window that started to play last. One window plays at a time, so the panels of the
/// others pause.
pub struct PlayingWindow(WindowId);

impl Global for PlayingWindow {}

pub fn take_playback(window: WindowId, cx: &mut App) {
    cx.set_global(PlayingWindow(window));
}

/// Whether another window than `window` started to play last.
pub fn is_playback_taken(window: WindowId, cx: &App) -> bool {
    cx.try_global::<PlayingWindow>()
        .is_some_and(|playing| playing.0 != window)
}
