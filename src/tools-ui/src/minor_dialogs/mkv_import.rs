use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Entity, EntityId, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};
use hikari_ass::ass_time_text;
use hikari_document::{DocumentId, LineId, Selection};
use hikari_i18n::FluentValue;
use hikari_matroska::{
    HelperMatroskaPort, MatroskaFailure, MatroskaLoadHooks, MatroskaLoadState, MatroskaLoaded,
    MatroskaSubtitleLoad, subtitles_from_mkv_enabled,
};
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandAvailability, DialogContent, InlineBarAction, InlineBarProgress,
    InlineBarSeverity, InlineBarSpec, LogNoticeRequest, LogSeverity, MediaSessionHandle,
    PickRequest, PushButtonKind, QuickPickItem, ToastHandle, ToastLevel, WorkspaceHandle,
    is_shell_window_open, pick_from, post_notice, save_document_then, shell_window_handle,
};
use serde_json::Value;

use super::kit::{self, DialogBody, Palette, body_column, button, mirrored_row, tr, tr_args};

pub(super) const CANCEL_COMMAND_ID: &str = "matroska.cancel_import";
const SAVE_QUESTION_ID: &str = "mkvSaveQuestion";
const POLL_EVERY: Duration = Duration::from_millis(30);

/// Where the `hikari-media-helper` program is; the app sets it at startup.
pub struct MediaHelperPath(pub PathBuf);

impl Global for MediaHelperPath {}

/// The percentage and the tenths of a second the progress bar shows.
type Progress = (i32, u128);

#[derive(Default)]
struct Outcome {
    no_tracks: bool,
    choose: Option<Vec<Vec<u8>>>,
    loaded: Option<MatroskaLoaded>,
    cannot_open: Option<String>,
    failure: Option<MatroskaFailure>,
    reading_since: Option<Instant>,
    percent: i32,
}

/// The tab an import was started from. If it changed by the time the track is read, the track
/// opens in a new tab, so nothing typed meanwhile is lost.
#[derive(Clone, PartialEq)]
struct Target {
    window: WindowId,
    document: Option<DocumentId>,
    session: Option<EntityId>,
    revision: u64,
    draft: Option<(LineId, Option<Vec<u8>>)>,
    video: Option<PathBuf>,
}

impl Target {
    fn of(window: WindowId, cx: &App) -> Self {
        let ws = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx));
        let document = ws.and_then(|ws| ws.active_in(window));
        let entity = ws.and_then(|ws| ws.active_session_in(window));
        let session = entity.as_ref().map(|entity| entity.read(cx).session());
        Self {
            window,
            document,
            session: entity.as_ref().map(Entity::entity_id),
            revision: session.map_or(0, |s| s.revision()),
            draft: session
                .and_then(|s| Some((s.draft_line()?, s.draft_text().map(<[u8]>::to_vec)))),
            video: video_path(cx),
        }
    }
}

struct Import {
    load: MatroskaSubtitleLoad<HelperMatroskaPort>,
    port: Rc<HelperMatroskaPort>,
    outcome: Rc<RefCell<Outcome>>,
    target: Target,
    new_tab: bool,
    mkv: PathBuf,
    shown: Cell<Option<Progress>>,
}

#[derive(Default)]
struct MkvImport {
    running: Option<Rc<Import>>,
}

impl Global for MkvImport {}

fn running(cx: &App) -> Option<Rc<Import>> {
    cx.try_global::<MkvImport>()?.running.clone()
}

fn video_path(cx: &App) -> Option<PathBuf> {
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    media.timeline().video_path().map(PathBuf::from)
}

fn source_available(cx: &App) -> Option<PathBuf> {
    video_path(cx).filter(|p| {
        p.file_name()
            .is_some_and(|n| subtitles_from_mkv_enabled(&n.to_string_lossy()))
    })
}

pub(super) fn availability(cx: &App) -> CommandAvailability {
    if source_available(cx).is_some() {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(super) fn begin(args: &Value, shell: WindowId, cx: &mut App) {
    let file = args.get("file").and_then(Value::as_str).unwrap_or_default();
    if !file.is_empty() {
        begin_mkv_import(file.into(), shell, cx);
    } else if let Some(path) = source_available(cx) {
        ask(path, shell, false, cx);
    }
}

/// Imports the subtitles of the MKV at `path` into `window`: in its current tab, or in a new one
/// when that tab already belongs to a subtitle file.
pub fn begin_mkv_import(path: PathBuf, window: WindowId, cx: &mut App) {
    let new_tab = cx.try_global::<WorkspaceHandle>().is_some_and(|ws| {
        let ws = ws.0.read(cx);
        ws.active_in(window)
            .is_some_and(|id| ws.destination(id).is_some() || ws.title(id).is_some())
    });
    ask(path, window, new_tab, cx);
}

fn ask(path: PathBuf, window: WindowId, new_tab: bool, cx: &mut App) {
    if running(cx).is_some() {
        return;
    }
    let Some(title) = (!new_tab).then(|| modified_title(window, cx)).flatten() else {
        start(path, window, new_tab, cx);
        return;
    };
    kit::open_dialog(SAVE_QUESTION_ID, true, window, cx, move |_, cx| {
        SaveQuestion {
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            title,
            path,
            window,
        }
    });
}

fn save_and_start(path: PathBuf, window: WindowId, cx: &mut App) {
    let current = move |cx: &App| {
        let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        ws.active_in(window)
    };
    let Some(document) = current(cx) else {
        return;
    };
    save_document_then(
        document,
        move |saved, cx| {
            if saved && current(cx) == Some(document) {
                start(path, window, false, cx);
            }
        },
        cx,
    );
}

fn modified_title(window: WindowId, cx: &App) -> Option<String> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = ws.active_in(window)?;
    ws.session(id, cx)?.is_dirty().then(|| {
        ws.destination(id)
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| ws.title(id).map(str::to_owned))
            .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
    })
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn hooks(outcome: &Rc<RefCell<Outcome>>) -> MatroskaLoadHooks {
    let record = |f: fn(&mut Outcome)| {
        let outcome = outcome.clone();
        Box::new(move || f(&mut outcome.borrow_mut()))
    };
    let [opened, chosen, progress, loaded, ended] = std::array::from_fn(|_| outcome.clone());
    MatroskaLoadHooks {
        cannot_open: Some(Box::new(move |text| {
            opened.borrow_mut().cannot_open = Some(text.to_owned());
        })),
        no_tracks: Some(record(|o| o.no_tracks = true)),
        choose_track: Some(Box::new(move |labels: &[Vec<u8>]| {
            chosen.borrow_mut().choose = Some(labels.to_vec());
        })),
        reading: Some(record(|o| o.reading_since = Some(Instant::now()))),
        progress: Some(Box::new(move |percent| {
            progress.borrow_mut().percent = percent;
        })),
        loaded: Some(Box::new(move |result| {
            loaded.borrow_mut().loaded = Some(result);
        })),
        ended: Some(Box::new(move |failure| {
            ended.borrow_mut().failure = Some(failure);
        })),
    }
}

fn start(path: PathBuf, window: WindowId, new_tab: bool, cx: &mut App) {
    if running(cx).is_some() {
        return;
    }
    let helper = cx
        .try_global::<MediaHelperPath>()
        .map_or_else(PathBuf::new, |helper| helper.0.clone());
    let port = Rc::new(HelperMatroskaPort::new(helper));
    let outcome = Rc::new(RefCell::new(Outcome::default()));
    let load = MatroskaSubtitleLoad::new(port.clone(), hooks(&outcome));
    let import = Rc::new(Import {
        load: load.clone(),
        port,
        outcome,
        target: Target::of(window, cx),
        new_tab,
        mkv: path.clone(),
        shown: Cell::default(),
    });
    cx.set_global(MkvImport {
        running: Some(import.clone()),
    });
    load.start(path.to_string_lossy().into_owned());
    cx.spawn(async move |cx| {
        while cx.update(|cx| advance(&import, cx)) {
            cx.background_executor().timer(POLL_EVERY).await;
        }
    })
    .detach();
}

/// Takes what the helper has sent and shows it; `false` once the import is over.
fn advance(import: &Rc<Import>, cx: &mut App) -> bool {
    if is_shell_window_open(import.target.window, cx) {
        import.port.poll();
    } else {
        import.load.cancel();
    }
    let (no_tracks, choose, loaded, cannot_open, failure, progress) = {
        let mut o = import.outcome.borrow_mut();
        (
            std::mem::take(&mut o.no_tracks),
            o.choose.take(),
            o.loaded.take(),
            o.cannot_open.take(),
            o.failure.take(),
            o.reading_since
                .map(|since| (o.percent, since.elapsed().as_millis() / 100)),
        )
    };
    if let Some(labels) = choose {
        ask_track(import, &labels, cx);
    }
    if no_tracks {
        let message = format!(
            "{}: {}",
            tr(cx, "matroska-load-subtitles-from-an-mkv"),
            tr(cx, "matroska-the-file-does-not-contain")
        );
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            toasts.update(cx, |t, cx| {
                t.push(ToastLevel::Info, message, None, cx);
            });
        }
    } else if let Some(failure) = failure.filter(|f| *f != MatroskaFailure::Cancelled) {
        let reason = cannot_open.unwrap_or_else(|| match failure {
            MatroskaFailure::HelperLost => tr(cx, "matroska-the-media-helper-stopped").to_string(),
            _ => file_name(&import.mkv),
        });
        report(import.target.window, reason, cx);
    }
    let over = import.load.state() == MatroskaLoadState::Idle;
    if over {
        cx.set_global(MkvImport::default());
    }
    if let Some(loaded) = loaded {
        apply(import, loaded, cx);
    }
    if (over || import.shown.replace(progress) != progress)
        && let Some(window) = shell_window_handle(import.target.window, cx)
    {
        let _ = window.update(cx, |_, window, _| window.refresh());
    }
    !over
}

fn report(window: WindowId, reason: String, cx: &mut App) {
    let title = tr(cx, "matroska-load-subtitles-from-an-mkv");
    let text = tr_args(
        cx,
        "matroska-indexing-error-occurred",
        &[("arg1", FluentValue::from(reason))],
    );
    let mut notice = LogNoticeRequest::new(LogSeverity::Error, title, text);
    notice.window = Some(window);
    post_notice(cx, notice);
}

fn ask_track(import: &Rc<Import>, labels: &[Vec<u8>], cx: &mut App) {
    let items = labels.iter().enumerate().map(|(row, label)| {
        QuickPickItem::new(row.to_string(), String::from_utf8_lossy(label).into_owned())
    });
    let request = PickRequest {
        asker: "mkv-import",
        title: tr(cx, "matroska-choose-the-subtitle-track").to_string(),
        items: items.collect(),
        ..PickRequest::default()
    };
    let load = import.load.clone();
    pick_from(
        request,
        move |id, _| match id.and_then(|id| id.parse().ok()) {
            Some(track) => load.choose(track),
            None => load.cancel(),
        },
        cx,
    );
}

pub(super) fn cancel(cx: &mut App) {
    if let Some(import) = running(cx) {
        import.load.cancel();
    }
}

/// qt-final's `mkvProgress` bar, on the tab the import was started from.
pub(super) fn progress_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(import) = running(cx) else {
        return Vec::new();
    };
    let shown = cx.try_global::<WorkspaceHandle>().is_some_and(|ws| {
        window == import.target.window && ws.0.read(cx).active_in(window) == import.target.document
    });
    let outcome = import.outcome.borrow();
    let Some(since) = outcome.reading_since.filter(|_| shown) else {
        return Vec::new();
    };
    let elapsed = ass_time_text(since.elapsed().as_millis() as i64);
    vec![InlineBarSpec {
        key: "mkvProgress".into(),
        severity: InlineBarSeverity::Info,
        icon_role: None,
        text: tr_args(
            cx,
            "matroska-loading-subtitles-from",
            &[("arg1", FluentValue::from(file_name(&import.mkv)))],
        ),
        progress: Some(InlineBarProgress {
            fraction: outcome.percent as f32 / 100.0,
            note: tr_args(
                cx,
                "matroska-time-elapsed",
                &[("arg1", FluentValue::from(elapsed))],
            ),
        }),
        actions: vec![InlineBarAction {
            icon_role: None,
            label: tr(cx, "matroska-cancel").to_string(),
            kind: PushButtonKind::Normal,
            enabled: true,
            command: BarCommand::new(CANCEL_COMMAND_ID),
        }],
        close: None,
    }]
}

fn apply(import: &Import, loaded: MatroskaLoaded, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let window = import.target.window;
    let path = PathBuf::from(loaded.subtitle_path);
    let unchanged = !import.new_tab && Target::of(window, cx) == import.target;
    let replaced = import.target.document.filter(|_| unchanged);
    ws.update(cx, |ws, cx| {
        let row = replaced
            .and_then(|old| {
                let session = ws.session(old, cx)?;
                session.document().row(session.selection().active?)
            })
            .unwrap_or(0);
        let new = match replaced {
            Some(old) => ws.replace_with_unsaved(old, loaded.document, cx),
            None => Some(ws.create_unsaved_in(window, loaded.document, cx)),
        };
        let Some(new) = new else {
            return;
        };
        ws.suggest_path(new, path, cx);
        ws.set_track_of(new, import.mkv.clone(), cx);
        let Some(entity) = ws.session_entity(new) else {
            return;
        };
        entity.update(cx, |entity, cx| {
            let lines = entity.document().lines();
            let line = lines
                .map(|line| line.id)
                .enumerate()
                .take_while(|(at, _)| *at <= row);
            if let Some((_, line)) = line.last() {
                entity.set_selection(Selection::single(line), cx);
            }
        });
    });
}

struct SaveQuestion {
    focus: FocusHandle,
    default_button: FocusHandle,
    title: String,
    path: PathBuf,
    window: WindowId,
}

impl SaveQuestion {
    fn answer(&mut self, save: Option<bool>, cx: &mut App) {
        let (path, window) = (self.path.clone(), self.window);
        kit::finish(SAVE_QUESTION_ID, window, save.is_some(), cx);
        match save {
            Some(true) => save_and_start(path, window, cx),
            Some(false) => start(path, window, false, cx),
            None => {}
        }
    }
}

impl Focusable for SaveQuestion {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for SaveQuestion {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "matroska-load-subtitles-from-mkv")
    }

    fn natural_width(&self) -> f32 {
        480.0
    }

    fn default_button(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.default_button.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.answer(Some(true), cx);
    }
}

impl DialogContent for SaveQuestion {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            button(
                "mkvSaveAndLoad",
                tr(cx, "matroska-save-and-load"),
                true,
                true,
                cx.listener(|this, _, _, cx| this.answer(Some(true), cx)),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
            button(
                "mkvLoadWithoutSaving",
                tr(cx, "matroska-load-without-saving"),
                false,
                true,
                cx.listener(|this, _, _, cx| this.answer(Some(false), cx)),
            )
            .danger()
            .into_any_element(),
            button(
                "mkvCancel",
                tr(cx, "matroska-cancel"),
                false,
                true,
                cx.listener(|this, _, _, cx| this.answer(None, cx)),
            )
            .into_any_element(),
        ]
    }
}

impl Render for SaveQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let text = tr_args(
            cx,
            "matroska-save-the-changes-to-first",
            &[("arg1", FluentValue::from(self.title.clone()))],
        );
        let detail = tr_args(
            cx,
            "matroska-the-subtitles-from-replace-this",
            &[("arg1", FluentValue::from(file_name(&self.path)))],
        );
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(
                body_column(cx).child(
                    mirrored_row(cx)
                        .gap(px(12.0))
                        .child(kit::icon(
                            "notice-warning",
                            24.0,
                            p.roles.warning(),
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(div().font_weight(super::kit::DEMI_BOLD).child(text))
                                .child(div().text_color(p.muted).child(detail)),
                        ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_shell::{
        DialogHost, I18nEntity, I18nHandle, install_shell_globals, register_shell_window,
    };

    use super::*;

    #[gpui::test]
    fn cancel_closes_the_save_question_from_inside_its_own_update(cx: &mut TestAppContext) {
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            i18n
        });
        let main = cx.add_window(|_, _| DialogHost::new(i18n));
        let window = main
            .update(cx, |_, window, cx| register_shell_window(window, cx))
            .expect("main window");
        cx.run_until_parked();

        let built = Rc::new(RefCell::new(None));
        let building = built.clone();
        cx.update(|cx| {
            kit::open_dialog(SAVE_QUESTION_ID, true, window, cx, move |_, cx| {
                *building.borrow_mut() = Some(cx.weak_entity());
                SaveQuestion {
                    focus: cx.focus_handle(),
                    default_button: cx.focus_handle().tab_stop(true),
                    title: "ep.ass".into(),
                    path: "ep.mkv".into(),
                    window,
                }
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|cx| kit::is_open(SAVE_QUESTION_ID, window, cx)));

        let question = built.take().expect("built");
        question
            .update(cx, |question, cx| question.answer(None, cx))
            .expect("still open");
        cx.run_until_parked();
        assert!(!cx.update(|cx| kit::is_open(SAVE_QUESTION_ID, window, cx)));
    }
}
