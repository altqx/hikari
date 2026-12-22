use std::rc::Rc;

use gpui::{App, Global, KeyDownEvent, Window};

use crate::key_router::key_dispatch_context;
use crate::keymap::{HotkeyWindow, Keymap, KeymapHandle};

type RunTimingKey = Rc<dyn Fn(&KeyDownEvent, bool, &mut Window, &mut App) -> bool>;

/// Runs the Audio panel's shortcut for a key pressed in another panel. The flag says whether the
/// key goes to a text field. Returns whether the key is taken.
#[derive(Clone)]
pub struct TimingKeys(pub RunTimingKey);

impl Global for TimingKeys {}

/// Gives a key pressed in `panel` to the Audio panel, unless it is one of `panel`'s own shortcuts
/// or the user keeps the timing keys to the Audio panel.
pub fn run_timing_key(
    panel: HotkeyWindow,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(TimingKeys(run)) = cx.try_global::<TimingKeys>().cloned() else {
        return false;
    };
    let own = |keymap: &Keymap| keymap.own_shortcut(panel, &event.keystroke).is_some();
    let owned = match cx.try_global::<KeymapHandle>() {
        Some(handle) => own(handle.0.read(cx).keymap()),
        None => own(&Keymap::with_defaults()),
    };
    if owned {
        return false;
    }
    let typing = key_dispatch_context(&window.context_stack(), cx).in_text_field;
    run(event, typing, window, cx)
}
