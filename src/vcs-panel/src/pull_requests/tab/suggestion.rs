use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use gpui::{AppContext as _, Context, ElementId, Entity, Window};
use hikari_document::{BackgroundLoadOptions, Command, SubtitleDocument, parse_subtitle_file};
use hikari_shell::controls::Button;
use hikari_shell::{
    DocumentSessionEntity, LogNoticeRequest, LogSeverity, WorkspaceHandle, post_notice,
};
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_vcs::hosts::discussion::Thread;
use hikari_vcs::hosts::words::Suggestion;
use hikari_vcs::{FileVersion, GitEngine, suggested_lines, with_lines};

use super::view::PullRequestView;
use crate::source_control::{tr, tr_name};

const SUBTITLES: [&str; 3] = [".ass", ".ssa", ".hss"];

/// A suggestion, and what it was made for.
#[derive(Clone)]
struct Suggested {
    path: String,
    commit: String,
    replaced: Range<usize>,
    lines: Vec<String>,
}

impl Suggested {
    fn new(thread: &Thread, suggestion: &Suggestion, commit: &str) -> Option<Self> {
        let last = thread.line?.new? as usize - 1;
        let above = suggestion.above.unwrap_or(thread.length - 1);
        Some(Self {
            path: thread.path.clone(),
            commit: commit.to_owned(),
            replaced: last.checked_sub(above)?..last + suggestion.below + 1,
            lines: suggestion.lines.clone(),
        })
    }

    /// The Lines of the open document `now` as the suggestion wants them.
    fn lines(
        &self,
        git: &GitEngine,
        root: &Path,
        now: &SubtitleDocument,
        options: &BackgroundLoadOptions,
    ) -> Option<Vec<(LineId, Line)>> {
        let FileVersion::Text(before) = git.file_at(root, &self.commit, &self.path).ok()? else {
            return None;
        };
        let after = with_lines(&before, self.replaced.clone(), &self.lines)?;
        let read = |file: &[u8]| {
            let loaded = parse_subtitle_file(file, self.path.as_ref(), options).ok()?;
            Some(SubtitleDocument::new(loaded.document))
        };
        let in_hundredths = !self.path.to_lowercase().ends_with(".hss");
        suggested_lines(&read(&before)?, &read(&after)?, now, in_hundredths)
    }
}

impl PullRequestView {
    /// Applies a suggestion, or opens its file first. `None` where that isn't possible: the
    /// branch isn't checked out, or the text lines are others now.
    pub(super) fn suggestion_button(
        &self,
        prefix: &str,
        index: usize,
        thread: &Thread,
        suggestion: &Suggestion,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let path = thread.path.to_lowercase();
        let is_subtitles = SUBTITLES.iter().any(|end| path.ends_with(end));
        if thread.is_outdated || !is_subtitles || !self.is_checked_out(cx) {
            return None;
        }
        let suggested = Suggested::new(thread, suggestion, &self.request.head_commit)?;
        let id = ElementId::Name(format!("{prefix}-{index}-apply").into());
        Some(match self.open_session(&thread.path, cx) {
            Some(session) => Button::new(id, tr(cx, "source-control-pr-apply-suggestion"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply(suggested.clone(), session.clone(), cx);
                })),
            None => Button::new(id, tr(cx, "source-control-pr-open-to-apply")).on_click(
                cx.listener(move |this, _, window: &mut Window, cx| {
                    let app = this.source_control.read(cx).app();
                    let file = this.root.join(&suggested.path);
                    window.defer(cx, move |window, cx| app.open_file(&file, window, cx));
                }),
            ),
        })
    }

    fn open_session(
        &self,
        path: &str,
        cx: &Context<Self>,
    ) -> Option<Entity<DocumentSessionEntity>> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let source_control = self.source_control.read(cx);
        let mut open = workspace.open_documents().iter();
        let document = open.find(|document| {
            let file = source_control.file_of(**document);
            file.is_some_and(|(repo, file)| repo.root == self.root && file == path)
        })?;
        workspace.session_entity(*document)
    }

    /// Changes the open document in one undo step.
    fn apply(
        &mut self,
        suggested: Suggested,
        session: Entity<DocumentSessionEntity>,
        cx: &mut Context<Self>,
    ) {
        let source_control = self.source_control.read(cx);
        let git = source_control.engine_for(&self.root, cx);
        let options = source_control.app().load_options();
        let (now, revision) = {
            let session = session.read(cx);
            (session.document().clone(), session.session().revision())
        };
        let root = self.root.clone();
        let path = suggested.path.clone();
        let lines =
            cx.background_spawn(async move { suggested.lines(&git, &root, &now, &options) });
        cx.spawn(async move |_, cx| {
            let lines = lines.await;
            cx.update(|cx| {
                let name = tr(cx, "source-control-pr-apply-suggestion").to_string();
                let is_applied = lines.is_some_and(|lines| {
                    session.update(cx, |session, cx| {
                        let command = replace_lines(name, revision, lines);
                        session.run(command, cx).is_ok()
                    })
                });
                let (severity, text) = if is_applied {
                    let text = tr_name(cx, "source-control-pr-suggestion-applied", &path);
                    (LogSeverity::Info, text)
                } else {
                    let text = tr(cx, "source-control-pr-suggestion-does-not-fit");
                    (LogSeverity::Warning, text)
                };
                let title = tr(cx, "source-control-pull-requests-title");
                post_notice(cx, LogNoticeRequest::new(severity, title, text));
            });
        })
        .detach();
    }
}

fn replace_lines(
    name: String,
    revision: u64,
    mut lines: Vec<(LineId, Line)>,
) -> Command<impl FnOnce(&mut SubtitleDocument) -> bool> {
    let touches: BTreeSet<LineId> = lines.iter().map(|(id, _)| *id).collect();
    Command::new(
        name,
        revision,
        touches,
        true,
        move |document: &mut SubtitleDocument| {
            let changed = document.update_lines(|line| {
                let at = lines.iter().position(|(id, _)| *id == line.id)?;
                Some(SharedLine::new(lines.swap_remove(at).1))
            });
            changed > 0
        },
    )
}
