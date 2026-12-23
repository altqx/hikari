use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Div, ExternalPaths, Global, InteractiveElement as _, ParentElement as _, Styled as _,
    Window, WindowId, deferred, div, prelude::FluentBuilder as _,
};

use crate::theme_bridge::active_theme;

struct FilesOver(Option<WindowId>);

impl Global for FilesOver {}

fn files_over(window: WindowId, cx: &App) -> bool {
    cx.has_active_drag()
        && cx
            .try_global::<FilesOver>()
            .is_some_and(|over| over.0 == Some(window))
}

type OnFiles = Rc<dyn Fn(&[PathBuf], &mut Window, &mut App)>;

fn takes_files(area: Div, on_files: OnFiles) -> Div {
    area.on_drop::<ExternalPaths>(move |paths, window, cx| {
        cx.set_global(FilesOver(None));
        on_files(paths.paths(), window, cx);
    })
}

fn drop_layer(on_files: OnFiles) -> Div {
    takes_files(div().absolute().inset_0(), on_files).child(crate::covers_web_views())
}

/// Lets a window's root take files dropped anywhere on it, except on a [`file_drop_area`].
///
/// GPUI drops only reach hovered hitboxes and panels occlude the root's, so a layer covers them during a file drag.
pub fn accept_file_drops(
    root: Div,
    window: &Window,
    cx: &App,
    on_files: impl Fn(&[PathBuf], &mut Window, &mut App) + 'static,
) -> Div {
    let id = window.window_handle().window_id();
    let on_files: OnFiles = Rc::new(on_files);
    takes_files(root, Rc::clone(&on_files))
        .on_drag_move::<ExternalPaths>(move |_, window, cx| {
            if !files_over(id, cx) {
                cx.set_global(FilesOver(Some(id)));
                window.refresh();
            }
        })
        .when(files_over(id, cx), |root| {
            root.child(deferred(drop_layer(on_files)))
        })
}

/// Covers its positioned parent during a file drag: takes the files itself and draws qt-final's
/// 2 px accent border while they are over it.
pub fn file_drop_area(
    window: &Window,
    cx: &App,
    on_files: impl Fn(&[PathBuf], &mut Window, &mut App) + 'static,
) -> Div {
    let accent = active_theme(cx).roles.accent().to_hsla();
    let over = files_over(window.window_handle().window_id(), cx);
    div().absolute().when(over, |area| {
        area.inset_0().child(deferred(
            drop_layer(Rc::new(on_files)).drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_2().border_color(accent)
            }),
        ))
    })
}
