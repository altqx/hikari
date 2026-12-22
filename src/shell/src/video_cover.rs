use std::rc::Rc;

use gpui::{AnyView, App, Global, Keystroke, Modifiers, Window, WindowId};

/// What the Video panel's compare key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareKey {
    Pressed,
    Released,
    /// The keyboard left the panel while the key was down.
    Cancelled,
}

/// A key that does something until it is let go.
pub struct HeldKey {
    key: String,
    modifiers: Modifiers,
}

impl HeldKey {
    pub fn new(keystroke: &Keystroke, window: &Window) -> Self {
        Self {
            key: keystroke.key.clone(),
            modifiers: window.modifiers(),
        }
    }

    /// Whether letting go of `keystroke` ends this one. The same key has another name once Shift
    /// changes, so any key ends it when the modifiers aren't the same any more.
    pub fn ends_with(&self, keystroke: &Keystroke, window: &Window) -> bool {
        self.key == keystroke.key || self.modifiers != window.modifiers()
    }
}

/// What another part of the app shows over the Video panel's picture, docked and in full screen.
/// `window` is the shell window of the panel, also in full screen.
pub trait VideoCover {
    /// Fills the area of the picture; what it leaves empty lets the pointer through.
    fn view(&self, window: WindowId, cx: &mut App) -> AnyView;

    /// Where text in the top left corner starts to stay clear of the cover, while it shows one.
    fn text_top(&self, window: WindowId, cx: &App) -> Option<f32>;

    /// Returns whether there is something to compare.
    fn compare_key(&self, key: CompareKey, window: WindowId, cx: &mut App) -> bool;
}

#[derive(Clone)]
pub struct VideoCoverHandle(pub Rc<dyn VideoCover>);

impl Global for VideoCoverHandle {}
