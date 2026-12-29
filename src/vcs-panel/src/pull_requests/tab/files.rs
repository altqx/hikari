use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{Button, ControlColours, ICON, ScrollBar, icon_element, rgba};
use hikari_shell::{EmptyStateView, LocaleDirectionExt as _};
use hikari_vcs::hosts::HostKind;
use hikari_vcs::hosts::discussion::{TextLine, Thread};
use hikari_vcs::{
    Compared, FileVersion, GitEngine, LinePlaces, RequestedBranch, RequestedChanges, RequestedFile,
    RequestedFileKind, TrustMode, VcsFailure, VcsProblem,
};

use super::remark::{draft_id, thread_id};
use super::view::{PullRequestView, Section};
use crate::source_control::{
    Action, ChangesView, Flow, Remark, Remarks, ShownFile, Stop, Where, column, direction,
    file_icon, filling, one_line, tr, tr_args,
};

const GAP: f32 = 8.0;
const LIST_WIDTH: f32 = 220.0;
const ROW_HEIGHT: f32 = 24.0;
/// GitHub takes comments only on the text lines its page shows around a change.
const GITHUB_REACH: usize = 3;

const FETCH: Action = Action {
    doing: "source-control-pr-fetching",
    failed: "source-control-pr-not-fetched",
    reaches_server: true,
};

#[derive(Default)]
enum Changes {
    #[default]
    Unread,
    Reading,
    /// The commits aren't here, and Git may not fetch in an untrusted folder.
    Untrusted,
    Failed(SharedString),
    Read(RequestedChanges),
}

/// The Files section.
#[derive(Default)]
pub(super) struct Files {
    changes: Changes,
    picked: Option<usize>,
    picked_path: Option<String>,
    pub view: Option<Entity<ChangesView>>,
    /// Where the Lines of outdated threads are now, by thread.
    moved: HashMap<String, TextLine>,
    finding: Option<Task<()>>,
    focus: Option<FocusHandle>,
    scroll: ScrollHandle,
}

impl Files {
    pub fn is_unread(&self) -> bool {
        matches!(self.changes, Changes::Unread)
    }

    /// Reads the files again when the tab shows next, for other commits.
    pub fn forget(&mut self) {
        self.changes = Changes::Unread;
        self.moved.clear();
    }

    pub fn changes(&self) -> Option<&RequestedChanges> {
        match &self.changes {
            Changes::Read(changes) => Some(changes),
            _ => None,
        }
    }

    pub fn count(&self) -> Option<usize> {
        self.changes().map(|changes| changes.files.len())
    }

    pub fn picked_file(&self) -> Option<&RequestedFile> {
        self.changes()?.files.get(self.picked?)
    }
}

fn found_again(git: &GitEngine, root: &Path, head: &str, thread: &Thread) -> Option<TextLine> {
    let read = |commit: &str| match git.file_at(root, commit, &thread.path).ok()? {
        FileVersion::Text(text) => Some(LinePlaces::read(&text, &thread.path)),
        _ => None,
    };
    let (then, now) = (read(thread.commit.as_ref()?)?, read(head)?);
    let line = thread.line?.new? as usize - 1;
    let head_line = now.head(then.same_line_in(&now, line)?)?;
    Some(TextLine {
        old: None,
        new: u32::try_from(head_line + 1).ok(),
    })
}

impl PullRequestView {
    pub(super) fn notice_trust(&mut self, cx: &App) {
        let repo = self.source_control.read(cx).repository(&self.root);
        let is_trusted = repo.is_some_and(|repo| repo.trust == TrustMode::Trusted);
        if is_trusted && matches!(self.files.changes, Changes::Untrusted) {
            self.files.forget();
        }
    }

    pub(super) fn read_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(about) = self.about.clone().filter(|_| self.files.is_unread()) else {
            return;
        };
        self.files.changes = Changes::Reading;
        let request = self.requested_branch(&about);
        let git = self.source_control.read(cx).engine_for(&self.root, cx);
        let (root, asked) = (self.root.clone(), request.clone());
        let known = cx.background_spawn(async move {
            if !git.has_pull_request(&root, &asked)? {
                return Ok::<_, VcsFailure>(None);
            }
            git.requested_changes(&root, &asked).map(Some)
        });
        cx.spawn_in(window, async move |this, cx| {
            let known: Result<_, VcsFailure> = known.await;
            let _ = this.update_in(cx, |this, window, cx| match known {
                Ok(None) => this.fetch_files(request, window, cx),
                Ok(Some(changes)) => this.take_files(&request, Ok(changes), cx),
                Err(failure) => this.take_files(&request, Err(failure), cx),
            });
        })
        .detach();
    }

    fn fetch_files(
        &mut self,
        request: RequestedBranch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.source_control.read(cx).repository(&self.root);
        let Some(repo) = repo.filter(|repo| !repo.is_busy()) else {
            self.files.changes = Changes::Unread;
            return;
        };
        if repo.trust != TrustMode::Trusted {
            self.files.changes = Changes::Untrusted;
            cx.notify();
            return;
        }
        let view = cx.weak_entity();
        let (source_control, root) = (self.source_control.clone(), self.root.clone());
        let within = (&source_control, Where::Root(&root));
        Flow::start(within, FETCH, window, cx, async move |flow, cx| {
            let wanted = request.clone();
            let fetched = flow
                .job(cx, move |git, root| {
                    git.fetch_pull_request(root, &wanted)?;
                    git.requested_changes(root, &wanted)
                })
                .await;
            let read = match fetched {
                Ok(changes) => Ok(changes),
                Err(Stop::Failed(failure)) => Err(failure),
                Err(Stop::ByUser) => {
                    let stopped = "The commits weren't fetched.";
                    Err(VcsFailure::new(VcsProblem::Cancelled, stopped))
                }
            };
            let _ = view.update(cx, |this, cx| this.take_files(&request, read, cx));
            Ok(())
        });
    }

    fn take_files(
        &mut self,
        asked: &RequestedBranch,
        read: Result<RequestedChanges, VcsFailure>,
        cx: &mut Context<Self>,
    ) {
        let wanted = self.about.as_deref().map(|it| self.requested_branch(it));
        let is_wanted = wanted.is_some_and(|wanted| {
            wanted.head_commit == asked.head_commit && wanted.base_commit == asked.base_commit
        });
        if !is_wanted {
            return;
        }
        self.files.changes = match read {
            Ok(changes) => Changes::Read(changes),
            Err(failure) => {
                let reason = failure.message.lines().next().unwrap_or_default();
                Changes::Failed(reason.to_owned().into())
            }
        };
        if let Changes::Read(changes) = &self.files.changes {
            let mut files = changes.files.iter();
            let again = files.position(|file| Some(&file.path) == self.files.picked_path.as_ref());
            let first = (!changes.files.is_empty()).then_some(0);
            if let Some(index) = again.or(first) {
                self.pick_file(index, cx);
            }
        }
        self.find_outdated(cx);
        self.go_to_wanted_thread(cx);
        cx.notify();
    }

    pub(super) fn go_to_wanted_thread(&mut self, cx: &mut Context<Self>) {
        let wanted = self.pull_requests.read(cx);
        let wanted = wanted.wanted_thread(&self.root, self.request.number);
        let (Some(wanted), Some(about)) = (wanted.map(str::to_owned), self.about.clone()) else {
            return;
        };
        self.section = Section::Files;
        let Changes::Read(changes) = &self.files.changes else {
            return;
        };
        let thread = about.threads.iter().find(|thread| thread.id == wanted);
        let index = thread.and_then(|thread| {
            let mut files = changes.files.iter();
            files.position(|file| file.path == thread.path)
        });
        if let Some(index) = index {
            self.unfolded.insert(wanted.clone());
            self.pick_file(index, cx);
            if let Some(view) = &self.files.view {
                view.update(cx, |view, cx| view.show_remark(thread_id(&wanted), cx));
            }
        }
        self.pull_requests
            .update(cx, |it, _| it.forget_wanted_thread());
    }

    fn pick_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Changes::Read(changes) = &self.files.changes else {
            return;
        };
        let Some(file) = changes.files.get(index) else {
            return;
        };
        let shown = ShownFile {
            root: self.root.clone(),
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            compared: Compared::Between {
                base: changes.since.clone(),
                head: self.request.head_commit.clone(),
            },
            is_stashed: false,
        };
        self.files.picked = Some(index);
        self.files.picked_path = Some(file.path.clone());
        self.files.scroll.scroll_to_item(index);
        match &self.files.view {
            Some(view) => view.update(cx, |view, cx| view.show(shown, cx)),
            None => {
                let (source_control, window) = (self.source_control.clone(), self.opened_in);
                let view = cx.new(|cx| ChangesView::new(source_control, shown, window, cx));
                self.files.view = Some(view);
            }
        }
        self.show_remarks(cx);
        cx.notify();
    }

    pub(super) fn find_outdated(&mut self, cx: &mut Context<Self>) {
        let Some(about) = &self.about else {
            return;
        };
        let is_hss = |thread: &&Thread| thread.path.to_lowercase().ends_with(".hss");
        let lost = about.threads.iter().filter(is_hss);
        let lost = lost.filter(|thread| thread.is_outdated && thread.commit.is_some());
        let lost = lost.filter(|thread| !self.files.moved.contains_key(&thread.id));
        let lost: Vec<Thread> = lost.cloned().collect();
        if lost.is_empty() || !matches!(self.files.changes, Changes::Read(_)) {
            return;
        }
        let git = self.source_control.read(cx).engine_for(&self.root, cx);
        let (root, head) = (self.root.clone(), self.request.head_commit.clone());
        let found = cx.background_spawn(async move {
            let found = lost.iter().filter_map(|thread| {
                let line = found_again(&git, &root, &head, thread)?;
                Some((thread.id.clone(), line))
            });
            found.collect::<Vec<_>>()
        });
        self.files.finding = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.files.moved.extend(found);
                this.show_remarks(cx);
            });
        }));
    }

    pub(super) fn show_remarks(&mut self, cx: &mut Context<Self>) {
        let (Some(view), Some(about)) = (self.files.view.clone(), self.about.clone()) else {
            return;
        };
        let Some(path) = self.files.picked_file().map(|file| file.path.clone()) else {
            return;
        };
        let threads = about.threads.iter().filter(|thread| thread.path == path);
        let threads = threads.map(|thread| Remark {
            id: thread_id(&thread.id),
            line: match self.files.moved.get(&thread.id) {
                Some(line) => Some(*line),
                None => thread.line.filter(|_| !thread.is_outdated),
            },
        });
        let drafts = self.drafts.iter().filter(|draft| draft.path == path);
        let drafts = drafts.map(|draft| Remark {
            id: draft_id(draft.id),
            line: Some(draft.line),
        });
        let this = cx.weak_entity();
        let starting = this.clone();
        let remarks = Remarks {
            all: threads.chain(drafts).collect(),
            reach: match self.at.instance.kind {
                HostKind::GitHub => GITHUB_REACH,
                HostKind::GitLab | HostKind::Forgejo => usize::MAX,
            },
            draw: Rc::new(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                let drawn = this.update(cx, |this, cx| this.draw_remark(id, cx));
                drawn.unwrap_or_else(|_| div().into_any_element())
            }),
            start: Rc::new(move |line: TextLine, window: &mut Window, cx: &mut App| {
                let _ = starting.update(cx, |this, cx| this.start_comment(line, window, cx));
            }),
        };
        view.update(cx, |view, cx| view.set_remarks(remarks, cx));
        cx.notify();
    }

    fn open_threads(&self, path: &str) -> usize {
        let threads = self.about.iter().flat_map(|about| &about.threads);
        threads
            .filter(|thread| thread.path == path && !thread.is_resolved)
            .count()
    }

    pub(super) fn files(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let note = |id| filling(EmptyStateView::new(tr(cx, id))).into_any_element();
        let count = match &self.files.changes {
            Changes::Unread | Changes::Reading => return note("source-control-pr-reading-files"),
            Changes::Untrusted => return self.asks_for_trust(cx).into_any_element(),
            Changes::Failed(reason) => {
                let reason = reason.clone();
                return self.not_fetched(reason, cx).into_any_element();
            }
            Changes::Read(changes) if changes.files.is_empty() => {
                return note("source-control-no-differences");
            }
            Changes::Read(changes) => changes.files.len(),
        };
        let rows: Vec<AnyElement> = (0..count)
            .map(|index| self.file_row(index, window, cx))
            .collect();
        let focus = self.files.focus.get_or_insert_with(|| cx.focus_handle());
        let focus = focus.clone().tab_stop(true);
        let is_focused = focus.is_focused(window);
        let rows = column()
            .id("requested-file-rows")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "source-control-pr-files-label"))
            .track_focus(&focus)
            .on_key_down(cx.listener(Self::on_file_key))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.files.scroll)
            .children(rows);
        let is_rtl = direction(cx).is_rtl();
        let files = div()
            .relative()
            .w(px(LIST_WIDTH))
            .flex_shrink_0()
            .when(!is_rtl, |d| d.border_r_1())
            .when(is_rtl, |d| d.border_l_1())
            .border_color(rgba(c.line))
            .child(rows)
            .child(ScrollBar::vertical("requested-file-scroll", &self.files.scroll).at_edge())
            .when(is_focused, |files| {
                files.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(rgba(c.focus)),
                )
            });
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_1()
            .min_h_0()
            .child(files)
            .child(div().flex_1().min_w_0().children(self.files.view.clone()))
            .into_any_element()
    }

    fn on_file_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.files.picked.unwrap_or(0);
        let last = self.files.count().unwrap_or(0).saturating_sub(1);
        let to = match event.keystroke.key.as_str() {
            _ if event.keystroke.modifiers.modified() => return,
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        self.pick_file(to, cx);
        cx.stop_propagation();
    }

    fn file_row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let Changes::Read(changes) = &self.files.changes else {
            return div().into_any_element();
        };
        let file = &changes.files[index];
        let is_picked = self.files.picked == Some(index);
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let kind = tr(cx, kind_name(file.kind));
        let threads = self.open_threads(&file.path);
        let count = [("count", threads.into())];
        let threads = (threads > 0).then(|| tr_args(cx, "source-control-pr-thread-count", count));
        let mut spoken = vec![file.path.clone(), kind.to_string()];
        spoken.extend(threads.iter().map(SharedString::to_string));
        div()
            .id(("requested-file", index))
            .role(accesskit::Role::ListItem)
            .aria_label(spoken.join(", "))
            .flex()
            .flex_row_for(direction(cx))
            .flex_shrink_0()
            .items_center()
            .gap(px(GAP / 2.0))
            .h(px(ROW_HEIGHT))
            .px(px(GAP))
            .when(is_picked, |row| row.bg(rgba(c.select)))
            .when(!is_picked, |row| row.hover(|row| row.bg(rgba(c.hover))))
            .on_click(cx.listener(move |this, _, _, cx| this.pick_file(index, cx)))
            .children(icon_element(
                file_icon(name),
                ICON,
                c.muted,
                false,
                window,
                cx,
            ))
            .child(
                one_line(name.to_owned()).when(file.kind == RequestedFileKind::Deleted, |name| {
                    name.line_through().text_color(rgba(c.muted))
                }),
            )
            .child(
                one_line(folder.to_owned())
                    .flex_1()
                    .text_color(rgba(c.muted)),
            )
            .children(
                threads.map(|text| div().flex_shrink_0().text_color(rgba(c.accent)).child(text)),
            )
            .into_any_element()
    }

    fn asks_for_trust(&self, cx: &mut Context<Self>) -> Div {
        let title = tr(cx, "source-control-pr-trust-to-fetch");
        let trust = Button::new("trust-folder", tr(cx, "project-trust-folder-ask")).on_click(
            cx.listener(|this, _, _, cx| {
                let (source_control, root) = (this.source_control.clone(), this.root.clone());
                source_control.update(cx, |it, cx| it.ask_to_trust(&root, cx));
            }),
        );
        filling(
            EmptyStateView::new(title)
                .with_icon("pull-request")
                .with_button(trust),
        )
    }

    fn not_fetched(&self, reason: SharedString, cx: &mut Context<Self>) -> Div {
        let title = tr(cx, "source-control-pr-not-fetched");
        let again = Button::new("fetch-again", tr(cx, "source-control-pr-try-again")).on_click(
            cx.listener(|this, _, _, cx| {
                this.files.forget();
                cx.notify();
            }),
        );
        filling(
            EmptyStateView::new(title)
                .with_icon("notice-error")
                .with_detail(reason)
                .with_button(again),
        )
    }
}

fn kind_name(kind: RequestedFileKind) -> &'static str {
    match kind {
        RequestedFileKind::Added => "source-control-added",
        RequestedFileKind::Changed => "source-control-modified",
        RequestedFileKind::Renamed => "source-control-renamed",
        RequestedFileKind::Deleted => "source-control-deleted",
    }
}
