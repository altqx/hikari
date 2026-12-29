use std::collections::{BTreeSet, HashMap, HashSet};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, Global, WeakEntity, Window,
    WindowId as GpuiWindowId,
};
use hikari_settings::WindowId;

use crate::adapters::SharedSessionEntity;
use crate::commands::CommandError;
use crate::overlays::forget_notices;
use crate::seams_adapters::{MediaSessionEntity, MediaSessionHandle, WorkspaceHandle};
use crate::status_bar::forget_status_bar;

#[derive(Default)]
struct ShellWindows {
    watches_closing: bool,
    open: BTreeSet<WindowId>,
    next: u32,
    owners: HashMap<GpuiWindowId, WindowId>,
    shells: HashMap<GpuiWindowId, WindowId>,
    reported: HashSet<GpuiWindowId>,
    shared_sessions: HashMap<WindowId, Entity<SharedSessionEntity>>,
    media: HashMap<WindowId, Entity<MediaSessionEntity>>,
}

impl Global for ShellWindows {}

/// Gives a new main window its number, 0 for the first, which is its key in the settings tiers
/// and in [`crate::WorkspaceEntity`]. Numbers aren't reused.
pub fn register_shell_window(window: &mut Window, cx: &mut App) -> WindowId {
    let windows = cx.default_global::<ShellWindows>();
    if !std::mem::replace(&mut windows.watches_closing, true) {
        cx.on_window_closed(forget_window).detach();
    }
    let gpui_id = window.window_handle().window_id();
    let windows = cx.default_global::<ShellWindows>();
    let id = WindowId(windows.next);
    windows.next += 1;
    windows.open.insert(id);
    windows.owners.insert(gpui_id, id);
    windows.shells.insert(gpui_id, id);
    if let Some(active) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        let media = if id == active_shell_window(cx) {
            active
        } else {
            let fonts = active.read(cx).font_environment().clone();
            cx.new(|_| MediaSessionEntity::new().with_font_environment(fonts))
        };
        let windows = cx.default_global::<ShellWindows>();
        windows.media.insert(id, media);
    }
    id
}

/// The number [`active_shell_window`] gives, for `observe_global`.
pub struct ActiveShellWindow(pub WindowId);

impl Global for ActiveShellWindow {}

/// The window [`crate::WorkspaceEntity::active_window`] names, also for code that runs while the
/// workspace is being updated.
pub fn active_shell_window(cx: &App) -> WindowId {
    cx.try_global::<ActiveShellWindow>()
        .map_or(WindowId(0), |active| active.0)
}

pub(crate) fn publish_active_window(window: WindowId, cx: &mut App) {
    cx.set_global(ActiveShellWindow(window));
    if let Some(media) = media_session_in(window, cx) {
        cx.set_global(MediaSessionHandle(media));
    }
}

/// Makes `child`, a dialog or another window opened from `owner`, belong to `owner`'s shell window.
pub fn adopt_window(child: &Window, owner: Option<GpuiWindowId>, cx: &mut App) {
    if let Some(shell) = owner.and_then(|owner| shell_window_of(owner, cx)) {
        cx.default_global::<ShellWindows>()
            .owners
            .insert(child.window_handle().window_id(), shell);
    }
}

/// The shell window that a main window, its dialogs and its floating panels belong to.
pub fn shell_window_of(window: GpuiWindowId, cx: &App) -> Option<WindowId> {
    let owners = &cx.try_global::<ShellWindows>()?.owners;
    owners.get(&window).copied().or_else(|| {
        let dock = hikari_dock::workspace_for_window(window, cx)?;
        owners.get(&dock.read(cx).main_window_id()).copied()
    })
}

pub(crate) fn main_window_of(shell: WindowId, cx: &App) -> Option<GpuiWindowId> {
    let shells = &cx.try_global::<ShellWindows>()?.shells;
    shells
        .iter()
        .find_map(|(&window, &id)| (id == shell).then_some(window))
}

/// The main window with the number `shell`.
pub fn shell_window_handle(shell: WindowId, cx: &App) -> Option<AnyWindowHandle> {
    let shells = &cx.try_global::<ShellWindows>()?.shells;
    cx.windows()
        .into_iter()
        .find(|window| shells.get(&window.window_id()) == Some(&shell))
}

/// The shell window a command acts on: `window`'s own, or the active one for a command that came
/// from no window. A window that belongs to no shell window gives `None`, never the active one.
pub fn command_window(window: Option<&Window>, cx: &mut App) -> Option<WindowId> {
    let Some(window) = window else {
        return Some(active_shell_window(cx));
    };
    let id = window.window_handle().window_id();
    let shell = shell_window_of(id, cx);
    if shell.is_none() && cx.default_global::<ShellWindows>().reported.insert(id) {
        eprintln!("a command came from {id:?}, which belongs to no shell window");
    }
    shell
}

pub fn require_command_window(
    window: Option<&Window>,
    cx: &mut App,
) -> Result<WindowId, CommandError> {
    command_window(window, cx)
        .ok_or_else(|| CommandError::Execution("the command came from no shell window".into()))
}

/// The shell window whose dock holds a panel that is being built in `window`.
pub fn panel_window(window: &Window, cx: &App) -> WindowId {
    shell_window_of(window.window_handle().window_id(), cx).unwrap_or_else(|| {
        cx.try_global::<WorkspaceHandle>()
            .map_or(WindowId(0), |workspace| {
                workspace.0.read(cx).active_window()
            })
    })
}

/// Whether `window` is still open, for work that finishes after its window may have closed.
pub fn is_shell_window_open(window: WindowId, cx: &App) -> bool {
    cx.try_global::<ShellWindows>()
        .is_some_and(|windows| windows.open.contains(&window))
}

/// The session mirror of `window`'s own document. [`crate::SharedSessionHandle`] mirrors the
/// active window's.
pub fn shared_session(window: WindowId, cx: &mut App) -> Option<Entity<SharedSessionEntity>> {
    let known = cx
        .default_global::<ShellWindows>()
        .shared_sessions
        .get(&window);
    if let Some(shared) = known {
        return Some(shared.clone());
    }
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let shared = cx.new(|cx| {
        let mut shared = SharedSessionEntity::new();
        shared.bind_window(&workspace, window, cx);
        shared
    });
    cx.default_global::<ShellWindows>()
        .shared_sessions
        .insert(window, shared.clone());
    Some(shared)
}

/// The frame, times, timecodes, keyframes and clock of `window`'s video. `None` once the
/// window has closed. [`MediaSessionHandle`] is the active window's.
pub fn media_session_in(window: WindowId, cx: &App) -> Option<Entity<MediaSessionEntity>> {
    let windows = cx.try_global::<ShellWindows>();
    if let Some(media) = windows.and_then(|windows| windows.media.get(&window)) {
        return Some(media.clone());
    }
    let open = windows.is_none_or(|windows| windows.next == 0 || windows.open.contains(&window));
    let active = cx.try_global::<MediaSessionHandle>()?;
    (open && window == active_shell_window(cx)).then(|| active.0.clone())
}

/// The media session of every shell window.
pub fn media_sessions(cx: &App) -> Vec<Entity<MediaSessionEntity>> {
    let windows = cx.try_global::<ShellWindows>();
    match windows.map(|windows| windows.media.values().cloned().collect::<Vec<_>>()) {
        Some(sessions) if !sessions.is_empty() => sessions,
        _ => cx
            .try_global::<MediaSessionHandle>()
            .map(|active| active.0.clone())
            .into_iter()
            .collect(),
    }
}

struct WindowPanels<V>(Vec<(GpuiWindowId, WeakEntity<V>)>);

impl<V: 'static> Global for WindowPanels<V> {}

/// Lets [`panel_in`] find `panel`, which was built for `window`'s dock.
pub fn note_window_panel<V: 'static>(panel: &Entity<V>, window: &Window, cx: &mut App) {
    if !cx.has_global::<WindowPanels<V>>() {
        cx.set_global(WindowPanels::<V>(Vec::new()));
    }
    let panels = &mut cx.global_mut::<WindowPanels<V>>().0;
    panels.retain(|(_, known)| known.upgrade().is_some());
    panels.push((window.window_handle().window_id(), panel.downgrade()));
}

/// The newest panel of type `V` built for the shell window `window`, shown or not; never another
/// window's.
pub fn panel_in<V: 'static>(window: WindowId, cx: &App) -> Option<Entity<V>> {
    let panels = &cx.try_global::<WindowPanels<V>>()?.0;
    panels
        .iter()
        .rev()
        .filter(|(built_for, _)| shell_window_of(*built_for, cx) == Some(window))
        .find_map(|(_, panel)| panel.upgrade())
}

/// The shell window `panel` was built for.
pub fn window_of_panel<V: 'static>(panel: &Entity<V>, cx: &App) -> Option<WindowId> {
    let panels = &cx.try_global::<WindowPanels<V>>()?.0;
    let (built_for, _) = panels
        .iter()
        .find(|(_, known)| known.entity_id() == panel.entity_id())?;
    shell_window_of(*built_for, cx)
}

/// The open shell window that takes over when `closing` closes; `closing` itself if it is the last.
pub fn next_shell_window(closing: WindowId, cx: &App) -> WindowId {
    cx.try_global::<ShellWindows>()
        .and_then(|windows| windows.open.iter().copied().find(|&open| open != closing))
        .unwrap_or(closing)
}

/// Every open shell window, the first window first.
pub fn open_shell_windows(cx: &App) -> Vec<WindowId> {
    cx.try_global::<ShellWindows>()
        .map_or_else(Vec::new, |windows| windows.open.iter().copied().collect())
}

/// The other open shell windows, the first window first: where a tab of `window` can move to.
pub fn other_shell_windows(window: WindowId, cx: &App) -> Vec<WindowId> {
    cx.try_global::<ShellWindows>()
        .map_or_else(Vec::new, |windows| {
            let others = windows.open.iter().copied();
            others.filter(|&open| open != window).collect()
        })
}

fn forget_window(cx: &mut App, closed: GpuiWindowId) {
    let windows = cx.default_global::<ShellWindows>();
    windows.owners.remove(&closed);
    windows.reported.remove(&closed);
    let Some(shell) = windows.shells.remove(&closed) else {
        return;
    };
    windows.open.remove(&shell);
    windows.shared_sessions.remove(&shell);
    windows.media.remove(&shell);
    forget_status_bar(shell, cx);
    forget_notices(shell, cx);
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) {
        let active = workspace.read(cx).active_window();
        if !is_shell_window_open(active, cx) {
            let heir = next_shell_window(active, cx);
            workspace.update(cx, |workspace, cx| workspace.activate_window(heir, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Empty, TestAppContext, WindowHandle};
    use hikari_document::{DocumentSession, SessionDiff, StagedOpen, text_import_file};

    use super::*;
    use crate::WorkspaceEntity;
    use crate::seams_adapters::MediaSessionChanged;
    use crate::video_preview::{PreviewSource, VideoChange, hide_from_video, show_on_video};

    #[gpui::test]
    fn panels_hear_of_an_edit_and_of_another_tab_with_the_same_selection(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let shared = cx.new(|cx| {
            let mut shared = SharedSessionEntity::new();
            shared.bind_workspace(&workspace, cx);
            shared
        });
        let session = workspace.update(cx, |workspace, cx| {
            workspace.create_new(cx);
            workspace.active_session_entity().expect("session")
        });
        cx.run_until_parked();

        let heard: Rc<RefCell<Vec<SessionDiff>>> = Rc::default();
        let record = Rc::clone(&heard);
        cx.update(|cx| {
            cx.subscribe(&shared, move |_, diff, _| record.borrow_mut().push(*diff))
                .detach();
        });
        session.update(cx, |session, cx| {
            session.replace_session(DocumentSession::new_empty_ass(), cx);
        });
        cx.run_until_parked();
        let diff = heard.borrow()[0];
        assert!(diff.document && !diff.selection);

        heard.borrow_mut().clear();
        workspace.update(cx, |workspace, cx| workspace.create_new(cx));
        cx.run_until_parked();
        let diff = heard.borrow()[0];
        assert!(diff.document && !diff.selection);
    }

    fn id(window: WindowHandle<Empty>) -> GpuiWindowId {
        gpui::AnyWindowHandle::from(window).window_id()
    }

    #[gpui::test]
    fn a_panel_belongs_to_the_window_it_was_built_for_until_that_closes(cx: &mut TestAppContext) {
        let [first, second] = std::array::from_fn(|_| cx.add_window(|_, _| Empty));
        let [(first_id, _kept), (second_id, second_panel)] = [first, second].map(|window| {
            window
                .update(cx, |_, window, cx| {
                    let shell = register_shell_window(window, cx);
                    let panel = cx.new(|_| Empty);
                    note_window_panel(&panel, window, cx);
                    (shell, panel)
                })
                .expect("open")
        });
        let found = |window, cx: &mut TestAppContext| cx.update(|cx| panel_in::<Empty>(window, cx));
        assert_ne!(found(first_id, cx), found(second_id, cx));
        assert_eq!(found(second_id, cx), Some(second_panel.clone()));

        second
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert_eq!(found(second_id, cx), None);
        assert!(found(first_id, cx).is_some());
    }

    #[gpui::test]
    fn dialogs_act_on_the_shell_window_they_came_from_and_strangers_on_none(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let [first, second, dialog, nested, stranger] =
            std::array::from_fn(|_| cx.add_window(|_, _| Empty));
        for (window, number) in [(first, 0), (second, 1)] {
            let registered = window.update(cx, |_, window, cx| register_shell_window(window, cx));
            assert_eq!(registered.expect("open"), WindowId(number));
        }
        for (window, owner) in [(dialog, second), (nested, dialog), (stranger, stranger)] {
            window
                .update(cx, |_, window, cx| {
                    adopt_window(window, Some(id(owner)), cx);
                })
                .expect("open");
        }
        let mut from = |window: WindowHandle<Empty>| {
            window
                .update(cx, |_, window, cx| command_window(Some(window), cx))
                .expect("open")
        };
        assert_eq!(from(first), Some(WindowId(0)));
        assert_eq!(from(nested), Some(WindowId(1)));
        assert_eq!(from(stranger), None);

        workspace.update(cx, |w, cx| w.activate_window(WindowId(1), cx));
        assert_eq!(cx.update(|cx| command_window(None, cx)), Some(WindowId(1)));

        second
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!is_shell_window_open(WindowId(1), cx));
            assert_eq!(command_window(None, cx), Some(WindowId(0)));
        });
    }

    #[gpui::test]
    fn a_preview_redraws_the_video_of_its_own_window_whichever_is_active(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
        });
        let redrawn: Rc<RefCell<Vec<u32>>> = Rc::default();
        for number in [0, 1] {
            let window = cx.add_window(|_, _| Empty);
            let shell = window.update(cx, |_, window, cx| register_shell_window(window, cx));
            assert_eq!(shell.expect("open"), WindowId(number));
            let record = Rc::clone(&redrawn);
            cx.update(|cx| {
                let media = media_session_in(WindowId(number), cx).expect("media");
                cx.subscribe(&media, move |_, event: &MediaSessionChanged, _| {
                    if event.preview_changed {
                        record.borrow_mut().push(number);
                    }
                })
                .detach();
            });
        }
        let session = workspace.update(cx, |workspace, cx| {
            let document = workspace.create_new_in(WindowId(0), cx);
            workspace.create_new_in(WindowId(1), cx);
            workspace.activate_window(WindowId(0), cx);
            workspace.session_entity(document).expect("session")
        });

        let unchanged: VideoChange = Rc::new(|document, _| document.clone());
        cx.update(|cx| show_on_video(PreviewSource::Layers(WindowId(0)), &session, unchanged, cx));
        workspace.update(cx, |w, cx| w.activate_window(WindowId(1), cx));
        cx.update(|cx| hide_from_video(PreviewSource::Layers(WindowId(0)), cx));
        cx.run_until_parked();
        assert_eq!(*redrawn.borrow(), [0, 0]);
    }

    #[gpui::test]
    fn closing_windows_never_leaves_a_closed_one_active(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let windows: [_; 3] = std::array::from_fn(|_| cx.add_window(|_, _| Empty));
        for window in windows {
            window
                .update(cx, |_, window, cx| register_shell_window(window, cx))
                .expect("open");
        }
        let close = |n: usize, cx: &mut TestAppContext| {
            windows[n]
                .update(cx, |_, window, _| window.remove_window())
                .expect("open");
            cx.run_until_parked();
        };
        close(0, cx);
        workspace.update(cx, |w, cx| {
            w.create_new_in(WindowId(2), cx);
            w.activate_window(WindowId(2), cx);
        });
        let heir = cx.update(|cx| next_shell_window(WindowId(2), cx));
        workspace.update(cx, |w, cx| w.discard_window(WindowId(2), heir, cx));
        assert_eq!(
            workspace.read_with(cx, |w, _| w.active_window()),
            WindowId(1)
        );
        workspace.update(cx, |w, cx| w.activate_window(WindowId(2), cx));
        close(2, cx);

        let staged = StagedOpen {
            path: "late.ass".into(),
            loaded: text_import_file(&[]),
            file_bytes: Vec::new(),
            replaces: None,
        };
        workspace.update(cx, |w, cx| {
            let id = w.activate_staged(staged, cx).expect("opens");
            assert_eq!(w.window_of(id), Some(WindowId(1)));
            assert_eq!(w.active_in(WindowId(1)), Some(id));
        });
    }
}
