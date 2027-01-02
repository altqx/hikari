use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BorderStyle, Bounds, ContentMask, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels,
    Render, ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, UniformListScrollHandle, Window, accesskit::Role,
    canvas, div, point, px, size, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_audio_core::{
    DictionaryFactory, KanjiGroupKind, KanjiPairRow, KanjiPairWindow, KanjiSelectionDetail,
    KanjiTimer, KanjiTimerController, KanjiTimerOptions, KanjiTimerProblem, KanjiTimerStatus,
    KanjiWindowGroup, KanjiWindowSyllable, OwnedReadingAnalyzer, ReadingWord,
    SETTING_KANJI_TIMER_FURIGANA, SETTING_KANJI_TIMER_MULTI, SETTING_KANJI_TIMER_SUGGEST,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_document::{DocumentId, LineId};
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ComboBox, ScrollBar, TextField, ToolButton};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, PanelAction, PanelDescriptor, PanelRegistration,
    ServiceRegistryGlobal, SettingsHandle, ToastHandle, ToastLevel, WindowDocumentChanged,
    WorkspaceChanged, WorkspaceHandle, colour_to_rgba, panel_padding_px, program_direction,
    request_panel_in, set_setting, undo_button,
};
use hikari_theme::{Colour, TypeRole, UiFont, UiFontStyled as _};
use serde_json::Value;

use super::active_session;
use super::kit::{self, Palette, button, label, list_frame, mirrored_row, tr, tr_args};
use crate::shift_parts::{measure_width, rule_line};
use crate::shift_times_panel::focus_grid;
use crate::timing_postprocessor_panel::settings_window;

pub const KANJI_TIMER_PANEL_NAME: &str = "KanjiTimer";
const TITLE: &str = "karaoke-kanji-timer";
const WIDE: f32 = 720.0;
const LIST_WIDTH: f32 = 260.0;
const LEAST_LIST_HEIGHT: f32 = 180.0;
const GAP: f32 = 8.0;
const STRIP_MARGIN: f32 = 8.0;
const SYLLABLE_HEIGHT: f32 = 40.0;
const KANJI_HEIGHT: f32 = 44.0;
const KANJI_HEIGHT_WITH_READING: f32 = 58.0;
const GROUP_GAP: f32 = 4.0;
const HATCH_STEP: f32 = 6.0;
const KANJI_TEXT: TypeRole = TypeRole::new(22.0, FontWeight::NORMAL);
const PAIR_KANJI_TEXT: TypeRole = TypeRole::new(14.0, FontWeight::NORMAL);
const TYPED_READING: TypeRole = TypeRole::new(11.0, FontWeight::BOLD);
const KEYCAP: TypeRole = TypeRole::pixel_factor(0.8, FontWeight::BOLD);

fn dictionary(cx: &App) -> Option<DictionaryFactory> {
    let analyzer = Arc::clone(cx.try_global::<ServiceRegistryGlobal>()?.morph_analyzer());
    Some(Arc::new(move || {
        if !analyzer.is_available() {
            return None;
        }
        let analyzer = Arc::clone(&analyzer);
        let read: OwnedReadingAnalyzer = Arc::new(move |text: &[u16]| {
            let mut tokens = Vec::new();
            analyzer.tokenize(&String::from_utf16_lossy(text), &mut tokens);
            tokens
                .into_iter()
                .map(|token| ReadingWord {
                    surface: token.surface.encode_utf16().collect(),
                    reading: token.reading.encode_utf16().collect(),
                })
                .collect()
        });
        Some(read)
    }))
}

fn saved_options(shell: WindowId, cx: &App) -> KanjiTimerOptions {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return KanjiTimerOptions::default();
    };
    let settings = settings.0.read(cx);
    let on = |id| settings.boolean(id, shell);
    KanjiTimerOptions {
        suggest: on(SETTING_KANJI_TIMER_SUGGEST),
        multi: on(SETTING_KANJI_TIMER_MULTI),
        furigana: on(SETTING_KANJI_TIMER_FURIGANA),
    }
}

pub(super) fn show(shell: WindowId, cx: &mut App) {
    request_panel_in(shell, KANJI_TIMER_PANEL_NAME, PanelAction::Show, cx);
}

struct KanjiTimerPanel {
    shell: WindowId,
    focus: FocusHandle,
    strip: FocusHandle,
    controller: KanjiTimerController,
    reading: Entity<InputState>,
    shown_reading: String,
    over_rest: bool,
    width: Rc<Cell<f32>>,
    scroll: ScrollHandle,
    pair_scroll: UniformListScrollHandle,
    group_scroll: ScrollHandle,
    lines_changed: bool,
    followed_line: Option<LineId>,
    notice: Option<u64>,
    session: Option<(DocumentId, Subscription)>,
    _subs: Vec<Subscription>,
}

impl KanjiTimerPanel {
    fn new(shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reading = kit::new_input("", Some(tr(cx, "karaoke-no-furigana")), window, cx);
        let mut subs = vec![cx.subscribe_in(
            &reading,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.act(window, cx, |_| false),
                InputEvent::Blur => this.commit_reading(window, cx),
                _ => {}
            },
        )];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&workspace, |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == this.shell {
                        this.watch_session(cx);
                    }
                }),
            );
            subs.push(
                cx.subscribe(&workspace, |this, _, event: &WorkspaceChanged, cx| {
                    if let WorkspaceChanged::Closed(id) = event {
                        this.controller.forget(id.0);
                        cx.notify();
                    }
                }),
            );
        }
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            strip: cx.focus_handle().tab_stop(true),
            controller: KanjiTimerController::new(dictionary(cx)),
            reading,
            shown_reading: String::new(),
            over_rest: false,
            width: Rc::default(),
            scroll: ScrollHandle::new(),
            pair_scroll: UniformListScrollHandle::new(),
            group_scroll: ScrollHandle::new(),
            lines_changed: true,
            followed_line: None,
            notice: None,
            session: None,
            _subs: subs,
        };
        this.watch_session(cx);
        this
    }

    fn watch_session(&mut self, cx: &mut Context<Self>) {
        let open = active_session(self.shell, cx);
        if open.as_ref().map(|(id, _)| *id) != self.session.as_ref().map(|(id, _)| *id) {
            self.followed_line = None;
        }
        self.session = open.map(|(id, session)| {
            let changes = cx.subscribe(&session, |this, _, event: &DocumentSessionChanged, cx| {
                this.lines_changed |= event.diff.document;
                if event.diff.document || event.diff.selection {
                    cx.notify();
                }
            });
            (id, changes)
        });
        self.lines_changed = true;
        cx.notify();
    }

    /// Takes in what changed in the document and the line the user went to.
    fn catch_up(&mut self, cx: &App) {
        let Some((id, session)) = active_session(self.shell, cx) else {
            return;
        };
        let session = session.read(cx).session();
        let active = session.selection().active;
        if !self.lines_changed && active == self.followed_line {
            return;
        }
        self.take_typed_reading(cx);
        if std::mem::take(&mut self.lines_changed) {
            self.controller.set_options(saved_options(self.shell, cx));
            self.controller.follow(id.0, session);
        }
        if active != self.followed_line {
            self.followed_line = active;
            if let Some(line) = active {
                self.controller.choose_line(line);
            }
        }
        self.reveal();
    }

    fn reading_in_field(&self) -> Option<String> {
        if !self.controller.options().furigana {
            return None;
        }
        let pair = self.controller.pair_window()?;
        if !pair.no_kanji_left.is_empty() {
            return None;
        }
        Some(pair.detail?.furigana?.reading)
    }

    fn take_typed_reading(&mut self, cx: &App) {
        let typed = kit::input_text(&self.reading, cx);
        if typed != self.shown_reading && self.reading_in_field().is_some() {
            self.controller.set_reading(&typed);
            self.shown_reading = typed;
        }
    }

    fn commit_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_typed_reading(cx);
        self.show_reading(window, cx);
    }

    fn show_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = self.reading_in_field().unwrap_or_default();
        self.shown_reading.clone_from(&reading);
        if kit::input_text(&self.reading, cx) != reading {
            self.reading
                .update(cx, |state, cx| state.set_value(reading, window, cx));
        }
        cx.notify();
    }

    fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut KanjiTimerController) -> bool,
    ) {
        self.catch_up(cx);
        self.take_typed_reading(cx);
        command(&mut self.controller);
        self.back_to_strip(window, cx);
    }

    fn back_to_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.strip.focus(window, cx);
        self.show_reading(window, cx);
        self.reveal();
    }

    /// Runs `step` of the matching, and puts the lines it finished into the document.
    fn write(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        step: impl FnOnce(&mut KanjiTimer) -> bool,
    ) {
        let Some((id, session)) = active_session(self.shell, cx) else {
            return;
        };
        session.update(cx, |session, cx| {
            session.commit_pending_edits(cx);
            session.commit_draft(cx);
        });
        self.lines_changed = true;
        self.catch_up(cx);
        self.take_typed_reading(cx);
        let written = session.update(cx, |session, cx| {
            session.update_session(cx, |session| self.controller.write(id.0, session, step))
        });
        match written {
            Ok(0) => {}
            Ok(lines) => self.tell_timed(lines, &session, cx),
            Err(refusal) => {
                kit::accepted(Err(refusal), TITLE, &session, cx);
            }
        }
        self.followed_line = session.read(cx).session().selection().active;
        self.back_to_strip(window, cx);
    }

    /// Shows one notice at a time, because only the newest step's Undo works.
    fn tell_timed(
        &mut self,
        lines: usize,
        session: &Entity<DocumentSessionEntity>,
        cx: &mut Context<Self>,
    ) {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let undo = undo_button(session, cx);
        let text = tr_args(
            cx,
            "karaoke-lines-timed",
            &[("count", FluentValue::from(lines))],
        );
        let title = tr(cx, TITLE);
        let earlier = self.notice.take();
        self.notice = Some(toasts.update(cx, |host, cx| {
            if let Some(earlier) = earlier {
                host.dismiss(earlier, cx);
            }
            host.push_notice_with_actions(ToastLevel::Success, title, text, vec![undo], cx)
        }));
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |_| false);
        if !self.controller.undo()
            && let Some((_, session)) = active_session(self.shell, cx)
        {
            session.update(cx, |session, cx| session.undo(cx));
        }
        self.back_to_strip(window, cx);
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |_| false);
        if !self.controller.redo()
            && !self.controller.can_undo()
            && let Some((_, session)) = active_session(self.shell, cx)
        {
            session.update(cx, |session, cx| session.redo(cx));
        }
        self.back_to_strip(window, cx);
    }

    fn reveal(&self) {
        if let Ok(current) = usize::try_from(self.controller.current()) {
            self.pair_scroll
                .scroll_to_item(current, ScrollStrategy::Nearest);
        }
        let Some(pair) = self.controller.pair_window() else {
            return;
        };
        let current = pair
            .groups
            .iter()
            .position(|group| group.kind == KanjiGroupKind::Current);
        if let Some(at) = current.or_else(|| shows_rest(&pair).then_some(pair.groups.len())) {
            self.group_scroll.scroll_to_item(at);
        }
    }

    fn set_option(&mut self, id: &'static str, on: bool, cx: &mut Context<Self>) {
        set_setting(id, on, cx);
        self.take_typed_reading(cx);
        self.controller.set_options(saved_options(self.shell, cx));
        cx.notify();
    }

    fn set_styles(&mut self, romaji: &str, kanji: &str, cx: &mut Context<Self>) {
        let Some((id, session)) = active_session(self.shell, cx) else {
            return;
        };
        self.take_typed_reading(cx);
        let session = session.read(cx).session();
        self.controller.set_styles(romaji, kanji, id.0, session);
        if let Some(line) = self.followed_line {
            self.controller.choose_line(line);
        }
        cx.notify();
    }

    fn strip_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let command = held.secondary(cx) && !held.alt;
        if command {
            match key {
                "enter" => self.write(window, cx, KanjiTimer::accept_line),
                "z" if held.shift => self.redo(window, cx),
                "z" => self.undo(window, cx),
                "y" => self.redo(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if held.modified() {
            return;
        }
        let run: fn(&mut KanjiTimerController) -> bool = match key {
            "up" => KanjiTimerController::grow_syllables,
            "down" => KanjiTimerController::shrink_syllables,
            "right" => KanjiTimerController::grow_characters,
            "left" => KanjiTimerController::shrink_characters,
            "backspace" => KanjiTimerController::unlink,
            "pageup" => KanjiTimerController::previous_pair,
            "pagedown" => KanjiTimerController::next_pair,
            "enter" => {
                self.write(window, cx, KanjiTimer::enter);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.act(window, cx, run);
    }

    fn panel_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) && self.controller.pair_window().is_some() {
            self.strip_key(event, window, cx);
        }
        if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            focus_grid(window, cx);
            cx.stop_propagation();
        }
    }

    fn status_text(row: &KanjiPairRow, working: bool, cx: &App) -> SharedString {
        if let (true, Some(groups)) = (working, row.groups) {
            let at = (row.linked.unwrap_or(0) + 1).min(groups);
            return tr_args(
                cx,
                "karaoke-of-groups",
                &[
                    ("arg1", FluentValue::from(at)),
                    ("arg2", FluentValue::from(groups)),
                ],
            )
            .into();
        }
        tr(
            cx,
            match row.status {
                KanjiTimerStatus::Suggested => "karaoke-suggested",
                KanjiTimerStatus::Check => "karaoke-check",
                KanjiTimerStatus::Done | KanjiTimerStatus::Applied => "karaoke-applied",
                KanjiTimerStatus::Changed => "karaoke-changed",
                KanjiTimerStatus::NoKanji => "karaoke-no-kanji-line-5df2a0cb",
                KanjiTimerStatus::NoRomaji => "karaoke-no-romaji-line-9d27fa00",
                KanjiTimerStatus::ToDo => "karaoke-to-do",
            },
        )
    }

    fn pair_name(row: &KanjiPairRow, working: bool, cx: &App) -> String {
        let text_or = |text: &str, missing: &str| {
            if text.is_empty() {
                tr(cx, missing)
            } else {
                SharedString::from(text.to_owned())
            }
        };
        let kanji = text_or(&row.kanji, "karaoke-no-kanji-line-31fea5a6");
        let romaji = text_or(&row.romaji, "karaoke-no-romaji-line-000a377e");
        let status = Self::status_text(row, working, cx);
        tr_args(
            cx,
            "karaoke-line-pair",
            &[
                ("arg1", FluentValue::from(row.number.to_string())),
                ("arg2", FluentValue::from(kanji.as_ref())),
                ("arg3", FluentValue::from(romaji.as_ref())),
                ("arg4", FluentValue::from(status.as_ref())),
            ],
        )
    }

    fn pair_row(
        &self,
        index: usize,
        row: &KanjiPairRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let current = usize::try_from(self.controller.current()) == Ok(index);
        let working = current
            && row.groups.is_some()
            && !matches!(
                row.status,
                KanjiTimerStatus::Done | KanjiTimerStatus::Applied
            );
        let (icon, tint) = match row.status {
            _ if working => (None, p.roles.text()),
            KanjiTimerStatus::Done | KanjiTimerStatus::Applied => (Some("commit"), p.roles.muted()),
            KanjiTimerStatus::Check => (Some("notice-warning"), p.roles.warning()),
            KanjiTimerStatus::Changed => (Some("refresh"), p.roles.warning()),
            _ => (None, p.roles.muted()),
        };
        let icon_tint = if row.status == KanjiTimerStatus::Applied {
            p.roles.text()
        } else {
            tint
        };
        let one_line = |text: &str| {
            div()
                .w_full()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .text_align_by(text)
                .child(SharedString::from(if text.is_empty() {
                    "\u{2014}".to_owned()
                } else {
                    text.to_owned()
                }))
        };
        let dir = program_direction(cx);
        div()
            .id(("kanjiPair", index))
            .role(Role::ListItem)
            .aria_label(Self::pair_name(row, working, cx))
            .aria_selected(current)
            .relative()
            .w_full()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(10.0))
            .ps_for(dir, px(10.0))
            .pe_for(dir, px(12.0))
            .py(px(5.0))
            .when(current, |d| d.bg(p.select))
            .when(!current, |d| d.hover(|s| s.bg(p.raised)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.act(window, cx, |timer| timer.choose(index as isize));
            }))
            .when(index > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(1.0))
                        .bg(p.line.opacity(0.5)),
                )
            })
            .when(current, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .end_for(dir.flipped(), px(0.0))
                        .h_full()
                        .w(px(3.0))
                        .bg(ink(p.roles.accent())),
                )
            })
            .child(
                div()
                    .w(px(22.0))
                    .flex_none()
                    .text_align_for(program_direction(cx).flipped())
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(p.muted)
                    .child(row.number.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        one_line(&row.kanji)
                            .type_role(PAIR_KANJI_TEXT, cx)
                            .text_color(if row.kanji.is_empty() {
                                p.muted
                            } else {
                                p.text
                            }),
                    )
                    .child(
                        one_line(&row.romaji)
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(p.muted),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(4.0))
                    .children(icon.map(|role| kit::icon(role, 14.0, icon_tint, window, cx)))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(ink(tint))
                            .child(Self::status_text(row, working, cx)),
                    ),
            )
            .when(row.skipped, |d| {
                d.child(
                    div()
                        .flex_none()
                        .type_role(TypeRole::SMALL, cx)
                        .child(kit::flat_button(
                            ("kanjiPairAgain", index),
                            tr(cx, "karaoke-pair-again"),
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.write(window, cx, |timer| timer.pair_again(index as isize));
                            }),
                        )),
                )
            })
            .into_any_element()
    }

    fn render_styles(&self, cx: &mut Context<Self>) -> Div {
        let controller = &self.controller;
        let options = controller.options();
        let romaji = controller.romaji_style().to_owned();
        let kanji = controller.kanji_style().to_owned();
        let styles: Rc<Vec<String>> = Rc::new(controller.styles().to_vec());
        let names: Vec<SharedString> = styles.iter().cloned().map(SharedString::from).collect();
        let at = |name: &str| styles.iter().position(|style| style == name);
        let combo = |id: &'static str, current, name: SharedString| {
            ComboBox::new(id, names.clone(), current).aria_label(name)
        };
        let this = cx.weak_entity();
        let romaji_combo = combo(
            "kanjiRomajiStyle",
            at(&romaji),
            tr(cx, "karaoke-romaji-style"),
        )
        .on_select({
            let (this, styles, kanji) = (this.clone(), Rc::clone(&styles), kanji.clone());
            move |index, _, cx| {
                let _ = this.update(cx, |this, cx| this.set_styles(&styles[index], &kanji, cx));
            }
        });
        let kanji_combo = combo("kanjiKanjiStyle", at(&kanji), tr(cx, "karaoke-kanji-style"))
            .on_select({
                let styles = Rc::clone(&styles);
                move |index, _, cx| {
                    let _ =
                        this.update(cx, |this, cx| this.set_styles(&romaji, &styles[index], cx));
                }
            });
        let switch = |id: &'static str, text: &str, on: bool, setting: &'static str| {
            kit::checkbox(
                id,
                Some(tr(cx, text)),
                on,
                cx.listener(move |this: &mut Self, on: &bool, _, cx| {
                    this.set_option(setting, *on, cx);
                }),
            )
        };
        let styled = |caption: &str, combo: ComboBox| {
            mirrored_row(cx)
                .flex_1()
                .min_w(px(180.0))
                .max_w(px(260.0))
                .items_center()
                .gap(px(GAP))
                .child(label(tr(cx, caption)))
                .child(div().flex_1().min_w_0().child(combo))
        };
        mirrored_row(cx)
            .w_full()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(GAP))
            .child(styled("karaoke-romaji-eaf98cd8", romaji_combo))
            .child(styled("karaoke-kanji-e4729446", kanji_combo))
            .child(switch(
                "kanjiSuggest",
                "karaoke-suggest-groupings",
                options.suggest,
                SETTING_KANJI_TIMER_SUGGEST,
            ))
            .child(
                switch(
                    "kanjiMulti",
                    "karaoke-multi-highlight",
                    options.multi,
                    SETTING_KANJI_TIMER_MULTI,
                )
                .tooltip(tr(cx, "karaoke-write-each-further-syllable-of")),
            )
            .child(
                switch(
                    "kanjiFurigana",
                    "karaoke-furigana",
                    options.furigana,
                    SETTING_KANJI_TIMER_FURIGANA,
                )
                .tooltip(tr(cx, "karaoke-write-each-kanji-s-reading")),
            )
    }

    fn render_pairs(&self, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let controller = &self.controller;
        let problem = controller.problem();
        let romaji_style = controller.romaji_style().to_owned();
        let pairs = Rc::new(controller.pairs());
        let frame = list_frame(cx).w_full().flex_1().min_h_0().relative();
        if pairs.is_empty() {
            let text: SharedString = match problem {
                KanjiTimerProblem::NoKaraoke => tr_args(
                    cx,
                    "karaoke-no-karaoke-lines-in",
                    &[("arg1", FluentValue::from(romaji_style))],
                )
                .into(),
                KanjiTimerProblem::NoStyles => tr(cx, "karaoke-the-document-has-no-styles"),
                _ => tr(cx, "karaoke-no-lines-to-pair"),
            };
            let tags = (problem == KanjiTimerProblem::NoKaraoke).then(|| {
                tr_args(
                    cx,
                    "karaoke-the-romaji-style-needs-lines",
                    &[("arg1", FluentValue::from("\\k"))],
                )
            });
            return frame.child(
                empty_notes(p.muted)
                    .child(text)
                    .children(tags.map(|text| div().type_role(TypeRole::SMALL, cx).child(text))),
            );
        }
        let bar = self.pair_scroll.0.borrow().base_handle.clone();
        let count = pairs.len();
        let rows = uniform_list(
            "kanjiPairs",
            count,
            cx.processor(move |this, range: Range<usize>, window, cx| {
                range
                    .map(|index| this.pair_row(index, &pairs[index], window, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.pair_scroll)
        .size_full();
        frame
            .child(
                div()
                    .id("kanjiPairList")
                    .role(Role::List)
                    .aria_label(tr(cx, "karaoke-line-pairs"))
                    .absolute()
                    .inset_0()
                    .child(rows),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .end_for(program_direction(cx), px(0.0))
                    .h_full()
                    .child(ScrollBar::vertical("kanjiPairsBar", &bar)),
            )
    }

    fn syllable_cell(
        &self,
        kind: KanjiGroupKind,
        syllable: &KanjiWindowSyllable,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let index = syllable.index;
        cell(kind, false, &p)
            .id(("kanjiSyllable", index))
            .flex_none()
            .h(px(SYLLABLE_HEIGHT))
            .min_w(px(32.0))
            .px(px(6.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.act(window, cx, |timer| timer.click_syllable(index));
            }))
            .child(div().whitespace_nowrap().child(syllable.text.clone()))
            .child(
                div()
                    .mono_font(cx)
                    .type_role(TypeRole::TINY, cx)
                    .text_color(if kind == KanjiGroupKind::Current {
                        p.text
                    } else {
                        p.muted
                    })
                    .child(syllable.cs.to_string()),
            )
            .into_any_element()
    }

    fn group(
        &self,
        at: usize,
        group: &KanjiWindowGroup,
        furigana: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let current = group.kind == KanjiGroupKind::Current;
        let last_character = (group.first + group.characters).checked_sub(1);
        let blank = group.blank;
        let reading = furigana.then(|| {
            let shown = group.furigana.as_ref();
            let typed = shown.is_some_and(|f| f.typed);
            let role = if typed && current {
                TYPED_READING
            } else {
                TypeRole::CAPTION
            };
            div()
                .h(px(14.0))
                .whitespace_nowrap()
                .type_role(role, cx)
                .text_color(if typed || current { p.text } else { p.muted })
                .child(shown.map(|f| f.reading.clone()).unwrap_or_default())
        });
        let differs = furigana && group.furigana.as_ref().is_some_and(|f| f.differs);
        let syllables: Vec<AnyElement> = group
            .syllables
            .iter()
            .map(|syllable| self.syllable_cell(group.kind, syllable, cx))
            .collect();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(GROUP_GAP))
            .child(div().flex().flex_row().gap(px(2.0)).children(syllables))
            .child(
                cell(group.kind, blank, &p)
                    .id(("kanjiGroup", at))
                    .w_full()
                    .h(px(kanji_height(furigana)))
                    .px(px(6.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .when(!blank, |d| d.cursor_pointer())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(window, cx, |timer| {
                            last_character.is_some_and(|last| !blank && timer.click_character(last))
                        });
                    }))
                    .children(reading)
                    .child(
                        div().w_0().flex().justify_center().child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .type_role(KANJI_TEXT, cx)
                                .child(group.kanji.clone()),
                        ),
                    )
                    .when(differs, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(3.0))
                                .right(px(3.0))
                                .size(px(5.0))
                                .rounded(px(2.5))
                                .bg(ink(p.roles.warning())),
                        )
                    }),
            )
            .into_any_element()
    }

    fn rest(
        &self,
        pair: &KanjiPairWindow,
        furigana: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !shows_rest(pair) {
            return None;
        }
        let p = Palette::of(cx);
        let accent = ink(p.roles.accent());
        let syllables: Vec<AnyElement> = pair
            .rest_syllables
            .iter()
            .map(|syllable| {
                let index = syllable.index;
                div()
                    .id(("kanjiRestSyllable", index))
                    .h_full()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(window, cx, |timer| timer.click_syllable(index));
                    }))
                    .child(syllable.text.clone())
                    .into_any_element()
            })
            .collect();
        let kanji: Vec<AnyElement> = pair
            .rest_kanji
            .iter()
            .map(|(index, text)| {
                let index = *index;
                div()
                    .id(("kanjiRestCharacter", index))
                    .h_full()
                    .px(px(2.0))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(1.0))
                    .type_role(KANJI_TEXT, cx)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.raised).border_color(accent).text_color(p.text))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(window, cx, |timer| timer.click_character(index));
                    }))
                    .child(text.clone())
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("kanjiRest")
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(GROUP_GAP))
                .text_color(p.muted)
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    this.over_rest = *over;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(2.0))
                        .h(px(SYLLABLE_HEIGHT))
                        .children(syllables),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(2.0))
                        .h(px(kanji_height(furigana)))
                        .children(kanji),
                )
                .into_any_element(),
        )
    }

    fn render_strip(
        &self,
        pair: &KanjiPairWindow,
        furigana: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let groups: Vec<AnyElement> = pair
            .groups
            .iter()
            .enumerate()
            .map(|(at, group)| self.group(at, group, furigana, cx))
            .collect();
        let rest = self.rest(pair, furigana, cx);
        let scrolled = -self.group_scroll.offset().x;
        let more = self.group_scroll.max_offset().x - scrolled;
        let chevron = |role: &str| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(kit::icon(role, 14.0, p.roles.muted(), window, cx))
        };
        let (points_left, points_right) = if program_direction(cx).is_rtl() {
            ("chevron-right", "chevron-left")
        } else {
            ("chevron-left", "chevron-right")
        };
        let earlier = scrolled > px(0.0) || pair.earlier > 0;
        let later = pair.later > 0 || more > px(1.0);
        let has_keys = self.strip.is_focused(window) || self.focus.is_focused(window);
        div()
            .id("kanjiStrip")
            .track_focus(&self.strip)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.strip_key(event, window, cx);
            }))
            .aria_label(tr(cx, "karaoke-groups"))
            .aria_description(tr(cx, "karaoke-up-and-down-syllables-right"))
            .relative()
            .w_full()
            .flex_none()
            .h(px(SYLLABLE_HEIGHT
                + GROUP_GAP
                + kanji_height(furigana)
                + 2.0 * STRIP_MARGIN))
            .bg(p.field)
            .border_1()
            .border_color(ink(p.roles.control()))
            .rounded(px(1.0))
            .child(
                div()
                    .id("kanjiGroups")
                    .absolute()
                    .inset(px(STRIP_MARGIN - 1.0))
                    .overflow_x_scroll()
                    .track_scroll(&self.group_scroll)
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .children(groups)
                    .children(rest),
            )
            .when(earlier, |d| d.child(chevron(points_left).left_0()))
            .when(later, |d| d.child(chevron(points_right).right_0()))
            .when(has_keys, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(px(-3.0))
                        .border_1()
                        .border_color(ink(p.roles.focus())),
                )
            })
            .into_any_element()
    }

    fn detail_text(&self, detail: Option<&KanjiSelectionDetail>, cx: &App) -> SharedString {
        if self.over_rest {
            return tr(cx, "karaoke-click-a-kanji-the-current");
        }
        let Some(detail) = detail else {
            return SharedString::default();
        };
        let kanji = FluentValue::from(detail.kanji.clone());
        let romaji = FluentValue::from(detail.romaji.clone());
        let cs = FluentValue::from(detail.cs);
        if detail.blank {
            tr_args(cx, "karaoke-blank-cs", &[("arg1", romaji), ("arg2", cs)])
        } else if detail.reading.is_empty() {
            tr_args(
                cx,
                "karaoke-cs-73bff266",
                &[("arg1", kanji), ("arg2", romaji), ("arg3", cs)],
            )
        } else {
            tr_args(
                cx,
                "karaoke-cs-0561655b",
                &[
                    ("arg1", kanji),
                    ("arg2", romaji),
                    ("arg3", FluentValue::from(detail.reading.clone())),
                    ("arg4", cs),
                ],
            )
        }
        .into()
    }

    fn render_detail(
        &self,
        pair: &KanjiPairWindow,
        furigana: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = Palette::of(cx);
        let row = div()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .gap(px(8.0));
        if !pair.no_kanji_left.is_empty() {
            let text = tr_args(
                cx,
                "karaoke-has-no-kanji-left-enter",
                &[("arg1", FluentValue::from(pair.no_kanji_left.clone()))],
            );
            return row
                .items_start()
                .child(kit::icon(
                    "notice-warning",
                    16.0,
                    p.roles.warning(),
                    window,
                    cx,
                ))
                .child(div().flex_1().w_0().child(text));
        }
        let reading = pair
            .detail
            .as_ref()
            .filter(|_| furigana && !self.over_rest)
            .and_then(|detail| detail.furigana.as_ref());
        let hint: Option<SharedString> = reading.and_then(|reading| {
            if !reading.dictionary.is_empty() {
                Some(
                    tr_args(
                        cx,
                        "karaoke-dictionary",
                        &[("arg1", FluentValue::from(reading.dictionary.clone()))],
                    )
                    .into(),
                )
            } else {
                reading.not_sung.then(|| tr(cx, "karaoke-not-sung-in-kana"))
            }
        });
        row.items_center()
            .child(
                div()
                    .flex_1()
                    .w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(p.muted)
                    .child(self.detail_text(pair.detail.as_ref(), cx)),
            )
            .children(hint.map(|text| dictionary_note(text, true, &p, window, cx)))
            .when_some(reading, |d, reading| {
                d.child(label(tr(cx, "karaoke-reading")))
                    .child(
                        div().w(px(120.0)).flex_none().child(
                            TextField::new("kanjiReading", &self.reading)
                                .aria_label(tr(cx, "karaoke-reading")),
                        ),
                    )
                    .child(
                        ToolButton::new(
                            "kanjiUseSuggestion",
                            "restore-default",
                            tr(cx, "karaoke-use-the-suggestion"),
                        )
                        .disabled(!reading.typed)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.act(window, cx, KanjiTimerController::use_suggestion);
                        })),
                    )
            })
    }

    fn command(
        id: &'static str,
        text: &str,
        enabled: bool,
        run: fn(&mut KanjiTimerController) -> bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let run = cx.listener(move |this: &mut Self, _, window, cx| this.act(window, cx, run));
        button(id, tr(cx, text), false, enabled, run)
    }

    fn writing_command(
        id: &'static str,
        text: &str,
        primary: bool,
        enabled: bool,
        step: fn(&mut KanjiTimer) -> bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let write = cx.listener(move |this: &mut Self, _, window, cx| this.write(window, cx, step));
        button(id, tr(cx, text), primary, enabled, write)
    }

    fn render_commands(&self, pair: &KanjiPairWindow, cx: &mut Context<Self>) -> Div {
        let line = Palette::of(cx).line;
        mirrored_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(Self::command(
                "kanjiLink",
                "karaoke-link-df83109a",
                true,
                KanjiTimerController::link,
                cx,
            ))
            .child(Self::command(
                "kanjiUnlink",
                "karaoke-unlink-d1bbe0ec",
                pair.can_unlink,
                KanjiTimerController::unlink,
                cx,
            ))
            .child(
                div()
                    .flex_none()
                    .mx(px(4.0))
                    .w(px(1.0))
                    .h(px(20.0))
                    .bg(line),
            )
            .child(Self::writing_command(
                "kanjiSkipRomaji",
                "karaoke-skip-romaji-line",
                false,
                true,
                KanjiTimer::skip_romaji,
                cx,
            ))
            .child(Self::writing_command(
                "kanjiSkipKanji",
                "karaoke-skip-kanji-line",
                false,
                true,
                KanjiTimer::skip_kanji,
                cx,
            ))
    }

    fn footer(&self, pair: &KanjiPairWindow, cx: &mut Context<Self>) -> Div {
        let dir = program_direction(cx);
        let buttons = div()
            .flex()
            .flex_row_for(dir)
            .justify_end_for(dir)
            .gap(px(6.0))
            .px(panel_padding_px())
            .py(px(8.0))
            .child(
                Self::command(
                    "kanjiPrevious",
                    "karaoke-previous",
                    pair.can_previous,
                    KanjiTimerController::previous_pair,
                    cx,
                )
                .icon("chevron-left"),
            )
            .child(Self::writing_command(
                "kanjiAcceptLine",
                "karaoke-accept-line-a802b488",
                true,
                pair.can_accept,
                KanjiTimer::accept_line,
                cx,
            ));
        div().flex_none().child(rule_line(cx)).child(buttons)
    }

    fn render_result(&self, pair: &KanjiPairWindow, cx: &App) -> Div {
        let p = Palette::of(cx);
        let mut text = String::new();
        let mut tags: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for token in &pair.result_tokens {
            let from = text.len();
            text.push_str(&token.text);
            if token.tag {
                tags.push((
                    from..text.len(),
                    HighlightStyle {
                        color: Some(p.muted),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
        let described = tr_args(
            cx,
            "karaoke-result-5ea636dd",
            &[("arg1", FluentValue::from(text.clone()))],
        );
        div()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(label(tr(cx, "karaoke-result-f3cdc4a1")))
            .child(
                div()
                    .id("kanjiResult")
                    .aria_label(described)
                    .relative()
                    .flex_1()
                    .h(px(30.0))
                    .bg(p.field)
                    .border_1()
                    .border_color(p.line)
                    .rounded(px(1.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(7.0))
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .mono_font(cx)
                            .child(StyledText::new(text).with_highlights(tags)),
                    ),
            )
            .child(
                label(tr_args(
                    cx,
                    "karaoke-cs-ffd7e4a4",
                    &[("arg1", FluentValue::from(pair.total_cs))],
                ))
                .type_role(TypeRole::SMALL, cx)
                .text_color(p.muted),
            )
    }

    fn render_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let column = div().flex().flex_col().gap(px(GAP));
        let furigana = self.controller.options().furigana;
        let problem = self.controller.problem();
        let Some(pair) = self.controller.pair_window() else {
            let text = if problem == KanjiTimerProblem::None {
                tr(cx, "karaoke-no-pair-with-both-lines")
            } else {
                tr(cx, "karaoke-choose-the-romaji-and-kanji")
            };
            return column.child(
                list_frame(cx)
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h(px(LEAST_LIST_HEIGHT))
                    .child(empty_notes(p.muted).child(text)),
            );
        };
        let seconds = tr_args(
            cx,
            "karaoke-s",
            &[(
                "arg1",
                FluentValue::from(format!("{:.2}", f64::from(pair.duration_cs) / 100.0)),
            )],
        );
        column
            .child(
                mirrored_row(cx)
                    .items_center()
                    .gap(px(10.0))
                    .child(div().mono_font(cx).child(pair.times.clone()))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(p.muted)
                            .child(seconds),
                    ),
            )
            .child(self.render_strip(&pair, furigana, window, cx))
            .child(self.render_detail(&pair, furigana, window, cx))
            .child(self.render_commands(&pair, cx))
            .child(self.render_result(&pair, cx))
            .child(key_hints(&p, cx))
    }
}

fn ink(colour: Colour) -> Hsla {
    Hsla::from(colour_to_rgba(colour))
}

const fn kanji_height(furigana: bool) -> f32 {
    if furigana {
        KANJI_HEIGHT_WITH_READING
    } else {
        KANJI_HEIGHT
    }
}

fn shows_rest(pair: &KanjiPairWindow) -> bool {
    pair.later == 0 && !(pair.rest_syllables.is_empty() && pair.rest_kanji.is_empty())
}

fn empty_notes(muted: Hsla) -> Div {
    div()
        .absolute()
        .inset_0()
        .px(px(16.0))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(4.0))
        .text_center()
        .text_color(muted)
}

fn dictionary_note(text: SharedString, small: bool, p: &Palette, window: &Window, cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(if small { 5.0 } else { 6.0 }))
        .text_color(p.muted)
        .when(small, |d| d.type_role(TypeRole::SMALL, cx))
        .child(kit::icon("dictionary", 14.0, p.roles.muted(), window, cx))
        .child(text)
}

fn cell(kind: KanjiGroupKind, blank: bool, p: &Palette) -> Div {
    let control = ink(p.roles.control());
    let hatch = if kind == KanjiGroupKind::Current {
        ink(p.roles.accent())
    } else {
        p.line
    };
    let base = div().relative();
    let base = match kind {
        KanjiGroupKind::Suggested => base.child(drawn_over(move |bounds, window| {
            paint_dashed_box(bounds, control, window);
        })),
        KanjiGroupKind::Current => solid_cell(base, p.select, ink(p.roles.accent())),
        KanjiGroupKind::Done => solid_cell(base, ink(p.roles.panel()), p.line),
    };
    base.when(blank, |d| {
        d.child(drawn_over(move |bounds, window| {
            paint_hatch(bounds, hatch, window);
        }))
    })
}

fn solid_cell(base: Div, fill: Hsla, edge: Hsla) -> Div {
    base.child(drawn_over(move |bounds, window| {
        window.paint_quad(gpui::quad(
            bounds,
            px(1.0),
            fill,
            px(1.0),
            edge,
            BorderStyle::Solid,
        ));
    }))
}

fn drawn_over(paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| paint(bounds, window),
    )
    .absolute()
    .inset_0()
}

fn paint_dashed_box(bounds: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let half = px(0.5);
    let (left, top) = (bounds.left() + half, bounds.top() + half);
    let (right, bottom) = (bounds.right() - half, bounds.bottom() - half);
    let mut path = PathBuilder::stroke(px(1.0)).dash_array(&[px(3.0), px(2.0)]);
    path.move_to(point(left, top));
    for corner in [(right, top), (right, bottom), (left, bottom), (left, top)] {
        path.line_to(point(corner.0, corner.1));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn paint_hatch(bounds: Bounds<Pixels>, colour: Hsla, window: &mut Window) {
    let inner = bounds.dilate(px(-1.0));
    let height = f32::from(inner.size.height);
    let width = f32::from(inner.size.width);
    let mut lines = PathBuilder::stroke(px(1.0));
    let mut x = -height;
    while x < width {
        lines.move_to(point(inner.left() + px(x), inner.bottom()));
        lines.line_to(point(inner.left() + px(x + height), inner.top()));
        x += HATCH_STEP;
    }
    if let Ok(lines) = lines.build() {
        window.with_content_mask(Some(ContentMask { bounds: inner }), |window| {
            window.paint_path(lines, colour);
        });
    }
}

fn keycap(text: impl Into<SharedString>, p: &Palette, cx: &App) -> Div {
    let control = ink(p.roles.control());
    let height = UiFont::current(cx).role_line_height(KEYCAP) + px(3.0);
    div()
        .relative()
        .flex_none()
        .h(height)
        .min_w(height)
        .px(px(3.0))
        .flex()
        .justify_center()
        .rounded(px(3.0))
        .border_1()
        .border_color(control)
        .bg(p.raised)
        .type_role(KEYCAP, cx)
        .child(
            div()
                .absolute()
                .left(px(-1.0))
                .right(px(-1.0))
                .bottom(px(-1.0))
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(control),
        )
        .child(text.into())
}

fn key_hints(p: &Palette, cx: &App) -> Div {
    let hint = |id: &str| {
        div()
            .pe_for(program_direction(cx), px(6.0))
            .type_role(TypeRole::SMALL, cx)
            .text_color(p.muted)
            .child(tr(cx, id))
            .into_any_element()
    };
    let key = |text: SharedString| keycap(text, p, cx).into_any_element();
    let named = |id: &str| key(tr(cx, id));
    let hints = [
        key("\u{2191}".into()),
        key("\u{2193}".into()),
        hint("karaoke-romaji-57e3e663"),
        key("\u{2190}".into()),
        key("\u{2192}".into()),
        hint("karaoke-kanji-764c0cc3"),
        named("karaoke-enter"),
        hint("karaoke-link-94cc1e9f"),
        named("karaoke-backspace"),
        hint("karaoke-unlink-1be38c36"),
        named("karaoke-page-up"),
        named("karaoke-page-down"),
        hint("karaoke-other-lines"),
        named("karaoke-ctrl-enter"),
        hint("karaoke-accept-line-b292db58"),
        named("karaoke-ctrl-z"),
        hint("karaoke-undo"),
    ];
    div()
        .w_full()
        .flex()
        .flex_row_for(program_direction(cx))
        .flex_wrap()
        .gap(px(5.0))
        .children(hints)
}

impl EventEmitter<PanelEvent> for KanjiTimerPanel {}

impl Focusable for KanjiTimerPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for KanjiTimerPanel {
    fn panel_name(&self) -> &'static str {
        KANJI_TIMER_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(KANJI_TIMER_PANEL_NAME);
        state.info = PanelInfo::panel(Value::Null);
        state
    }
}

impl Panel for KanjiTimerPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr(cx, TITLE)
    }
}

impl KanjiTimerPanel {
    fn notes(&self, window: &Window, cx: &App) -> Vec<Div> {
        let p = Palette::of(cx);
        let dictionary = self.controller.no_dictionary().then(|| {
            dictionary_note(
                tr(cx, "karaoke-no-reading-dictionary-readings-come"),
                false,
                &p,
                window,
                cx,
            )
        });
        let is_same_style = self.controller.problem() == KanjiTimerProblem::SameStyle;
        let same_style = is_same_style.then(|| {
            mirrored_row(cx)
                .items_center()
                .gap(px(6.0))
                .text_color(p.danger)
                .child(kit::icon(
                    "notice-error",
                    16.0,
                    p.roles.danger(),
                    window,
                    cx,
                ))
                .child(tr(cx, "karaoke-choose-two-different-styles"))
        });
        dictionary.into_iter().chain(same_style).collect()
    }

    fn accept_suggestions(&self, cx: &mut Context<Self>) -> Div {
        let pairs = self.controller.pairs();
        let suggested = pairs
            .iter()
            .filter(|pair| pair.status == KanjiTimerStatus::Suggested)
            .count();
        let text = tr_args(
            cx,
            "karaoke-accept-suggestions",
            &[("count", FluentValue::from(suggested))],
        );
        mirrored_row(cx).flex_none().child(button(
            "kanjiAcceptAll",
            text,
            false,
            suggested > 0,
            cx.listener(|this, _, window, cx| {
                this.write(window, cx, |timer| timer.accept_all_suggestions() > 0);
            }),
        ))
    }
}

impl Render for KanjiTimerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.catch_up(cx);
        let shown = self.reading_in_field().unwrap_or_default();
        if shown != self.shown_reading && !self.reading.focus_handle(cx).is_focused(window) {
            self.show_reading(window, cx);
        }
        let p = Palette::of(cx);
        let dir = program_direction(cx);
        let is_wide = self.width.get() >= WIDE;
        let styles = self.render_styles(cx);
        let notes = self.notes(window, cx);
        let pairs = div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(self.render_pairs(cx))
            .child(self.accept_suggestions(cx));
        let footer = self
            .controller
            .pair_window()
            .map(|pair| self.footer(&pair, cx));
        let pair = self.render_pair(window, cx);
        let matching = div()
            .w_full()
            .flex_grow_1()
            .flex_shrink_0()
            .flex()
            .gap(px(GAP));
        let matching = if is_wide {
            matching
                .min_h(px(LEAST_LIST_HEIGHT))
                .flex_row_for(dir)
                .child(pairs.w(px(LIST_WIDTH)).flex_none())
                .child(pair.flex_1().min_w_0())
        } else {
            matching
                .flex_col()
                .child(pair.w_full().flex_none())
                .child(pairs.w_full().flex_grow_1().min_h(px(LEAST_LIST_HEIGHT)))
        };
        div()
            .id("kanji-timer")
            .key_context("KanjiTimer")
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label(tr(cx, TITLE))
            .aria_description(tr(cx, "karaoke-up-and-down-syllables-right"))
            .on_key_down(cx.listener(Self::panel_key))
            .size_full()
            .flex()
            .flex_col()
            .text_color(p.text)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(measure_width(&self.width, cx))
                    .child(
                        div()
                            .id("kanjiScroll")
                            .size_full()
                            .overflow_x_hidden()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .w_full()
                                    .min_h_full()
                                    .p(panel_padding_px())
                                    .flex()
                                    .flex_col()
                                    .gap(px(GAP))
                                    .text_align_for(dir)
                                    .child(styles)
                                    .children(notes)
                                    .child(matching),
                            ),
                    )
                    .child(ScrollBar::vertical("kanjiScrollBar", &self.scroll).at_edge()),
            )
            .children(footer)
    }
}

pub struct KanjiTimerPanelRegistration;

impl PanelRegistration for KanjiTimerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("kanji-timer".into()),
            preferred_placement: DockPlacement::Bottom,
            minimum_body_hint: size(px(280.0), px(240.0)),
            ..PanelDescriptor::new(KANJI_TIMER_PANEL_NAME, TITLE)
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let shell = settings_window(window, cx);
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let panel = cx.new(|cx| KanjiTimerPanel::new(shell, window, cx));
        DockPanelEntry::new(meta, panel)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::{Selection, SubtitleDocument};
    use hikari_shell::{WorkspaceEntity, install_shell_globals};

    use super::*;

    const TIMED: &str = "[V4+ Styles]\nFormat: Name, Fontname, Fontsize\n\
Style: Romaji,Arial,20\nStyle: Kanji,Arial,20\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Kanji,,0,0,0,,\u{98a8}\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Kanji,,0,0,0,,\u{98a8}\n";

    #[gpui::test]
    fn an_accepted_line_is_one_step_beside_edits_made_in_the_grid(cx: &mut TestAppContext) {
        const SHELL: WindowId = WindowId(0);
        let session = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let document = SubtitleDocument::new(load_ass(TIMED.as_bytes()).document);
            workspace.update(cx, |ws, cx| {
                let id = ws.create_unsaved_in(SHELL, document, cx);
                ws.session_entity(id).expect("open")
            })
        });
        let window = cx.add_window(|_, _| Empty);
        let panel = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| KanjiTimerPanel::new(SHELL, window, cx))
            })
            .expect("window");
        let lines: Vec<LineId> = session.read_with(cx, |session, _| {
            session.document().lines().map(|line| line.id).collect()
        });
        let kanji = |cx: &mut TestAppContext| -> Vec<String> {
            session.read_with(cx, |session, _| {
                let lines = session.document().lines().skip(2);
                lines
                    .map(|line| String::from_utf8_lossy(&line.text).into_owned())
                    .collect()
            })
        };
        let in_panel = |cx: &mut TestAppContext,
                        run: fn(
            &mut KanjiTimerPanel,
            &mut Window,
            &mut Context<KanjiTimerPanel>,
        )| {
            window
                .update(cx, |_, window, cx| {
                    panel.update(cx, |panel, cx| run(panel, window, cx));
                })
                .expect("window");
            cx.run_until_parked();
        };
        let accept = |cx: &mut TestAppContext| {
            in_panel(cx, |panel, window, cx| {
                panel.write(window, cx, KanjiTimer::accept_line);
            });
        };

        session.update(cx, |session, cx| {
            let second = Selection {
                selected: [lines[1]].into(),
                active: Some(lines[1]),
                ..Selection::default()
            };
            session.set_selection(second, cx);
            session.edit_draft_text(lines[3], "\u{98a8}\u{97f3}".into(), cx);
        });
        accept(cx);
        assert_eq!(kanji(cx), ["\u{98a8}", "{\\k50}\u{98a8}{\\k50}\u{97f3}"]);

        in_panel(cx, KanjiTimerPanel::undo);
        assert_eq!(kanji(cx), ["\u{98a8}", "\u{98a8}\u{97f3}"]);
        in_panel(cx, KanjiTimerPanel::redo);
        assert_eq!(kanji(cx), ["\u{98a8}", "{\\k50}\u{98a8}{\\k50}\u{97f3}"]);
    }
}
