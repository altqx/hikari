use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, Context, Div, Global, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use hikari_matroska::mux::in_place::{
    InPlaceEdit, TrackChange, VideoChange, changes_in_place, has_other_names, room_for_edit,
};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::{MuxError, MuxPlan, MuxSource, TrackFlags};
use hikari_shell::controls::Button;

use super::fonts::FontPlace;
use super::window::{MuxWindow, Stage};
use super::{CountedMux, on_own_thread, queue, text};
use crate::lifecycle::dialog_window::{palette, row, tr, tr_args};

impl MuxWindow {
    fn plan_in_place(&self, cx: &App) -> MuxPlan {
        let mut plan = self.current_plan(cx);
        let is_clicked = |place: FontPlace| self.clicked_fonts.contains(&place);
        let own = self.plan.source_attachments.iter();
        for (index, (one, own)) in plan.source_attachments.iter_mut().zip(own).enumerate() {
            if !is_clicked(FontPlace::InVideo(index)) {
                one.keep = own.keep;
            }
        }
        plan.attachments
            .retain(|one| !one.is_font || is_clicked(FontPlace::New(one.path.clone())));
        plan
    }

    fn changes_in_place(&self, cx: &App) -> Option<Vec<VideoChange>> {
        let video = self.video.as_ref()?;
        let now = self.plan_in_place(cx);
        changes_in_place(&self.start, &now, &video.file, &video.source)
    }

    pub(super) fn flag_was_clicked(
        &mut self,
        index: usize,
        flag: fn(&mut TrackFlags) -> &mut Option<bool>,
    ) {
        let (Some(track), Some(video)) = (self.plan.tracks.get(index), &self.video) else {
            return;
        };
        let id = track.source_track_id;
        let mut own = video.source.tracks.iter();
        let own = own.find(|own| track.from_source && own.id == id);
        let mut start = self.start.tracks.iter_mut();
        let start = start.find(|start| start.from_source && start.source_track_id == id);
        if let (Some(own), Some(start)) = (own, start) {
            *flag(&mut start.flags) = *flag(&mut own.flags.clone());
        }
    }

    pub(super) fn in_place_row(&self, plan: &MuxPlan, cx: &Context<Self>) -> Div {
        let has_tool = self.tools.as_ref().is_some_and(|t| t.mkvpropedit.is_some());
        let why_not = match self.changes_in_place(cx) {
            _ if !has_tool => Some("matroska-mux-in-place-no-tool"),
            None => Some("matroska-mux-needs-full-mux"),
            Some(changes) if changes.is_empty() => Some("matroska-mux-in-place-no-changes"),
            Some(_) => None,
        };
        let weak = cx.entity().downgrade();
        let edit = Button::new("mux-edit-in-place", tr(cx, "matroska-mux-edit-in-place"))
            .disabled(why_not.is_some() || !self.can_mux(plan, cx))
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.ask_to_edit(cx);
                    cx.notify();
                });
            });
        row(cx).items_center().gap(px(10.0)).child(edit).child(
            div()
                .text_color(palette(cx).muted)
                .children(why_not.map(|why| tr(cx, why))),
        )
    }

    fn ask_to_edit(&mut self, cx: &App) {
        let (Some(video), Some(changes)) = (&self.video, self.changes_in_place(cx)) else {
            return;
        };
        self.problem = None;
        match room_for_edit(&video.file, &changes) {
            Ok(room) => {
                self.stage = Stage::AskingToEditInPlace(Box::new(EditQuestion {
                    video: video.file.clone(),
                    source: video.source.clone(),
                    has_other_names: has_other_names(&video.file),
                    changes,
                    room,
                }));
            }
            Err(problem) => self.problem = Some(problem),
        }
    }

    pub(super) fn edit_in_place(&mut self, cx: &mut Context<Self>) {
        let (Stage::AskingToEditInPlace(question), Some(tools)) = (&self.stage, self.tools.clone())
        else {
            return;
        };
        let EditQuestion {
            video: file,
            source,
            changes,
            ..
        } = (**question).clone();
        if queue::uses(&file, cx) {
            self.problem = Some(MuxError::VideoInQueue { file });
            self.stage = Stage::Editing;
            cx.notify();
            return;
        }
        let script = Arc::clone(&self.script);
        let cancel = Arc::new(AtomicBool::new(false));
        self.stage = Stage::EditingInPlace {
            percent: None,
            cancel: Arc::clone(&cancel),
        };
        let running = Arc::clone(&cancel);
        cx.default_global::<Edits>()
            .running
            .push(Arc::clone(&cancel));
        let (sender, mut copied) = mpsc::unbounded();
        let edited = on_own_thread(move || {
            let _keep_until_done = (script, CountedMux::new());
            let edit = InPlaceEdit {
                tools: &tools,
                video: &file,
                source: &source,
                changes: &changes,
            };
            let on_copied = |percent| {
                let _ = sender.unbounded_send(percent);
            };
            edit.run(on_copied, &cancel)
        });
        cx.spawn(async move |this, cx| {
            while let Some(now) = copied.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Stage::EditingInPlace { percent, .. } = &mut this.stage {
                        *percent = Some(now);
                        cx.notify();
                    }
                });
            }
            let edited = edited.await.unwrap_or(Err(MuxError::Crashed));
            let _ = this.update(cx, |this, cx| {
                this.stage = match edited {
                    Ok(outcome) => Stage::EditedInPlace(Box::new(outcome)),
                    Err(problem) => {
                        this.show_unless_cancelled(problem);
                        Stage::Editing
                    }
                };
                cx.notify();
            });
            cx.update(|cx| edit_ended(&running, cx));
        })
        .detach();
        cx.notify();
    }

    pub(super) fn back_from_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = mem::replace(&mut self.stage, Stage::Editing);
        let is_changed = matches!(
            stage,
            Stage::EditedInPlace(outcome) if outcome.state() != MuxJobState::Failed
        );
        let video = self.video.as_ref().filter(|_| is_changed);
        if let Some(video) = video.map(|video| video.file.clone()) {
            self.read_video(video, window, cx);
        }
        cx.notify();
    }
}

#[derive(Clone)]
pub(super) struct EditQuestion {
    pub video: PathBuf,
    source: MuxSource,
    changes: Vec<VideoChange>,
    room: u64,
    has_other_names: bool,
}

impl EditQuestion {
    pub(super) fn lines(&self, cx: &App) -> Vec<SharedString> {
        let megabytes = [("size", self.room.div_ceil(1_000_000).to_string())];
        let copy = tr_args(cx, "matroska-mux-edit-in-place-copy", &megabytes);
        let others = self
            .has_other_names
            .then(|| tr(cx, "matroska-mux-edit-in-place-other-names"));
        let changes = self.changes.iter().map(|change| change_line(change, cx));
        let mut lines = vec![shown_path(&self.video)];
        lines.extend(changes);
        lines.extend(others);
        lines.push(copy);
        lines
    }
}

type AfterEdits = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
struct Edits {
    running: Vec<Arc<AtomicBool>>,
    waiting: Vec<AfterEdits>,
}

impl Global for Edits {}

fn edit_ended(edit: &Arc<AtomicBool>, cx: &mut App) {
    let edits = cx.default_global::<Edits>();
    edits.running.retain(|running| !Arc::ptr_eq(running, edit));
    if edits.running.is_empty() {
        for then in mem::take(&mut edits.waiting) {
            then(cx);
        }
    }
}

pub(crate) fn after_edits(then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let edits = cx.default_global::<Edits>();
    if edits.running.is_empty() {
        return then(cx);
    }
    for edit in &edits.running {
        edit.store(true, Ordering::SeqCst);
    }
    edits.waiting.push(Box::new(then));
}

fn shown_path(video: &Path) -> SharedString {
    let real = video.canonicalize().unwrap_or_else(|_| video.to_path_buf());
    let shown = real.display().to_string();
    if let Some(share) = shown.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}").into();
    }
    let plain = shown.strip_prefix(r"\\?\").map(str::to_owned);
    plain.unwrap_or(shown).into()
}

fn change_line(change: &VideoChange, cx: &App) -> SharedString {
    let with = |id: &str, args: &[(&str, &str)]| {
        let args: Vec<_> = args.iter().map(|(k, v)| (*k, (*v).to_owned())).collect();
        tr_args(cx, id, &args)
    };
    match change {
        VideoChange::Title(title) if title.is_empty() => tr(cx, "matroska-mux-change-no-title"),
        VideoChange::Title(title) => with("matroska-mux-change-title", &[("title", title)]),
        VideoChange::Track { number, what, .. } => {
            let number = number.to_string();
            let number = ("number", number.as_str());
            match what {
                TrackChange::Name(name) if name.is_empty() => {
                    with("matroska-mux-change-no-track-name", &[number])
                }
                TrackChange::Name(name) => {
                    with("matroska-mux-change-track-name", &[number, ("name", name)])
                }
                TrackChange::Language(tag) => with(
                    "matroska-mux-change-track-language",
                    &[number, ("language", tag)],
                ),
                TrackChange::Flag(flag, on) => {
                    let flag = tr(cx, text::flag_name(*flag));
                    let on = tr(cx, text::on_or_off(*on));
                    with(
                        "matroska-mux-change-track-flag",
                        &[number, ("flag", &flag), ("value", &on)],
                    )
                }
            }
        }
        VideoChange::RemoveChapters => tr(cx, "matroska-mux-change-no-chapters"),
        VideoChange::ReplaceChapters(_) => tr(cx, "matroska-mux-change-chapters"),
        VideoChange::RemoveAttachment { name, .. } => {
            with("matroska-mux-change-attachment-removed", &[("name", name)])
        }
        VideoChange::AddAttachment(added) => with(
            "matroska-mux-change-attachment-added",
            &[("name", &added.name), ("file", &shown_path(&added.path))],
        ),
    }
}
