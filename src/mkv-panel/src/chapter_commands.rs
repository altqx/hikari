use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Entity, Global, WeakEntity};
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{ChapterEdition, ChapterSet};
use hikari_seams::MediaTimeline;
use hikari_settings::WindowId;
use hikari_shell::{
    DocumentSessionEntity, I18nHandle, InputRequest, PanelAction, WorkspaceHandle, ask_for,
    media_session_in, request_panel_in, shell_window_handle,
};

use crate::chapter_tree::{
    Place, can_add_edition, can_shift, default_place, edition_of, parse_signed_time, renumber,
    shift,
};
use crate::chapters::{change_chapters, chapters_in, names_language, snap_times};
use crate::chapters_view::{ChaptersPanelView, PANEL_CHAPTERS, chapters_not_changed};
use crate::frames::{nearest_end, nearest_start};

const ASKER: &str = "chapters";

#[derive(Default)]
pub(crate) struct OpenPanels(pub HashMap<WindowId, WeakEntity<ChaptersPanelView>>);

impl Global for OpenPanels {}

fn panel_in(window: WindowId, cx: &App) -> Option<Entity<ChaptersPanelView>> {
    let panels = cx.try_global::<OpenPanels>()?;
    panels.0.get(&window)?.upgrade()
}

fn text(id: &str, cx: &App) -> String {
    let i18n = cx.try_global::<I18nHandle>();
    i18n.map(|i18n| i18n.0.read(cx).get(id).into_owned())
        .unwrap_or_default()
}

fn chapters_now(session: &Entity<DocumentSessionEntity>, cx: &App) -> ChapterSet {
    chapters_in(session.read(cx)).unwrap_or_default()
}

fn selected_edition(window: WindowId, set: &ChapterSet, cx: &App) -> usize {
    let selected = panel_in(window, cx).and_then(|panel| panel.read(cx).selected);
    shown_edition(set, selected).unwrap_or(0)
}

/// The edition of `selected`, or the default one.
pub(crate) fn shown_edition(set: &ChapterSet, selected: Option<Place>) -> Option<usize> {
    let selected = selected.and_then(|place| edition_of(set, place));
    selected.or_else(|| edition_of(set, default_place(set)))
}

fn change(
    session: &Entity<DocumentSessionEntity>,
    name: &str,
    change: impl FnOnce(&mut ChapterSet),
    cx: &mut App,
) {
    session.update(cx, |session, cx| session.commit_pending_edits(cx));
    if let Err(why) = change_chapters(session, &text(name, cx), change, cx) {
        chapters_not_changed(&why, cx);
    }
}

/// Shows the Chapters panel of `window` with a chapter selected: the one selected before, the one
/// the video is in, or the first.
pub fn edit_chapters(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) {
        workspace.update(cx, |workspace, cx| {
            if let Some(document) = workspace.document_of(&session) {
                workspace.set_active(document, cx);
            }
        });
    }
    if let Some(shell) = shell_window_handle(window, cx) {
        let _ = shell.update(cx, |_, window, _| window.activate_window());
    }
    request_panel_in(window, PANEL_CHAPTERS, PanelAction::Show, cx);
    cx.defer(move |cx| {
        if let Some(panel) = panel_in(window, cx) {
            panel.update(cx, ChaptersPanelView::select_one);
        }
    });
}

pub fn add_edition(_: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let add = |set: &mut ChapterSet| set.editions.push(ChapterEdition::default());
    change(&session, "matroska-add-edition", add, cx);
}

pub fn renumber_names(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let mut args = FluentArgs::new();
    args.set("arg1", "{n}");
    let i18n = cx.try_global::<I18nHandle>();
    let pattern = i18n.map(|i18n| {
        let i18n = i18n.0.read(cx).runtime();
        i18n.format("matroska-mux-chapter-number", &args)
    });
    let edition = selected_edition(window, &chapters_now(&session, cx), cx);
    let request = InputRequest {
        asker: ASKER,
        title: text("matroska-renumber-chapters", cx),
        prompt: text("matroska-chapters-renumber-help", cx),
        value: pattern.unwrap_or_default(),
        check: None,
        window: Some(window),
    };
    let session = session.downgrade();
    let done = move |pattern: Option<String>, cx: &mut App| {
        let Some((pattern, session)) = pattern.zip(session.upgrade()) else {
            return;
        };
        let language = names_language(session.read(cx));
        let renumber = |set: &mut ChapterSet| renumber(set, edition, &pattern, &language);
        change(&session, "matroska-renumber-chapters", renumber, cx);
    };
    ask_for(request, done, cx);
}

pub fn shift_times(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let session = session.downgrade();
    let checked = session.clone();
    let check = move |typed: &str, cx: &App| {
        let why = match parse_signed_time(typed) {
            None => "matroska-chapter-time-not-read",
            Some(by) if !can_shift(&chapters_now(&checked.upgrade()?, cx), by) => {
                "matroska-chapters-shift-too-far"
            }
            Some(_) => return None,
        };
        Some(text(why, cx))
    };
    let request = InputRequest {
        asker: ASKER,
        title: text("matroska-shift-chapters", cx),
        prompt: text("matroska-chapters-shift-help", cx),
        value: "0:00:00.000".to_owned(),
        check: Some(Rc::new(check)),
        window: Some(window),
    };
    let done = move |by: Option<String>, cx: &mut App| {
        let by = by.and_then(|by| parse_signed_time(&by));
        if let Some((by, session)) = by.zip(session.upgrade()) {
            change(
                &session,
                "matroska-shift-chapters",
                |set| shift(set, by),
                cx,
            );
        }
    };
    ask_for(request, done, cx);
}

pub(crate) fn video_timeline_in(window: WindowId, cx: &App) -> Option<&MediaTimeline> {
    let timeline = media_session_in(window, cx)?.read(cx).timeline();
    timeline.video().is_some().then_some(timeline)
}

pub fn snap_to_frames(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let Some(timeline) = video_timeline_in(window, cx).cloned() else {
        return;
    };
    let snap = |set: &mut ChapterSet| {
        let start_of = |ms| nearest_start(&timeline, ms);
        snap_times(set, start_of, |ms| nearest_end(&timeline, ms));
    };
    change(&session, "matroska-chapters-snap", snap, cx);
}

/// Whether [`add_edition`] would change the file.
pub fn takes_an_edition(session: &DocumentSessionEntity) -> bool {
    chapters_in(session).is_some_and(|set| can_add_edition(&set))
}
