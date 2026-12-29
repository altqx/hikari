use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BorderStyle, Bounds, ContentMask, Context, Div, Entity,
    FocusHandle, Focusable, FontWeight, Global, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels, Render, ScrollHandle,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Subscription, UniformListScrollHandle, Window, accesskit::Role, canvas, div, point, px,
    uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_audio_core::{
    DictionaryFactory, KanjiGroupKind, KanjiPairRow, KanjiPairWindow, KanjiSelectionDetail,
    KanjiTimerController, KanjiTimerOptions, KanjiTimerProblem, KanjiTimerStatus, KanjiWindowGroup,
    KanjiWindowSyllable, OwnedReadingAnalyzer, ReadingWord, SETTING_KANJI_TIMER_FURIGANA,
    SETTING_KANJI_TIMER_MULTI, SETTING_KANJI_TIMER_SUGGEST,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentValue;
use hikari_settings::{SettingValue, WindowId};
use hikari_shell::controls::{ComboBox, ScrollBar, TextField, ToolButton};
use hikari_shell::{
    AdmitClose, DialogContent, DocumentSessionChanged, I18nHandle, LocaleDirectionExt as _,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, MessageHost, NoticeSeverity,
    ServiceRegistryGlobal, SettingsHandle, UnappliedWork, WindowDocumentChanged, WorkspaceChanged,
    WorkspaceHandle, colour_to_rgba, program_direction,
};
use hikari_theme::{Colour, TypeRole, UiFont, UiFontStyled as _};

use super::active_session;
use super::kit::{self, DialogBody, Palette, button, label, list_frame, mirrored_row, tr, tr_args};

const DIALOG_ID: &str = "kanjiTimer";
const LIST_WIDTH: f32 = 300.0;
const LIST_HEIGHT: f32 = 380.0;
const PAIR_LEAST_WIDTH: f32 = 420.0;
const PAIR_LEAST_HEIGHT: f32 = 270.0;
const STRIP_MARGIN: f32 = 12.0;
const SYLLABLE_HEIGHT: f32 = 40.0;
const KANJI_HEIGHT: f32 = 44.0;
const KANJI_HEIGHT_WITH_READING: f32 = 58.0;
const GROUP_GAP: f32 = 4.0;
const HATCH_STEP: f32 = 6.0;
const KANJI_TEXT: TypeRole = TypeRole::new(22.0, FontWeight::NORMAL);
const PAIR_KANJI_TEXT: TypeRole = TypeRole::new(14.0, FontWeight::NORMAL);
const TYPED_READING: TypeRole = TypeRole::new(11.0, FontWeight::BOLD);
const KEYCAP: TypeRole = TypeRole::pixel_factor(0.8, FontWeight::BOLD);

/// One shell window's timer for every document, which outlives its dialog as in qt-final.
struct KanjiTimerModel {
    controller: KanjiTimerController,
    _workspace: Option<Subscription>,
}

#[derive(Default)]
struct KanjiTimers(BTreeMap<WindowId, Entity<KanjiTimerModel>>);

impl Global for KanjiTimers {}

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

fn model(shell: WindowId, cx: &mut App) -> Entity<KanjiTimerModel> {
    if let Some(model) = cx.default_global::<KanjiTimers>().0.get(&shell) {
        return model.clone();
    }
    let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone());
    let controller = KanjiTimerController::new(dictionary(cx));
    let model = cx.new(|cx| KanjiTimerModel {
        controller,
        _workspace: workspace.map(|workspace| {
            cx.subscribe(
                &workspace,
                |this: &mut KanjiTimerModel, _, event: &WorkspaceChanged, cx| {
                    if let WorkspaceChanged::Closed(id) = event {
                        this.controller.forget(id.0);
                        cx.notify();
                    }
                },
            )
        }),
    });
    let timers = &mut cx.default_global::<KanjiTimers>().0;
    timers.insert(shell, model.clone());
    model
}

fn models(cx: &App) -> Vec<Entity<KanjiTimerModel>> {
    cx.try_global::<KanjiTimers>()
        .map(|timers| timers.0.values().cloned().collect())
        .unwrap_or_default()
}

pub(super) struct AcceptedTiming;

impl UnappliedWork for AcceptedTiming {
    fn has_pending(&self, document: DocumentId, cx: &App) -> bool {
        models(cx)
            .iter()
            .any(|model| model.read(cx).controller.pending_for(document.0) > 0)
    }

    fn apply(&self, document: DocumentId, cx: &mut App) -> bool {
        let Some(session) = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).session_entity(document))
        else {
            return false;
        };
        models(cx).into_iter().all(|model| {
            model.update(cx, |model, cx| {
                let applied = session.update(cx, |entity, cx| {
                    entity.update_session(cx, |session| {
                        model.controller.apply_to(document.0, session)
                    })
                });
                cx.notify();
                applied.is_ok()
            })
        })
    }

    fn discard(&self, document: DocumentId, cx: &mut App) {
        for model in models(cx) {
            model.update(cx, |model, cx| {
                model.controller.forget(document.0);
                cx.notify();
            });
        }
    }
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

pub(super) fn open(shell: WindowId, cx: &mut App) {
    if kit::raise_if_open(DIALOG_ID, shell, cx) {
        return;
    }
    kit::open_dialog(DIALOG_ID, false, shell, cx, move |window, cx| {
        KanjiTimerDialog::new(shell, window, cx)
    });
}

struct KanjiTimerDialog {
    shell: WindowId,
    model: Entity<KanjiTimerModel>,
    strip: FocusHandle,
    reading: Entity<InputState>,
    shown_reading: String,
    over_rest: bool,
    close_answered: Rc<Cell<bool>>,
    messages: Entity<MessageHost>,
    pair_scroll: UniformListScrollHandle,
    group_scroll: ScrollHandle,
    session: Option<(DocumentId, Subscription)>,
    _subs: Vec<Subscription>,
}

impl KanjiTimerDialog {
    fn new(shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = model(shell, cx);
        let options = saved_options(shell, cx);
        let session = active_session(shell, cx);
        model.update(cx, |model, cx| {
            model.controller.set_options(options);
            if let Some((id, session)) = &session {
                model.controller.open(id.0, session.read(cx).session());
            }
        });
        let reading = kit::new_input("", Some(tr(cx, "karaoke-no-furigana")), window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut subs = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &reading,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.act(window, cx, |_| {}),
                    InputEvent::Blur => this.commit_reading(window, cx),
                    _ => {}
                },
            ),
        ];
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&workspace, |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == this.shell {
                        this.follow(cx);
                    }
                }),
            );
        }
        let mut this = Self {
            shell,
            model,
            strip: cx.focus_handle().tab_stop(true),
            reading,
            shown_reading: String::new(),
            over_rest: false,
            close_answered: Rc::default(),
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            pair_scroll: UniformListScrollHandle::new(),
            group_scroll: ScrollHandle::new(),
            session: None,
            _subs: subs,
        };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some((id, session)) = active_session(self.shell, cx) else {
            self.session = None;
            cx.notify();
            return;
        };
        self.model.update(cx, |model, cx| {
            model
                .controller
                .document_edited(id.0, session.read(cx).session());
        });
        if self.session.as_ref().is_none_or(|(open, _)| *open != id) {
            let sub = cx.subscribe(&session, |this, _, event: &DocumentSessionChanged, cx| {
                if event.diff.document {
                    this.follow(cx);
                }
            });
            self.session = Some((id, sub));
        }
        cx.notify();
    }

    /// The current group's reading, while its field shows.
    fn reading_in_field(&self, cx: &App) -> Option<String> {
        let controller = &self.model.read(cx).controller;
        if !controller.options().furigana {
            return None;
        }
        let pair = controller.pair_window()?;
        if !pair.no_kanji_left.is_empty() {
            return None;
        }
        Some(pair.detail?.furigana?.reading)
    }

    fn commit_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading_in_field(cx).is_none() {
            return;
        }
        let typed = kit::input_text(&self.reading, cx);
        if typed != self.shown_reading {
            self.model.update(cx, |model, cx| {
                model.controller.set_reading(&typed);
                cx.notify();
            });
        }
        self.show_reading(window, cx);
    }

    fn show_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = self.reading_in_field(cx).unwrap_or_default();
        self.shown_reading.clone_from(&reading);
        if kit::input_text(&self.reading, cx) != reading {
            self.reading
                .update(cx, |state, cx| state.set_value(reading, window, cx));
        }
    }

    /// Runs a command on the timer after taking a reading still being typed.
    fn act<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut KanjiTimerController) -> R,
    ) {
        self.commit_reading(window, cx);
        self.strip.focus(window, cx);
        self.model.update(cx, |model, cx| {
            command(&mut model.controller);
            cx.notify();
        });
        self.show_reading(window, cx);
        self.reveal(cx);
        cx.notify();
    }

    fn reveal(&self, cx: &App) {
        let controller = &self.model.read(cx).controller;
        if let Ok(current) = usize::try_from(controller.current()) {
            self.pair_scroll
                .scroll_to_item(current, ScrollStrategy::Nearest);
        }
        let Some(pair) = controller.pair_window() else {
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
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |store, cx| {
                let _ = store.set(id, SettingValue::Bool(on), cx);
            });
        }
        let options = saved_options(self.shell, cx);
        self.model.update(cx, |model, cx| {
            model.controller.set_options(options);
            cx.notify();
        });
    }

    fn set_styles(&mut self, romaji: &str, kanji: &str, cx: &mut Context<Self>) {
        let Some((id, session)) = active_session(self.shell, cx) else {
            return;
        };
        let controller = &self.model.read(cx).controller;
        let is_change = romaji != controller.romaji_style() || kanji != controller.kanji_style();
        let pending = controller.pending();
        if is_change && pending > 0 {
            let this = cx.weak_entity();
            let (romaji, kanji) = (romaji.to_owned(), kanji.to_owned());
            self.ask_pending(
                pending,
                move |cx| {
                    let _ = this.update(cx, |this, cx| this.set_styles(&romaji, &kanji, cx));
                },
                cx,
            );
            return;
        }
        self.model.update(cx, |model, cx| {
            model
                .controller
                .set_styles(romaji, kanji, id.0, session.read(cx).session());
            cx.notify();
        });
    }

    fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let applied = active_session(self.shell, cx).is_some_and(|(id, session)| {
            self.model.update(cx, |model, cx| {
                let applied = session.update(cx, |entity, cx| {
                    entity.update_session(cx, |session| model.controller.apply(id.0, session))
                });
                cx.notify();
                matches!(applied, Ok(true))
            })
        });
        if !applied {
            let spec = MessageBoxSpec {
                title: self.title(cx).to_string(),
                text: tr(cx, "karaoke-the-kanji-timing-could-not").to_string(),
                detail: Some(tr(cx, "karaoke-the-subtitles-are-read-only").to_string()),
                severity: NoticeSeverity::Error,
                ..MessageBoxSpec::default()
            };
            self.messages
                .update(cx, |host, cx| host.ask(spec, None, cx));
        }
        applied
    }

    fn ask_pending(
        &mut self,
        pending: usize,
        settled: impl FnOnce(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let choice = |id: &str, text: &str, role, is_default| {
            MessageChoice::new(id, tr(cx, text).to_string(), role, is_default)
        };
        let spec = MessageBoxSpec {
            title: self.title(cx).to_string(),
            text: tr_args(
                cx,
                "karaoke-apply-the-kanji-timing-of",
                &[("count", FluentValue::from(pending))],
            ),
            detail: Some(tr(cx, "karaoke-they-are-done-but-not").to_string()),
            severity: NoticeSeverity::Warning,
            choices: vec![
                choice("apply", "karaoke-apply", MessageChoiceRole::Accept, true),
                choice(
                    "discard",
                    "karaoke-discard",
                    MessageChoiceRole::Destructive,
                    false,
                ),
                choice("cancel", "karaoke-cancel", MessageChoiceRole::Reject, false),
            ],
            ..MessageBoxSpec::default()
        };
        let this = cx.weak_entity();
        self.messages.update(cx, |host, cx| {
            host.ask(
                spec,
                Some(Box::new(move |outcome, _, cx| {
                    cx.defer(move |cx| {
                        let is_settled = this
                            .update(cx, |this, cx| this.settle_pending(&outcome.choice_id, cx))
                            .unwrap_or(false);
                        if is_settled {
                            settled(cx);
                        }
                    });
                })),
                cx,
            );
        });
    }

    fn settle_pending(&mut self, choice: &str, cx: &mut Context<Self>) -> bool {
        match choice {
            "apply" => self.apply(cx),
            "discard" => {
                if let Some((id, session)) = active_session(self.shell, cx) {
                    self.model.update(cx, |model, cx| {
                        model.controller.discard(id.0, session.read(cx).session());
                        cx.notify();
                    });
                }
                true
            }
            _ => false,
        }
    }

    fn strip_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.strip.is_focused(window) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.secondary(cx);
        let run: fn(&mut KanjiTimerController) -> bool = match event.keystroke.key.as_str() {
            "up" => KanjiTimerController::grow_syllables,
            "down" => KanjiTimerController::shrink_syllables,
            "right" => KanjiTimerController::grow_characters,
            "left" => KanjiTimerController::shrink_characters,
            "enter" if command => KanjiTimerController::accept_line,
            "enter" => KanjiTimerController::enter,
            "backspace" => KanjiTimerController::unlink,
            "z" if command && modifiers.shift => KanjiTimerController::redo,
            "z" if command => KanjiTimerController::undo,
            "y" if command => KanjiTimerController::redo,
            _ => return,
        };
        cx.stop_propagation();
        self.act(window, cx, run);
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
                KanjiTimerStatus::Done => "karaoke-done",
                KanjiTimerStatus::Applied => "karaoke-applied",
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
        let current = usize::try_from(self.model.read(cx).controller.current()) == Ok(index);
        let working = current
            && row.groups.is_some()
            && !matches!(
                row.status,
                KanjiTimerStatus::Done | KanjiTimerStatus::Applied
            );
        let (icon, tint) = match row.status {
            _ if working => (None, p.roles.text()),
            KanjiTimerStatus::Done => (Some("commit"), p.roles.success()),
            KanjiTimerStatus::Applied => (Some("commit"), p.roles.muted()),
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
                                this.act(window, cx, |timer| timer.pair_again(index as isize));
                            }),
                        )),
                )
            })
            .into_any_element()
    }

    fn render_styles(&self, cx: &mut Context<Self>) -> Div {
        let controller = &self.model.read(cx).controller;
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
                true,
                cx.listener(move |this: &mut Self, on: &bool, _, cx| {
                    this.set_option(setting, *on, cx);
                }),
            )
        };
        div()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(label(tr(cx, "karaoke-romaji-eaf98cd8")))
            .child(div().w(px(180.0)).flex_none().child(romaji_combo))
            .child(label(tr(cx, "karaoke-kanji-e4729446")).ms_for(program_direction(cx), px(12.0)))
            .child(div().w(px(180.0)).flex_none().child(kanji_combo))
            .child(div().flex_1())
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
        let controller = &self.model.read(cx).controller;
        let problem = controller.problem();
        let romaji_style = controller.romaji_style().to_owned();
        let pairs = Rc::new(controller.pairs());
        let frame = list_frame(cx)
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_none()
            .relative();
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
                    .size_full()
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
                            if let (false, Some(last)) = (blank, last_character) {
                                timer.click_character(last);
                            }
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
        let earlier = scrolled > px(0.0) || pair.earlier > 0;
        let later = pair.later > 0 || more > px(1.0);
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
            .when(earlier, |d| d.child(chevron("chevron-left").left_0()))
            .when(later, |d| d.child(chevron("chevron-right").right_0()))
            .when(self.strip.is_focused(window), |d| {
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

    fn render_commands(&self, pair: &KanjiPairWindow, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let command = |id: &'static str,
                       text: &str,
                       enabled: bool,
                       run: fn(&mut KanjiTimerController) -> bool| {
            button(
                id,
                tr(cx, text),
                false,
                enabled,
                cx.listener(move |this: &mut Self, _, window, cx| this.act(window, cx, run)),
            )
        };
        let room = Rc::new(Cell::new(px(0.0)));
        let given = Rc::clone(&room);
        div()
            .relative()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .child(
                canvas(
                    move |bounds, _, _| given.set(bounds.size.width),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .min_w_full()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(6.0))
                    .child(grow_window_to_fit(room))
                    .child(command(
                        "kanjiLink",
                        "karaoke-link-df83109a",
                        true,
                        KanjiTimerController::link,
                    ))
                    .child(command(
                        "kanjiUnlink",
                        "karaoke-unlink-d1bbe0ec",
                        pair.can_unlink,
                        KanjiTimerController::unlink,
                    ))
                    .child(
                        div()
                            .flex_none()
                            .mx(px(4.0))
                            .w(px(1.0))
                            .h(px(20.0))
                            .bg(p.line),
                    )
                    .child(command(
                        "kanjiSkipRomaji",
                        "karaoke-skip-romaji-line",
                        true,
                        KanjiTimerController::skip_romaji,
                    ))
                    .child(command(
                        "kanjiSkipKanji",
                        "karaoke-skip-kanji-line",
                        true,
                        KanjiTimerController::skip_kanji,
                    ))
                    .child(div().flex_1())
                    .child(
                        command(
                            "kanjiPrevious",
                            "karaoke-previous",
                            pair.can_previous,
                            KanjiTimerController::previous,
                        )
                        .icon("chevron-left"),
                    )
                    .child(command(
                        "kanjiAcceptLine",
                        "karaoke-accept-line-a802b488",
                        pair.can_accept,
                        KanjiTimerController::accept_line,
                    )),
            )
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
        let column = div()
            .flex_1()
            .min_w(px(PAIR_LEAST_WIDTH))
            .flex()
            .flex_col()
            .gap(px(10.0));
        let controller = &self.model.read(cx).controller;
        let furigana = controller.options().furigana;
        let problem = controller.problem();
        let Some(pair) = controller.pair_window() else {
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

/// Widens the window when a pair appears whose buttons need more room, as Qt's layout does.
fn grow_window_to_fit(room: Rc<Cell<Pixels>>) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let missing = bounds.size.width - room.get();
            if missing >= px(1.0) {
                let mut size = window.viewport_size();
                size.width += missing.ceil();
                hikari_dock::resize_on_screen(window, size, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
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

impl Focusable for KanjiTimerDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.strip.clone()
    }
}

impl DialogBody for KanjiTimerDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "karaoke-kanji-timer")
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn resizable(&self) -> bool {
        true
    }

    fn shrink_height(&self) -> f32 {
        LIST_HEIGHT - PAIR_LEAST_HEIGHT
    }

    fn initial_focus(&self, _cx: &App) -> Option<FocusHandle> {
        Some(self.strip.clone())
    }

    fn plain_initial_focus(&self) -> bool {
        true
    }

    fn admit_close(&self, cx: &Context<Self>) -> Option<AdmitClose> {
        let this = cx.weak_entity();
        let model = self.model.clone();
        let answered = self.close_answered.clone();
        let shell = self.shell;
        Some(Rc::new(move |cx| {
            let pending = model.read(cx).controller.pending();
            if answered.take() || pending == 0 {
                return true;
            }
            let this = this.clone();
            let answered = answered.clone();
            let close = move |cx: &mut App| {
                answered.set(true);
                kit::finish(DIALOG_ID, shell, false, cx);
            };
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.ask_pending(pending, close, cx));
            });
            false
        }))
    }

    fn closed(&mut self, cx: &mut App) {
        self.model.update(cx, |model, _| model.controller.close());
    }
}

impl DialogContent for KanjiTimerDialog {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let controller = &self.model.read(cx).controller;
        let suggested = controller.problem() == KanjiTimerProblem::None
            && controller
                .pairs()
                .iter()
                .any(|pair| pair.status == KanjiTimerStatus::Suggested);
        vec![
            button(
                "kanjiAcceptAll",
                tr(cx, "karaoke-accept-all-suggestions"),
                false,
                suggested,
                cx.listener(|this, _, window, cx| {
                    this.act(window, cx, KanjiTimerController::accept_all);
                }),
            )
            .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let pending = self.model.read(cx).controller.pending();
        let this = cx.weak_entity();
        let shell = self.shell;
        vec![
            button(
                "kanjiApply",
                tr(cx, "karaoke-apply"),
                true,
                pending > 0,
                cx.listener(|this, _, window, cx| {
                    this.commit_reading(window, cx);
                    this.apply(cx);
                }),
            )
            .into_any_element(),
            button(
                "kanjiClose",
                tr(cx, "karaoke-close"),
                false,
                true,
                move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.commit_reading(window, cx));
                    kit::finish(DIALOG_ID, shell, false, cx);
                },
            )
            .into_any_element(),
        ]
    }
}

impl Render for KanjiTimerDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.reading_in_field(cx).unwrap_or_default();
        if shown != self.shown_reading && !self.reading.focus_handle(cx).is_focused(window) {
            self.show_reading(window, cx);
        }
        let p = Palette::of(cx);
        let controller = &self.model.read(cx).controller;
        let no_dictionary = controller.no_dictionary();
        let same_style = controller.problem() == KanjiTimerProblem::SameStyle;
        let dictionary = no_dictionary.then(|| {
            div().w_full().flex().justify_end().child(dictionary_note(
                tr(cx, "karaoke-no-reading-dictionary-readings-come"),
                false,
                &p,
                window,
                cx,
            ))
        });
        let same = same_style.then(|| {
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
        let styles = self.render_styles(cx);
        let pairs = self.render_pairs(cx);
        let pair = self.render_pair(window, cx);
        kit::body_column(cx)
            .min_w_full()
            .h_full()
            .child(styles)
            .children(dictionary)
            .children(same)
            .child(
                div()
                    .w_full()
                    .flex_grow_1()
                    .flex_shrink_1()
                    .flex_basis(px(LIST_HEIGHT))
                    .min_h_0()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .gap(px(16.0))
                    .child(pairs)
                    .child(pair),
            )
            .child(self.messages.read(cx).box_view().clone())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_shell::{I18nEntity, WorkspaceEntity, install_shell_globals};

    use super::*;

    const TIMED: &str = "[V4+ Styles]\nFormat: Name, Fontname, Fontsize\n\
Style: Romaji,Arial,20\nStyle: Kanji,Arial,20\nStyle: Other,Arial,20\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Kanji,,0,0,0,,\u{98a8}\n";

    #[gpui::test]
    fn another_style_is_taken_only_after_the_accepted_timing_is_settled(cx: &mut TestAppContext) {
        const SHELL: WindowId = WindowId(0);
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            workspace
        });
        let document = SubtitleDocument::new(load_ass(TIMED.as_bytes()).document);
        let id = workspace.update(cx, |ws, cx| ws.create_unsaved_in(SHELL, document, cx));
        let window = cx.add_window(|_, _| Empty);
        let dialog = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| KanjiTimerDialog::new(SHELL, window, cx))
            })
            .expect("window");
        let model = dialog.read_with(cx, |dialog, _| dialog.model.clone());
        assert!(model.update(cx, |model, _| model.controller.accept_line()));

        let mut take_other_style = |answer: &str| {
            dialog.update(cx, |dialog, cx| dialog.set_styles("Romaji", "Other", cx));
            let question =
                dialog.read_with(cx, |dialog, cx| dialog.messages.read(cx).box_view().clone());
            assert!(question.update(cx, |question, cx| question.choose(answer, cx)));
            cx.run_until_parked();
            let timer = model.read_with(cx, |model, _| {
                let controller = &model.controller;
                (controller.kanji_style().to_owned(), controller.pending())
            });
            let kanji = workspace.read_with(cx, |ws, cx| {
                let session = ws.session(id, cx).expect("open");
                let line = session.document().lines().nth(1).expect("kanji line");
                String::from_utf8_lossy(&line.text).into_owned()
            });
            (timer, kanji)
        };
        assert_eq!(
            take_other_style("cancel"),
            (("Kanji".to_owned(), 1), "\u{98a8}".to_owned())
        );
        assert_eq!(
            take_other_style("apply"),
            (("Other".to_owned(), 0), "{\\k100}\u{98a8}".to_owned())
        );
    }
}
