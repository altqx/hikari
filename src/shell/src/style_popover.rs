use std::rc::Rc;

use gpui::{AnyView, App, Bounds, Entity, Global, Pixels, Window};

use crate::adapters::DocumentSessionEntity;

pub type StylePopoverClosed = Rc<dyn Fn(&mut App)>;

/// What a popover with the most used fields of one Style is opened for.
pub struct StylePopoverRequest {
    pub session: Entity<DocumentSessionEntity>,
    /// The Style's name.
    pub style: String,
    /// The opening button's bounds in window coordinates; `None` centres the popover.
    pub anchor: Option<Bounds<Pixels>>,
    /// Called once the popover is done. The host drops its view then.
    pub on_close: StylePopoverClosed,
}

/// Builds Style popovers for crates that can't depend on the Style manager.
pub trait StylePopoverProvider: 'static {
    /// `None` when the Style needs the whole Style manager.
    fn build(
        &self,
        request: StylePopoverRequest,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView>;
}

struct StylePopoverRegistry(Rc<dyn StylePopoverProvider>);

impl Global for StylePopoverRegistry {}

pub fn register_style_popover_provider(provider: impl StylePopoverProvider, cx: &mut App) {
    cx.set_global(StylePopoverRegistry(Rc::new(provider)));
}

/// A popover for the Style of `request`, to be drawn over the host's window, or `None` when the
/// Style needs the whole Style manager or no provider is registered.
pub fn build_style_popover(
    request: StylePopoverRequest,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    let provider = cx.try_global::<StylePopoverRegistry>()?.0.clone();
    provider.build(request, window, cx)
}
