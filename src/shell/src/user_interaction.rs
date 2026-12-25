use std::sync::Arc;

use gpui::{App, Global};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualInputSurface {
    Video,
    Grid,
    Audio,
    Editor,
    NodeGraph,
}

pub type ManualInputObserver = Arc<dyn Fn(ManualInputSurface) + Send + Sync>;

#[derive(Default)]
pub struct ManualInputHook {
    observers: Vec<ManualInputObserver>,
}

impl Global for ManualInputHook {}

/// Notifies registered observers of manual user interaction without invalidating any GPUI views.
pub fn note_manual_user_input(surface: ManualInputSurface, cx: &App) {
    if let Some(hook) = cx.try_global::<ManualInputHook>() {
        for observer in &hook.observers {
            observer(surface);
        }
    }
}

/// Registers a callback invoked on manual user input across editing panels.
pub fn register_manual_user_input_observer(observer: ManualInputObserver, cx: &mut App) {
    cx.default_global::<ManualInputHook>()
        .observers
        .push(observer);
}
