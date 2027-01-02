use std::rc::Rc;

use gpui::{App, ElementId, Global};
use hikari_settings::WindowId;
use serde_json::Value;

use crate::controls::{Button, ButtonKind};
use crate::widgets::{InlineBarSeverity, PushButtonKind};

/// Where each bar of qt-final's `Main.qml` header sits in the strip under the title row.
pub mod inline_bar_order {
    pub const BAKE: u32 = 5;
    pub const QUICKER_LINES: u32 = 6;
    pub const LAYOUT_NOTICE: u32 = 10;
    pub const UPDATE_READY: u32 = 20;
    pub const STARTUP_OFFER: u32 = 30;
    pub const PROJECT_TRUST: u32 = 40;
    pub const PROJECT_KEY_VALUES: u32 = 50;
    pub const PROJECT_OFFER: u32 = 60;
    pub const MKV_PROGRESS: u32 = 70;
    pub const SCRIPT_DIALOG: u32 = 75;
    pub const DISK_CHANGE: u32 = 80;
    pub const ENCODING: u32 = 90;
    pub const HSS_FILE: u32 = 95;
    pub const UNRESOLVED_RESTORES: u32 = 100;
    pub const VIDEO_QUESTION: u32 = 105;
    pub const HSS_OFFER: u32 = 110;
}

/// A command a bar button or close button dispatches.
#[derive(Clone, Debug, PartialEq)]
pub struct BarCommand {
    pub id: String,
    pub args: Value,
}

impl BarCommand {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            args: Value::Null,
        }
    }

    pub fn with_args(id: impl Into<String>, args: Value) -> Self {
        Self {
            id: id.into(),
            args,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InlineBarAction {
    pub icon_role: Option<String>,
    pub label: String,
    pub kind: PushButtonKind,
    /// Drawn disabled and never dispatches when `false`.
    pub enabled: bool,
    pub command: BarCommand,
}

impl InlineBarAction {
    /// The action's button; the caller adds what a click does.
    pub fn button(&self, id: impl Into<ElementId>) -> Button {
        let button = Button::new(id, self.label.clone())
            .kind(match self.kind {
                PushButtonKind::Normal => ButtonKind::Normal,
                PushButtonKind::Flat => ButtonKind::Flat,
                PushButtonKind::Primary => ButtonKind::Primary,
            })
            .disabled(!self.enabled);
        match &self.icon_role {
            Some(role) => button.icon(role.clone()).min_width(0.0),
            None => button,
        }
    }
}

/// A progress bar and a muted note, before the bar's buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineBarProgress {
    pub fraction: f32,
    pub note: String,
}

/// One Qt `InlineBar`: `close` is `None` when the bar is not closable.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineBarSpec {
    pub key: String,
    pub severity: InlineBarSeverity,
    pub icon_role: Option<String>,
    pub text: String,
    pub progress: Option<InlineBarProgress>,
    pub actions: Vec<InlineBarAction>,
    pub close: Option<BarCommand>,
}

type InlineBarSource = Rc<dyn Fn(WindowId, &App) -> Vec<InlineBarSpec>>;

#[derive(Default)]
pub struct InlineBarSources {
    sources: Vec<(u32, InlineBarSource)>,
}

impl Global for InlineBarSources {}

/// Adds a source of bars at `order` (see [`inline_bar_order`]); each shell window's strip asks every
/// source for that window's bars on each frame.
pub fn register_inline_bar_source(
    order: u32,
    source: impl Fn(WindowId, &App) -> Vec<InlineBarSpec> + 'static,
    cx: &mut App,
) {
    let sources = &mut cx.default_global::<InlineBarSources>().sources;
    let at = sources.partition_point(|(o, _)| *o <= order);
    sources.insert(at, (order, Rc::new(source)));
}

/// Every bar of the shell window `window`, in strip order. The `.hss` offer waits until no other bar
/// shows.
pub fn inline_bars(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(sources) = cx.try_global::<InlineBarSources>() else {
        return Vec::new();
    };
    let mut bars = Vec::new();
    for (order, source) in &sources.sources {
        if *order < inline_bar_order::HSS_OFFER || bars.is_empty() {
            bars.extend(source(window, cx));
        }
    }
    bars
}
