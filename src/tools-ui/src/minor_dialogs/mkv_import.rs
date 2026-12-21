use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use hikari_i18n::FluentValue;
use hikari_matroska::{
    EbmlMatroskaPort, MatroskaLoadHooks, MatroskaLoaded, MatroskaSubtitleLoad,
    subtitles_from_mkv_enabled,
};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogContent, MediaSessionHandle, ToastHandle,
    ToastLevel, WorkspaceHandle,
};
use serde_json::Value;

use super::active_session;
use super::kit::{self, DialogBody, Palette, body_column, button, tr, tr_args};

const SAVE_QUESTION_ID: &str = "mkvSaveQuestion";
const CHOOSER_ID: &str = "mkvTrackChooser";

type Load = MatroskaSubtitleLoad<EbmlMatroskaPort>;

#[derive(Default)]
struct Outcome {
    no_tracks: bool,
    choose: Option<Vec<Vec<u8>>>,
    loaded: Option<MatroskaLoaded>,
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

pub(super) fn begin(args: &Value, cx: &mut App) {
    let explicit = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let new_tab = explicit.is_some();
    let Some(path) = explicit.or_else(|| source_available(cx)) else {
        return;
    };
    let modified =
        !new_tab && active_session(cx).is_some_and(|(_, entity)| entity.read(cx).is_dirty());
    if modified {
        let title = active_title(cx);
        let source = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        kit::open_dialog(SAVE_QUESTION_ID, true, cx, move |_, cx| SaveQuestion {
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            title,
            source,
            path,
        });
    } else {
        start(path, new_tab, cx);
    }
}

fn active_title(cx: &App) -> String {
    let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
        return String::new();
    };
    let ws = ws.0.read(cx);
    ws.active_document()
        .and_then(|id| ws.destination(id))
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr(cx, "documents-untitled").to_string())
}

fn start(path: PathBuf, new_tab: bool, cx: &mut App) {
    let outcome = Rc::new(RefCell::new(Outcome::default()));
    let hooks = MatroskaLoadHooks {
        no_tracks: Some(Box::new({
            let outcome = outcome.clone();
            move || outcome.borrow_mut().no_tracks = true
        })),
        choose_track: Some(Box::new({
            let outcome = outcome.clone();
            move |labels: &[Vec<u8>]| outcome.borrow_mut().choose = Some(labels.to_vec())
        })),
        loaded: Some(Box::new({
            let outcome = outcome.clone();
            move |loaded| outcome.borrow_mut().loaded = Some(loaded)
        })),
        ..MatroskaLoadHooks::default()
    };
    let load = Load::new(Rc::new(EbmlMatroskaPort::new()), hooks);
    load.start(path.to_string_lossy().into_owned());
    settle(&load, &outcome, new_tab, cx);
}

fn settle(load: &Load, outcome: &Rc<RefCell<Outcome>>, new_tab: bool, cx: &mut App) {
    let (no_tracks, choose, loaded) = {
        let mut o = outcome.borrow_mut();
        (
            std::mem::take(&mut o.no_tracks),
            o.choose.take(),
            o.loaded.take(),
        )
    };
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
    }
    if let Some(labels) = choose {
        let load = load.clone();
        let outcome = outcome.clone();
        let labels: Vec<SharedString> = labels
            .iter()
            .map(|l| String::from_utf8_lossy(l).into_owned().into())
            .collect();
        kit::open_dialog(CHOOSER_ID, true, cx, move |_, cx| TrackChooser {
            focus: cx.focus_handle(),
            labels,
            current: 0,
            load: Some(load),
            outcome,
            new_tab,
        });
    }
    if let Some(loaded) = loaded {
        apply(loaded, new_tab, cx);
    }
}

fn apply(loaded: MatroskaLoaded, new_tab: bool, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let previous = (!new_tab).then(|| ws.read(cx).active_document()).flatten();
    ws.update(cx, |ws, cx| {
        ws.create_unsaved(loaded.document, cx);
        if let Some(old) = previous {
            ws.close(old, cx);
        }
    });
}

struct SaveQuestion {
    focus: FocusHandle,
    default_button: FocusHandle,
    title: String,
    source: String,
    path: PathBuf,
}

impl SaveQuestion {
    fn answer(&mut self, save: Option<bool>, cx: &mut App) {
        kit::finish(SAVE_QUESTION_ID, save.is_some(), cx);
        let path = self.path.clone();
        match save {
            Some(true) => {
                let saved =
                    CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, None, cx)
                        .is_ok()
                        && !active_session(cx).is_some_and(|(_, e)| e.read(cx).is_dirty());
                if saved {
                    start(path, false, cx);
                }
            }
            Some(false) => start(path, false, cx),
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
            &[("arg1", FluentValue::from(self.source.clone()))],
        );
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(
                body_column().child(
                    div()
                        .flex()
                        .flex_row()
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

struct TrackChooser {
    focus: FocusHandle,
    labels: Vec<SharedString>,
    current: usize,
    load: Option<Load>,
    outcome: Rc<RefCell<Outcome>>,
    new_tab: bool,
}

impl TrackChooser {
    fn choose(&mut self, row: usize, cx: &mut App) {
        let Some(load) = self.load.take() else {
            return;
        };
        load.choose(row as isize);
        kit::finish(CHOOSER_ID, true, cx);
        settle(&load, &self.outcome, self.new_tab, cx);
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let last = self.labels.len().saturating_sub(1);
        match ev.keystroke.key.as_str() {
            "down" => self.current = (self.current + 1).min(last),
            "up" => self.current = self.current.saturating_sub(1),
            "enter" => {
                cx.stop_propagation();
                self.choose(self.current, cx);
                return;
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Focusable for TrackChooser {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for TrackChooser {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "matroska-choose-the-subtitle-track")
    }

    fn natural_width(&self) -> f32 {
        600.0
    }

    fn flush(&self) -> bool {
        true
    }

    fn initial_focus(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.focus.clone())
    }

    fn plain_initial_focus(&self) -> bool {
        true
    }

    fn press_enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.choose(self.current, cx);
    }

    fn closed(&mut self, _: &mut App) {
        if let Some(load) = self.load.take() {
            load.cancel();
        }
    }
}

impl DialogContent for TrackChooser {}

impl Render for TrackChooser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let rows = self.labels.iter().enumerate().map(|(i, label)| {
            div()
                .id(("mkvTrack", i))
                .h(px(28.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .when(i == self.current, |d| d.bg(p.select))
                .when(i != self.current, |d| d.hover(move |s| s.bg(p.hover)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx)))
                .child(label.clone())
        });
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.key(ev, cx)))
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .p(px(6.0))
            .gap(px(2.0))
            .child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .text_color(p.muted)
                    .font_weight(super::kit::DEMI_BOLD)
                    .child(tr(cx, "matroska-choose-the-subtitle-track")),
            )
            .children(rows)
    }
}
