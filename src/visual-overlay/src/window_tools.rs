use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Global, WeakEntity, Window};
use hikari_settings::WindowId;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, SettingsHandle, WorkspaceHandle,
    is_shell_window_open, open_dialog_window, shell_window_of,
};
use hikari_workspace::list_files::ListFile;

use crate::controller::VisualToolsController;
use crate::dialog_kit::DialogHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ToolDialog {
    Shapes,
    AllTags,
    PerspectiveTracking,
    MotionData,
    ExtendTracking,
    Interpolate,
    BlurAndGlow,
    AlignToVideo,
}

#[derive(Default)]
struct WindowTools {
    tools: BTreeMap<WindowId, Entity<VisualToolsController>>,
    dialogs: BTreeMap<(WindowId, ToolDialog), DialogWindowHandle>,
    user_shapes: Option<Arc<ListFile>>,
    user_tags: Option<Arc<ListFile>>,
}

impl Global for WindowTools {}

/// The visual tools of the shell window `shell`, created on first use.
pub fn visual_tools(shell: WindowId, cx: &mut App) -> Entity<VisualToolsController> {
    if let Some(tools) = tools_in(shell, cx) {
        return tools;
    }
    let all = cx.default_global::<WindowTools>();
    let (shapes, tags) = (all.user_shapes.clone(), all.user_tags.clone());
    let tools = cx.new(|cx| {
        let mut tools = VisualToolsController::new(shell);
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            tools.attach_settings(settings, cx);
        }
        tools.set_user_list_files(shapes, tags, cx);
        tools
    });
    cx.update_global::<WindowTools, _>(|all, cx| {
        all.tools
            .retain(|&known, _| is_shell_window_open(known, cx));
        all.dialogs
            .retain(|&(known, _), _| is_shell_window_open(known, cx));
        all.tools.insert(shell, tools.clone());
    });
    tools
}

/// The visual tools of the shell window `shell`, if it has used any.
pub fn tools_in(shell: WindowId, cx: &App) -> Option<Entity<VisualToolsController>> {
    cx.try_global::<WindowTools>()?.tools.get(&shell).cloned()
}

pub(crate) fn active_shell(cx: &App) -> WindowId {
    cx.try_global::<WorkspaceHandle>()
        .map_or(WindowId(0), |workspace| {
            workspace.0.read(cx).active_window()
        })
}

pub(crate) fn shell_of(window: &Window, cx: &App) -> Option<WindowId> {
    shell_window_of(window.window_handle().window_id(), cx)
}

pub(crate) fn tools_of(window: &Window, cx: &App) -> Option<Entity<VisualToolsController>> {
    tools_in(shell_of(window, cx)?, cx)
}

fn all_tools(cx: &App) -> Vec<Entity<VisualToolsController>> {
    cx.try_global::<WindowTools>()
        .map(|all| all.tools.values().cloned().collect())
        .unwrap_or_default()
}

/// The shell windows that have visual tools.
pub fn windows_with_tools(cx: &App) -> Vec<WindowId> {
    cx.try_global::<WindowTools>()
        .map(|all| all.tools.keys().copied().collect())
        .unwrap_or_default()
}

/// Sets the files of the user's own shape and tag lists, which every window shares.
pub fn set_user_list_files(shapes: Arc<ListFile>, tags: Arc<ListFile>, cx: &mut App) {
    let all = cx.default_global::<WindowTools>();
    all.user_shapes = Some(shapes.clone());
    all.user_tags = Some(tags.clone());
    for tools in all_tools(cx) {
        let (shapes, tags) = (Some(shapes.clone()), Some(tags.clone()));
        tools.update(cx, |tools, cx| tools.set_user_list_files(shapes, tags, cx));
    }
}

/// Writes list changes that are still waiting for their files.
pub fn flush_list_files(cx: &App) {
    for tools in all_tools(cx) {
        tools.read(cx).flush_list_files();
    }
}

pub(crate) fn reload_lists_except(changed_in: WindowId, cx: &mut App) {
    for tools in all_tools(cx) {
        tools.update(cx, |tools, cx| {
            if tools.shell() != changed_in {
                tools.reload_lists(cx);
            }
        });
    }
}

pub(crate) fn open_dialog(
    shell: WindowId,
    dialog: ToolDialog,
    cx: &App,
) -> Option<DialogWindowHandle> {
    let all = cx.try_global::<WindowTools>()?;
    let opened = all.dialogs.get(&(shell, dialog))?;
    opened.is_open(cx).then(|| opened.clone())
}

pub(crate) fn show_tool_dialog<V: DialogContent>(
    shell: WindowId,
    dialog: ToolDialog,
    handle: &DialogHandle,
    view: Entity<V>,
    spec: DialogWindowSpec,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.default_global::<WindowTools>()
        .dialogs
        .insert((shell, dialog), opened);
    true
}

struct WindowViews<T>(BTreeMap<WindowId, WeakEntity<T>>);

impl<T> Default for WindowViews<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: 'static> Global for WindowViews<T> {}

pub(crate) fn view_in<T: 'static>(shell: WindowId, cx: &App) -> Option<Entity<T>> {
    cx.try_global::<WindowViews<T>>()?.0.get(&shell)?.upgrade()
}

pub(crate) fn set_view_in<T: 'static>(shell: WindowId, view: WeakEntity<T>, cx: &mut App) {
    cx.default_global::<WindowViews<T>>().0.insert(shell, view);
}
