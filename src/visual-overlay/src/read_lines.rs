use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, SharedString, Subscription, WeakEntity,
    Window, prelude::*,
};
use hikari_document::{DocumentSession, Selection, SessionSerial};
use hikari_seams::Timecodes;
use hikari_settings::WindowId;
use hikari_shell::controls::Button;
use hikari_shell::{
    DocumentSessionEntity, InlineBarParts, InlineBarSeverity, WorkspaceHandle, inline_bar,
    media_session_in, post_undo_notice,
};
use hikari_subtitle::Line;

use crate::grid_lines::ShownLines;
use crate::host::{commit_typed_text, editable_session_entity};
use crate::motion_window::tr;
use crate::views::translate;
use crate::window_tools::active_shell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Wanted {
    Active,
    Selected,
    /// The selected lines the Grid's filter shows.
    Shown,
}

/// What became of the lines a tool read. It may write only to lines that are `AsRead`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Standing {
    AsRead,
    Changed,
    Gone,
    NoVideo,
    OtherVideo,
    OtherTab,
    ReadOnly,
    Closed,
}

impl Standing {
    fn message(self) -> Option<&'static str> {
        match self {
            Self::AsRead | Self::Closed => None,
            Self::Changed => Some("tracking-the-lines-changed"),
            Self::Gone => Some("tracking-the-lines-are-gone"),
            Self::NoVideo => Some("video-open-a-video-first"),
            Self::OtherVideo => Some("tracking-the-video-changed"),
            Self::OtherTab => Some("tracking-the-lines-are-in-another-tab"),
            Self::ReadOnly => Some("video-the-subtitles-are-read-only"),
        }
    }

    fn can_read_again(self) -> bool {
        matches!(self, Self::Changed | Self::OtherVideo)
    }
}

#[derive(Clone, PartialEq)]
struct Video {
    path: Option<PathBuf>,
    timecodes: Timecodes,
}

impl Video {
    fn of(shell: WindowId, cx: &App) -> Option<Self> {
        let media = media_session_in(shell, cx)?;
        let timeline = media.read(cx).timeline();
        timeline.video()?;
        Some(Self {
            path: timeline.video_path().map(ToOwned::to_owned),
            timecodes: timeline.timecodes().clone(),
        })
    }

    fn is_open(video: Option<&Self>, shell: WindowId, cx: &App) -> bool {
        let media = media_session_in(shell, cx);
        let timeline = media.as_ref().map(|media| media.read(cx).timeline());
        match (video, timeline.filter(|open| open.video().is_some())) {
            (Some(video), Some(open)) => {
                video.path.as_deref() == open.video_path() && video.timecodes == *open.timecodes()
            }
            (None, None) => true,
            _ => false,
        }
    }
}

fn has_video(shell: WindowId, cx: &App) -> bool {
    media_session_in(shell, cx).is_some_and(|media| media.read(cx).timeline().video().is_some())
}

/// The lines a typesetting window reads and writes, whatever is selected meanwhile.
pub(crate) struct ReadLines {
    shell: WindowId,
    wanted: Wanted,
    any_window: bool,
    session: WeakEntity<DocumentSessionEntity>,
    serial: SessionSerial,
    snapshot: DocumentSession,
    video: Option<Option<Video>>,
    last: Standing,
    watch: Vec<Subscription>,
}

fn wanted_selection(
    session: &DocumentSession,
    wanted: Wanted,
    shell: WindowId,
    cx: &App,
) -> Selection {
    let selection = session.selection();
    let filter = (wanted == Wanted::Shown).then(|| ShownLines::now(shell, cx));
    match wanted {
        Wanted::Active => selection
            .active
            .map_or_else(Selection::default, Selection::single),
        Wanted::Selected | Wanted::Shown => Selection {
            active: selection.active,
            selected: selection
                .selected
                .iter()
                .copied()
                .filter(|id| filter.as_ref().is_none_or(|shown| shown.contains(*id)))
                .collect(),
            ..Selection::default()
        },
    }
}

fn copy_with(session: &DocumentSession, selection: Selection) -> DocumentSession {
    let mut copy = session.read_only_copy();
    copy.set_selection(selection);
    copy
}

fn covers_the_same(read: &Line, now: &Line) -> bool {
    read.start.value == now.start.value
        && read.end.value == now.end.value
        && read.comment == now.comment
        && read.visibility == now.visibility
}

impl ReadLines {
    pub(crate) fn read(shell: WindowId, wanted: Wanted, cx: &mut App) -> Option<Self> {
        commit_typed_text(shell, cx);
        let entity = editable_session_entity(shell, cx)?;
        let selection = wanted_selection(entity.read(cx).session(), wanted, shell, cx);
        Some(Self::of(shell, wanted, &entity, selection, cx))
    }

    fn of(
        shell: WindowId,
        wanted: Wanted,
        entity: &Entity<DocumentSessionEntity>,
        selection: Selection,
        cx: &App,
    ) -> Self {
        let session = entity.read(cx).session();
        Self {
            shell,
            wanted,
            any_window: false,
            session: entity.downgrade(),
            serial: session.serial(),
            snapshot: copy_with(session, selection),
            video: None,
            last: Standing::AsRead,
            watch: Vec::new(),
        }
    }

    /// The lines hold for the video that is open now only.
    pub(crate) fn on_video(mut self, cx: &App) -> Self {
        self.video = Some(Video::of(self.shell, cx));
        self
    }

    /// The tool has one window for the program, so the selection it offers is the active window's.
    pub(crate) fn for_any_window(mut self) -> Self {
        self.any_window = true;
        self
    }

    pub(crate) fn shell(&self) -> WindowId {
        self.shell
    }

    pub(crate) fn session(&self) -> Option<Entity<DocumentSessionEntity>> {
        self.session.upgrade()
    }

    /// The document as last read, with the tool's own lines selected.
    pub(crate) fn snapshot(&self) -> &DocumentSession {
        &self.snapshot
    }

    fn is_empty(&self) -> bool {
        self.snapshot.selection().selected.is_empty()
    }

    pub(crate) fn standing(&self, cx: &App) -> Standing {
        let workspace = cx.try_global::<WorkspaceHandle>().map(|w| w.0.read(cx));
        let Some((workspace, entity)) = workspace.zip(self.session()) else {
            return Standing::Closed;
        };
        let Some(document) = workspace.document_of(&entity) else {
            return Standing::Closed;
        };
        if workspace.active_in(self.shell) != Some(document) {
            return Standing::OtherTab;
        }
        let standing = self.in_document(entity.read(cx).session());
        if standing == Standing::AsRead
            && let Some(video) = &self.video
            && !Video::is_open(video.as_ref(), self.shell, cx)
        {
            if has_video(self.shell, cx) {
                return Standing::OtherVideo;
            }
            return Standing::NoVideo;
        }
        standing
    }

    /// Whether work that began before the user left the tab may still be written to the lines.
    pub(crate) fn can_finish(&self, cx: &App) -> bool {
        match self.standing(cx) {
            Standing::AsRead => true,
            Standing::OtherTab => self.session().is_some_and(|entity| {
                self.in_document(entity.read(cx).session()) == Standing::AsRead
            }),
            _ => false,
        }
    }

    fn in_document(&self, now: &DocumentSession) -> Standing {
        let read = &self.snapshot.selection().selected;
        let left = read.iter().filter(|id| now.document().line(**id).is_some());
        if now.serial() != self.serial || (left.clone().next().is_none() && !self.is_empty()) {
            return Standing::Gone;
        }
        let unchanged = left.clone().count() == read.len()
            && left.into_iter().all(|id| {
                let lines = self
                    .snapshot
                    .document()
                    .line(*id)
                    .zip(now.document().line(*id));
                lines.is_some_and(|(read, now)| covers_the_same(read, now))
            });
        if !unchanged {
            Standing::Changed
        } else if now.is_protected() || now.is_read_only() {
            Standing::ReadOnly
        } else {
            Standing::AsRead
        }
    }

    /// Reads the lines again where that keeps what the tool worked out from their times. The flag
    /// says whether anything is new.
    fn refresh(&mut self, cx: &App) -> (Standing, bool) {
        let standing = self.standing(cx);
        let mut news = std::mem::replace(&mut self.last, standing) != standing;
        if standing == Standing::AsRead
            && let Some(entity) = self.session()
        {
            let session = entity.read(cx).session();
            if session.revision() != self.snapshot.revision() {
                self.snapshot = copy_with(session, self.snapshot.selection().clone());
                news = true;
            }
        }
        (standing, news)
    }

    /// Takes in what is still being typed, before a write.
    pub(crate) fn settle(&mut self, cx: &mut App) -> Standing {
        if let Some(entity) = self.session() {
            entity.update(cx, |session, cx| session.commit_draft(cx));
        }
        self.refresh(cx).0
    }

    /// Takes the selection as it is now, for a tool that works on whatever is selected.
    pub(crate) fn follow_selection(&mut self, cx: &App) {
        let Some(entity) = editable_session_entity(self.shell, cx)
            .filter(|entity| entity.entity_id() == self.session.entity_id())
        else {
            return;
        };
        let session = entity.read(cx).session();
        self.serial = session.serial();
        self.snapshot = copy_with(
            session,
            wanted_selection(session, self.wanted, self.shell, cx),
        );
        self.last = Standing::AsRead;
    }

    pub(crate) fn stop_watching(&mut self) {
        self.watch.clear();
    }

    fn offered_shell(&self, cx: &App) -> WindowId {
        if self.any_window {
            active_shell(cx)
        } else {
            self.shell
        }
    }

    /// Whether other lines than these are selected.
    pub(crate) fn others_selected(&self, cx: &App) -> bool {
        let shell = self.offered_shell(cx);
        let Some(entity) = editable_session_entity(shell, cx)
            .filter(|_| self.video.is_none() || has_video(shell, cx))
        else {
            return false;
        };
        let now = wanted_selection(entity.read(cx).session(), self.wanted, shell, cx);
        let same = entity.entity_id() == self.session.entity_id()
            && entity.read(cx).session().serial() == self.serial
            && now.selected == self.snapshot.selection().selected;
        !same && !now.selected.is_empty()
    }

    pub(crate) fn read_selected(&self, cx: &mut App) -> Option<Self> {
        let read = Self::read(self.offered_shell(cx), self.wanted, cx)?;
        Some(self.as_this(read, cx)).filter(|lines| !lines.is_empty())
    }

    /// The same lines as they are now, without the deleted ones.
    pub(crate) fn read_again(&self, cx: &mut App) -> Option<Self> {
        commit_typed_text(self.shell, cx);
        let entity = self.session()?;
        let mut selection = self.snapshot.selection().clone();
        let document = entity.read(cx).document();
        selection.selected.retain(|id| document.line(*id).is_some());
        selection.active = selection
            .active
            .filter(|id| document.line(*id).is_some())
            .or_else(|| selection.selected.first().copied());
        let read = Self::of(self.shell, self.wanted, &entity, selection, cx);
        Some(self.as_this(read, cx)).filter(|lines| !lines.is_empty())
    }

    fn as_this(&self, mut read: Self, cx: &App) -> Self {
        read.any_window = self.any_window;
        if self.video.is_some() {
            read = read.on_video(cx);
        }
        read
    }

    /// Runs `edit` with the tool's lines selected and offers to undo the step it made. The user's
    /// own selection comes back, unless `edit` selects the lines it made.
    pub(crate) fn write<R, E>(
        &self,
        title: impl Into<SharedString>,
        cx: &mut App,
        edit: impl FnOnce(&mut DocumentSession) -> Result<R, E>,
    ) -> Option<Result<R, E>> {
        let entity = self.session()?;
        let own = self.snapshot.selection();
        let (done, stepped) = entity.update(cx, |session, cx| {
            session.update_session(cx, |session| {
                let users = session.selection().clone();
                let before = session.content_id();
                session.set_selection(own.clone());
                let done = edit(session);
                if done.is_err() || session.selection() == own {
                    session.set_selection(users);
                }
                (done, session.content_id() != before)
            })
        });
        if stepped && done.is_ok() {
            let count = own.selected.len() as i64;
            let text = tr(cx, "tracking-applied-to-line-s", Some(count), &[]);
            post_undo_notice(&entity, title, text, cx);
        }
        Some(done)
    }
}

/// A window that works on [`ReadLines`] without blocking the document.
pub(crate) trait LineTool: Sized + 'static {
    /// Whether the tool always works on the current selection.
    const FOLLOWS_SELECTION: bool = false;

    fn lines(&mut self) -> &mut ReadLines;
    /// The lines can be written to or not any more, or say something else.
    fn lines_moved(&mut self, cx: &mut Context<Self>);
    fn read_again(&mut self, cx: &mut Context<Self>);
    fn use_selected(&mut self, cx: &mut Context<Self>);
    /// Closes the window because its document closed.
    fn dismiss(&mut self, cx: &mut Context<Self>);
}

fn notice_change<T: LineTool>(tool: &mut T, cx: &mut Context<T>) {
    let (standing, news) = tool.lines().refresh(cx);
    if standing == Standing::Closed {
        tool.dismiss(cx);
        return;
    }
    if news || T::FOLLOWS_SELECTION {
        tool.lines_moved(cx);
    }
    cx.notify();
}

/// Keeps `tool` told about its lines. Call it again after the tool takes other lines.
pub(crate) fn watch_lines<T: LineTool>(tool: &mut T, cx: &mut Context<T>) {
    let lines = tool.lines();
    let (shell, session) = (lines.shell, lines.session());
    let workspace = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone());
    let mut watch = Vec::new();
    watch.extend(workspace.map(|w| cx.observe(&w, |tool, _, cx| notice_change(tool, cx))));
    watch.extend(session.map(|s| cx.observe(&s, |tool, _, cx| notice_change(tool, cx))));
    if let Some(media) = media_session_in(shell, cx) {
        let mut known = Video::of(shell, cx);
        watch.push(cx.observe(&media, move |tool, _, cx| {
            if !Video::is_open(known.as_ref(), shell, cx) {
                known = Video::of(shell, cx);
                notice_change(tool, cx);
            }
        }));
    }
    tool.lines().watch = watch;
}

fn action<T: LineTool>(
    id: &'static str,
    label: &'static str,
    tool: &WeakEntity<T>,
    run: fn(&mut T, &mut Context<T>),
    cx: &App,
) -> Button {
    let tool = tool.clone();
    Button::new(id, translate(cx, label)).on_click(move |_, _, cx| {
        let _ = tool.update(cx, run);
    })
}

/// Why the tool can't write to its lines now, with the way out.
pub(crate) fn lines_bar<T: LineTool>(
    lines: &ReadLines,
    tool: &WeakEntity<T>,
    window: &Window,
    cx: &App,
) -> Option<Div> {
    let standing = lines.standing(cx);
    let text = translate(cx, standing.message()?);
    let mut actions = Vec::new();
    if standing.can_read_again() {
        let label = "tracking-read-the-lines-again";
        actions.push(action(label, label, tool, T::read_again, cx).into_any_element());
    }
    if T::FOLLOWS_SELECTION && standing != Standing::ReadOnly && lines.others_selected(cx) {
        actions.push(use_selected_button(lines, tool, cx));
    }
    let parts = InlineBarParts {
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text,
        actions,
        on_close: None,
    };
    let bar = inline_bar("read-lines-bar", parts, window, cx);
    Some(gpui::div().w_full().flex_none().child(bar))
}

pub(crate) fn use_selected_button<T: LineTool>(
    lines: &ReadLines,
    tool: &WeakEntity<T>,
    cx: &App,
) -> AnyElement {
    let label = "tracking-use-the-selected-lines";
    action(label, label, tool, T::use_selected, cx)
        .disabled(!lines.others_selected(cx))
        .into_any_element()
}

pub(crate) fn current_frame_button<T: 'static>(
    enabled: bool,
    tool: &WeakEntity<T>,
    run: fn(&mut T, &mut Context<T>),
    cx: &App,
) -> AnyElement {
    let (tool, label) = (tool.clone(), "tracking-use-the-current-frame");
    Button::new(label, translate(cx, label))
        .disabled(!enabled)
        .on_click(move |_, _, cx| {
            let _ = tool.update(cx, run);
        })
        .into_any_element()
}
