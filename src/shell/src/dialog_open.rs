use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Focusable, Global,
    IntoElement, ParentElement as _, Render, Styled, Window, WindowId, div, px, size,
};

use crate::controls::focus_as_tab;
use crate::overlays::{DialogContent, DialogWindowHandle, DialogWindowSpec, open_dialog_window};

/// A view [`show_dialog_window`] can open. Its focus handle is what the open dialog focuses first.
///
/// The view is built twice: in the opener, which measures it, and in the dialog's own window. Clean
/// up in the spec's `on_accept` and `on_reject`, not when the view is released.
pub trait AppDialog: DialogContent + Focusable {
    /// Enter when no push button has focus.
    fn enter(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
}

type BuildView<V> = Rc<dyn Fn(&mut Window, &mut App) -> Entity<V>>;

struct RebuiltPerWindow<V> {
    opener: WindowId,
    build: BuildView<V>,
    built: Option<(WindowId, Entity<V>)>,
}

impl<V: AppDialog> RebuiltPerWindow<V> {
    fn view(&mut self, window: &mut Window, cx: &mut App) -> Entity<V> {
        let here = window.window_handle().window_id();
        if let Some((built_in, view)) = &self.built
            && *built_in == here
        {
            return view.clone();
        }
        let view = (self.build)(window, cx);
        self.built = Some((here, view.clone()));
        if here != self.opener {
            let first = view.focus_handle(cx);
            window.defer(cx, move |window, cx| focus_as_tab(&first, window, cx));
        }
        view
    }
}

impl<V: AppDialog> Render for RebuiltPerWindow<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.view(window, cx)
    }
}

impl<V: AppDialog> DialogContent for RebuiltPerWindow<V> {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.view(window, cx)
            .update(cx, |view, cx| view.leading_actions(window, cx))
    }

    fn buttons(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.view(window, cx)
            .update(cx, |view, cx| view.buttons(window, cx))
    }
}

#[derive(Default)]
struct OpenDialogWindows(HashMap<String, DialogWindowHandle>);

impl Global for OpenDialogWindows {}

/// The open dialog window `dialog_id`, if any.
pub fn dialog_window_handle(dialog_id: &str, cx: &App) -> Option<DialogWindowHandle> {
    cx.try_global::<OpenDialogWindows>()?
        .0
        .get(dialog_id)
        .filter(|handle| handle.is_open(cx))
        .cloned()
}

/// Opens the dialog `spec.dialog_id` over the window that hosts dialogs, or raises it when open.
/// Enter goes to [`AppDialog::enter`]; `spec.initial_focus` is not used.
pub fn show_dialog_window<V: AppDialog>(
    spec: DialogWindowSpec,
    build: impl Fn(&mut Window, &mut App) -> Entity<V> + 'static,
    cx: &mut App,
) {
    if let Some(handle) = dialog_window_handle(&spec.dialog_id, cx) {
        handle.raise(cx);
        return;
    }
    let build: BuildView<V> = Rc::new(build);
    cx.defer(move |cx| {
        let candidates: Vec<AnyWindowHandle> =
            cx.active_window().into_iter().chain(cx.windows()).collect();
        for candidate in candidates {
            let opened = candidate.update(cx, |_, window, cx| {
                open_in(window, spec.clone(), build.clone(), cx)
            });
            if let Ok(Some(handle)) = opened {
                cx.default_global::<OpenDialogWindows>()
                    .0
                    .insert(spec.dialog_id, handle);
                return;
            }
        }
    });
}

fn open_in<V: AppDialog>(
    window: &mut Window,
    mut spec: DialogWindowSpec,
    build: BuildView<V>,
    cx: &mut App,
) -> Option<DialogWindowHandle> {
    let dialog = cx.new(|_| RebuiltPerWindow {
        opener: window.window_handle().window_id(),
        build,
        built: None,
    });
    let entered = dialog.downgrade();
    spec.initial_focus = None;
    spec.on_enter = Some(Rc::new(move |window, cx| {
        let view = entered
            .upgrade()
            .and_then(|dialog| Some(dialog.read(cx).built.as_ref()?.1.clone()));
        if let Some(view) = view {
            view.update(cx, |view, cx| view.enter(window, cx));
        }
    }));
    open_dialog_window(window, cx, dialog, spec)
}

/// Dialog content that is `natural_width` wide when the dialog opens, whatever its text wants, and
/// fills the dialog after that. The dialog grows when its content no longer fits, as qt-final's does.
pub fn dialog_body(natural_width: f32, content: impl Styled + IntoElement) -> impl IntoElement {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_grow_1()
        .min_h_0()
        .min_w(px(natural_width))
        .child(div().absolute().inset_0())
        .child(content.w_0().min_w_full().flex_grow_1())
        .on_children_prepainted(|children, window, _| {
            let [room, content] = children[..] else {
                return;
            };
            let missing = content.bottom() - room.bottom();
            if missing >= px(1.0) {
                let now = window.viewport_size();
                window.resize(size(now.width, now.height + missing));
            }
        })
}
