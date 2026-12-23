use std::rc::Rc;

use gpui::{
    AnyView, App, Context, Entity, FocusHandle, Focusable, Render, SharedString, Subscription,
    Task, Window,
};
use hikari_document::DocumentId;
use hikari_settings::WindowId;
use serde_json::Value;

use super::{LocaleChanged, WorkspaceChanged, WorkspaceEntity};
use crate::commands::CommandError;
use crate::seams_adapters::{I18nHandle, WorkspaceHandle};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ViewTabId(pub u64);

/// A tab: a document, or a [`TabView`] such as the Changes page.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TabId {
    Document(DocumentId),
    View(ViewTabId),
}

impl TabId {
    pub fn document(self) -> Option<DocumentId> {
        match self {
            Self::Document(id) => Some(id),
            Self::View(_) => None,
        }
    }

    pub fn view(self) -> Option<ViewTabId> {
        match self {
            Self::Document(_) => None,
            Self::View(id) => Some(id),
        }
    }
}

impl From<DocumentId> for TabId {
    fn from(id: DocumentId) -> Self {
        Self::Document(id)
    }
}

impl From<ViewTabId> for TabId {
    fn from(id: ViewTabId) -> Self {
        Self::View(id)
    }
}

/// What the shell shows for a view tab: a copy, taken again whenever the view notifies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewTabState {
    pub title: SharedString,
    pub icon: &'static str,
    /// Shown instead of the title when the pointer rests on the tab.
    pub tooltip: Option<SharedString>,
    pub changed: bool,
    /// The commands the tab runs itself while it is current, and whether each is enabled.
    pub commands: Vec<(&'static str, bool)>,
    /// The panel whose user guide page F1 opens while the tab is current.
    pub guide_panel: Option<&'static str>,
}

/// The content of a tab that isn't a document. It is never saved, autosaved, recovered or
/// restored after a restart. Its entity is released once the tab has closed.
///
/// The tab can move to another window, so the view must not keep a `Window` or a subscription
/// bound to one.
///
/// [`may_close`](Self::may_close) and [`run_command`](Self::run_command) update the view, which
/// panics while it is already being updated. A listener of the view that dispatches a command the
/// tab may handle, such as a Save button, must do so in `window.defer`.
pub trait TabView: Render + Focusable {
    /// Opening a second view with the same key selects the open tab.
    fn tab_key(&self) -> SharedString;

    fn tab_state(&self, cx: &App) -> ViewTabState;

    /// Asked before the tab closes while [`ViewTabState::changed`]; `false` stops the whole close.
    /// It must not discard anything: a later question can still cancel the close.
    fn may_close(&mut self, _: &mut Window, _: &mut Context<Self>) -> Task<bool> {
        Task::ready(true)
    }

    /// Runs one of [`ViewTabState::commands`].
    fn run_command(
        &mut self,
        id: &str,
        _args: &Value,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        Err(CommandError::NoHandler(id.to_owned()))
    }
}

trait TabContent {
    fn view(&self) -> AnyView;
    fn focus(&self, cx: &App) -> FocusHandle;
    fn may_close(&self, window: &mut Window, cx: &mut App) -> Task<bool>;
    fn run_command(
        &self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Value, CommandError>;
}

impl<V: TabView> TabContent for Entity<V> {
    fn view(&self) -> AnyView {
        self.clone().into()
    }

    fn focus(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus_handle(cx)
    }

    fn may_close(&self, window: &mut Window, cx: &mut App) -> Task<bool> {
        self.update(cx, |view, cx| view.may_close(window, cx))
    }

    fn run_command(
        &self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        self.update(cx, |view, cx| view.run_command(id, args, window, cx))
    }
}

pub(super) struct ViewTab {
    pub(super) window: WindowId,
    key: SharedString,
    state: ViewTabState,
    content: Rc<dyn TabContent>,
    _watches: Vec<Subscription>,
}

/// The view tab a window shows, and the document it showed before.
#[derive(Clone, Copy)]
pub(super) struct ShownView {
    id: ViewTabId,
    behind: Option<DocumentId>,
}

/// Opens `view` as a tab after `window`'s current one and selects it. If a tab with the same key
/// is open in any window, that one is selected and `view` is dropped.
pub fn open_view_tab<V: TabView>(
    view: Entity<V>,
    window: WindowId,
    cx: &mut App,
) -> Option<ViewTabId> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let key = view.read(cx).tab_key();
    if let Some(open) = workspace.read(cx).find_view(&key) {
        workspace.update(cx, |ws, cx| ws.select_tab(open.into(), cx));
        return Some(open);
    }
    let state = view.read(cx).tab_state(cx);
    let id = workspace.update(cx, |ws, _| ws.take_view_id());
    let refresh = {
        let workspace = workspace.downgrade();
        move |view: &Entity<V>, cx: &mut App| {
            let state = view.read(cx).tab_state(cx);
            let _ = workspace.update(cx, |ws, cx| ws.set_view_state(id, state, cx));
        }
    };
    let mut watches = Vec::new();
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) {
        let view = view.downgrade();
        let refresh = refresh.clone();
        watches.push(cx.subscribe(&i18n, move |_, _: &LocaleChanged, cx| {
            if let Some(view) = view.upgrade() {
                refresh(&view, cx);
            }
        }));
    }
    watches.push(cx.observe(&view, move |view, cx| refresh(&view, cx)));
    let tab = ViewTab {
        window,
        key,
        state,
        content: Rc::new(view),
        _watches: watches,
    };
    workspace.update(cx, |ws, cx| ws.add_view(id, tab, cx));
    Some(id)
}

/// Asks the view tab whether it may close; `None` if it is closed or has no changes.
pub fn ask_view_to_close(id: ViewTabId, window: &mut Window, cx: &mut App) -> Option<Task<bool>> {
    let content = {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let tab = workspace.views.get(&id).filter(|tab| tab.state.changed)?;
        Rc::clone(&tab.content)
    };
    Some(content.may_close(window, cx))
}

pub(crate) fn run_view_command(
    tab: ViewTabId,
    id: &str,
    args: &Value,
    window: &mut Window,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let content = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).views.get(&tab))
        .map(|tab| Rc::clone(&tab.content))
        .ok_or_else(|| CommandError::NoHandler(id.to_owned()))?;
    content.run_command(id, args, window, cx)
}

impl WorkspaceEntity {
    /// Every tab of every window, in tab order; [`open_documents`](Self::open_documents) are the
    /// documents among them.
    pub fn tabs(&self) -> &[TabId] {
        &self.tab_order
    }

    pub fn tabs_in(&self, window: WindowId) -> impl Iterator<Item = TabId> + '_ {
        self.tab_order
            .iter()
            .copied()
            .filter(move |&tab| self.tab_window(tab) == Some(window))
    }

    pub fn tab_window(&self, tab: TabId) -> Option<WindowId> {
        match tab {
            TabId::Document(id) => self.window_of(id),
            TabId::View(id) => self.views.get(&id).map(|tab| tab.window),
        }
    }

    /// The tab `window` shows. While that is a view tab, the window has no active document.
    pub fn current_tab(&self, window: WindowId) -> Option<TabId> {
        self.shown_views
            .get(&window)
            .map(|shown| shown.id.into())
            .or_else(|| self.active_in(window).map(TabId::Document))
    }

    /// The document `window` shows, or showed before its current view tab.
    pub fn last_document_in(&self, window: WindowId) -> Option<DocumentId> {
        self.active_in(window)
            .or_else(|| self.shown_views.get(&window)?.behind)
            .filter(|id| self.open_order.contains(id))
    }

    /// Shows `tab` in its window and activates that window.
    pub fn select_tab(&mut self, tab: TabId, cx: &mut Context<Self>) -> bool {
        let id = match tab {
            TabId::Document(id) => return self.set_active(id, cx),
            TabId::View(id) => id,
        };
        let Some(window) = self.views.get(&id).map(|tab| tab.window) else {
            return false;
        };
        let shown = self.current_tab(window) == Some(tab);
        if shown && window == self.active_window {
            return false;
        }
        if !shown {
            self.show_tab(window, Some(tab), cx);
        }
        self.activate_window(window, cx);
        cx.notify();
        true
    }

    pub fn close_tab(&mut self, tab: TabId, cx: &mut Context<Self>) -> bool {
        match tab {
            TabId::Document(id) => self.close(id, cx),
            TabId::View(id) => self.close_view(id, cx),
        }
    }

    fn close_view(&mut self, id: ViewTabId, cx: &mut Context<Self>) -> bool {
        if !self.views.contains_key(&id) {
            return false;
        }
        self.drop_tab(id.into(), cx);
        cx.emit(WorkspaceChanged::TabLabelsChanged);
        cx.notify();
        true
    }

    pub fn find_view(&self, key: &str) -> Option<ViewTabId> {
        self.views
            .iter()
            .find_map(|(&id, tab)| (tab.key == key).then_some(id))
    }

    pub fn view_state(&self, id: ViewTabId) -> Option<&ViewTabState> {
        self.views.get(&id).map(|tab| &tab.state)
    }

    /// The view tab's content and the handle that focuses it.
    pub fn view(&self, id: ViewTabId, cx: &App) -> Option<(AnyView, FocusHandle)> {
        let content = &self.views.get(&id)?.content;
        Some((content.view(), content.focus(cx)))
    }

    /// The active window's view tab if it runs the command `id` itself, and whether it can now.
    pub(crate) fn view_command(&self, id: &str) -> Option<(ViewTabId, bool)> {
        let shown = self.shown_views.get(&self.active_window)?.id;
        let commands = &self.views.get(&shown)?.state.commands;
        commands
            .iter()
            .find_map(|&(command, enabled)| (command == id).then_some((shown, enabled)))
    }

    fn take_view_id(&mut self) -> ViewTabId {
        let id = ViewTabId(self.next_view);
        self.next_view += 1;
        id
    }

    fn add_view(&mut self, id: ViewTabId, tab: ViewTab, cx: &mut Context<Self>) {
        let after = self
            .current_tab(tab.window)
            .and_then(|current| self.tab_order.iter().position(|&open| open == current))
            .map_or(self.tab_order.len(), |at| at + 1);
        self.views.insert(id, tab);
        self.edit_tabs(|tabs| tabs.insert(after, id.into()));
        self.select_tab(id.into(), cx);
    }

    fn set_view_state(&mut self, id: ViewTabId, state: ViewTabState, cx: &mut Context<Self>) {
        if let Some(tab) = self.views.get_mut(&id)
            && tab.state != state
        {
            tab.state = state;
            cx.emit(WorkspaceChanged::TabLabelsChanged);
            cx.notify();
        }
    }

    pub(super) fn show_tab(
        &mut self,
        window: WindowId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = tab.and_then(TabId::view) else {
            self.show_in(window, tab.and_then(TabId::document), cx);
            return;
        };
        let behind = self.last_document_in(window);
        if self.active_in(window).is_some() {
            self.show_in(window, None, cx);
        }
        self.shown_views.insert(window, ShownView { id, behind });
        cx.emit(WorkspaceChanged::TabLabelsChanged);
    }

    /// Takes `tab` out of the tabs; if its window showed it, another one takes its place.
    pub(super) fn drop_tab(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let at = self.tab_index(tab);
        let shown_in = self
            .tab_window(tab)
            .filter(|&window| self.current_tab(window) == Some(tab));
        self.edit_tabs(|tabs| tabs.retain(|&open| open != tab));
        match tab {
            TabId::Document(id) => drop(self.document_windows.remove(&id)),
            TabId::View(id) => drop(self.views.remove(&id)),
        }
        if let Some(window) = shown_in {
            let next = self.tab_taking_place(window, at);
            self.show_tab(window, next, cx);
        }
    }

    /// The one place that changes the tab order, so that `open_order` always follows it.
    pub(super) fn edit_tabs(&mut self, edit: impl FnOnce(&mut Vec<TabId>)) {
        edit(&mut self.tab_order);
        self.open_order.clear();
        self.open_order
            .extend(self.tab_order.iter().filter_map(|tab| tab.document()));
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Empty, IntoElement, TestAppContext, VisualTestContext};

    use super::*;
    use crate::commands::{CommandAvailability, CommandRegistry};

    const FIRST: WindowId = WindowId(0);
    const SECOND: WindowId = WindowId(1);

    struct Page {
        focus: FocusHandle,
        title: &'static str,
        saves: usize,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl Focusable for Page {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl TabView for Page {
        fn tab_key(&self) -> SharedString {
            "page".into()
        }

        fn tab_state(&self, _: &App) -> ViewTabState {
            ViewTabState {
                title: self.title.into(),
                commands: vec![("GLOBAL_SAVE_SUBS", true), ("GLOBAL_UNDO", false)],
                ..Default::default()
            }
        }

        fn run_command(
            &mut self,
            _: &str,
            _: &Value,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Result<Value, CommandError> {
            self.saves += 1;
            Ok(Value::Null)
        }
    }

    fn page(cx: &mut App) -> Entity<Page> {
        cx.new(|cx| Page {
            focus: cx.focus_handle(),
            title: "Page",
            saves: 0,
        })
    }

    fn workspace(cx: &mut TestAppContext) -> Entity<WorkspaceEntity> {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        workspace
    }

    #[gpui::test]
    fn a_view_tab_has_a_place_among_the_documents_but_is_not_one(cx: &mut TestAppContext) {
        let ws = workspace(cx);
        let (a, b, c) = ws.update(cx, |ws, cx| {
            let a = ws.create_new(cx);
            let b = ws.create_new(cx);
            let c = ws.create_new_in(SECOND, cx);
            ws.set_active(a, cx);
            (a, b, c)
        });
        let shown = cx.update(page);
        let released = shown.downgrade();
        let view = cx
            .update(|cx| open_view_tab(shown, FIRST, cx))
            .expect("a workspace");
        let again = cx.update(|cx| {
            let second = page(cx);
            open_view_tab(second, SECOND, cx)
        });
        assert_eq!(again, Some(view));

        ws.update(cx, |ws, cx| {
            let tab = TabId::View(view);
            assert_eq!(ws.tabs(), [a.into(), tab, b.into(), c.into()]);
            assert_eq!(ws.open_documents(), [a, b, c]);
            assert_eq!(ws.current_tab(FIRST), Some(tab));
            assert_eq!(
                (ws.active_document(), ws.last_document_in(FIRST)),
                (None, Some(a))
            );

            assert!(ws.move_tab(tab, SECOND, 0, cx));
            assert_eq!(ws.tabs(), [a.into(), b.into(), tab, c.into()]);
            assert_eq!((ws.active_window(), ws.active_document()), (SECOND, None));
            assert_eq!(ws.active_in(FIRST), Some(b), "the next tab takes its place");

            assert!(ws.close_tab(tab, cx));
            assert_eq!(ws.current_tab(SECOND), Some(c.into()));
            assert_eq!(ws.active_document(), Some(c));
            assert_eq!(ws.open_documents(), [a, b, c]);
        });
        cx.run_until_parked();
        assert!(released.upgrade().is_none());
    }

    #[gpui::test]
    fn the_current_view_tab_runs_its_own_commands(cx: &mut TestAppContext) {
        let ws = workspace(cx);
        cx.update(|cx| {
            let mut registry = CommandRegistry::with_builtin_actions();
            registry.register_handler("GLOBAL_SAVE_SUBS", |_, _, _| Ok("document".into()));
            registry.register_handler("GLOBAL_UNDO", |_, _, _| Ok(Value::Null));
            cx.set_global(registry);
        });
        let document = ws.update(cx, |ws, cx| ws.create_new(cx));
        let shown = cx.update(page);
        let view = cx.update(|cx| open_view_tab(shown.clone(), FIRST, cx));
        let window = cx.add_window(|_, _| Empty);
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let save = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, Some(window), cx)
            })
        };
        let undo = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                cx.global::<CommandRegistry>()
                    .availability("GLOBAL_UNDO", cx)
            })
        };

        assert_eq!(save(cx), Ok(Value::Null));
        assert_eq!(shown.read_with(cx, |page, _| page.saves), 1);
        assert_eq!(undo(cx), CommandAvailability::Disabled(None));

        shown.update(cx, |page, cx| {
            page.title = "Renamed";
            cx.notify();
        });
        ws.update(cx, |ws, cx| {
            let state = ws.view_state(view.expect("open")).expect("open");
            assert_eq!(state.title, "Renamed");
            ws.set_active(document, cx);
        });
        assert_eq!(save(cx), Ok("document".into()));
        assert_eq!(undo(cx), CommandAvailability::Enabled);
    }
}
