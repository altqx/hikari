use std::borrow::Cow;

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{Input, InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelState};
use hikari_grammar::project;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::ids;
use hikari_shell::{
    ButtonRole, CommandRegistry, EmptyStateView, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, PanelRegistrationStore,
    SharedSessionHandle, active_theme, colour_to_rgba, combo_face, combo_popup, control_colours,
    field_frame, panel_padding_px, push_button, themed_icon,
};
use hikari_spelling::WordTier;
use serde_json::json;

use crate::controller::{
    SPELL_CHECK_COMMAND_ID, SpellingServiceEntity, SpellingUiEvent, SpellingWalkViewState, WalkOp,
};
use crate::grammar::{GrammarServiceEntity, GrammarUiEvent, GrammarWalkViewState};

pub const SPELLCHECKER_PANEL_NAME: &str = "spellchecker";

/// Active tab inside the Spellchecker dock panel (`Spelling` or `Grammar`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CheckPanelMode {
    #[default]
    Spelling,
    Grammar,
}

/// View model for the "Words added to dictionary" management dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddedWordsDialogState {
    pub open: bool,
    pub filter: String,
    pub words: Vec<String>,
    pub selected: Vec<String>,
}

impl AddedWordsDialogState {
    pub fn open_with_words(&mut self, words: Vec<String>) {
        self.open = true;
        self.filter.clear();
        self.words = words;
        self.selected.clear();
    }

    pub fn filtered_words(&self) -> Vec<&str> {
        let query = self.filter.trim().to_lowercase();
        self.words
            .iter()
            .filter(|w| query.is_empty() || w.to_lowercase().contains(&query))
            .map(String::as_str)
            .collect()
    }

    pub fn empty_label(&self, i18n: &I18n) -> String {
        if self.words.is_empty() {
            i18n.get("spelling-no-words-added").into_owned()
        } else {
            i18n.get("spelling-no-matching-words").into_owned()
        }
    }

    pub fn remove_button_label(&self, i18n: &I18n) -> String {
        if self.selected.is_empty() {
            i18n.get("spelling-remove").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", self.selected.len() as i64);
            i18n.format("spelling-remove-word-s", &args)
        }
    }
}

/// L3 GPUI Spellchecker & Grammar dock panel view.
pub struct SpellCheckerPanel {
    i18n: Entity<I18nEntity>,
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    mode: CheckPanelMode,
    active_doc_id: u64,
    replacement_text: String,
    selected_suggestion: Option<usize>,
    added_words_dialog: AddedWordsDialogState,
    focus_handle: FocusHandle,
    checking: bool,
    walk: Option<SpellingWalkViewState>,
    context: (String, String),
    replacement: Option<Entity<InputState>>,
    language_open: bool,
    pending_replacement: Option<String>,
    _subs: Vec<Subscription>,
}

impl SpellCheckerPanel {
    pub fn new(
        i18n: Entity<I18nEntity>,
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe(&spelling, |_, _, _: &SpellingUiEvent, cx| cx.notify()),
            cx.subscribe(&grammar, |_, _, _: &GrammarUiEvent, cx| cx.notify()),
        ];
        Self {
            i18n,
            spelling,
            grammar,
            mode: CheckPanelMode::Spelling,
            active_doc_id: 0,
            replacement_text: String::new(),
            selected_suggestion: None,
            added_words_dialog: AddedWordsDialogState::default(),
            focus_handle: cx.focus_handle(),
            checking: false,
            walk: None,
            context: (String::new(), String::new()),
            replacement: None,
            language_open: false,
            pending_replacement: None,
            _subs: subs,
        }
    }

    pub fn mode(&self) -> CheckPanelMode {
        self.mode
    }

    /// Switches between Spelling and Grammar modes; switching back to Spelling clears any active grammar walk.
    pub fn set_mode(&mut self, mode: CheckPanelMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == CheckPanelMode::Spelling {
            self.grammar.update(cx, |g, cx| g.clear_walk(cx));
        }
        cx.notify();
    }

    pub fn set_active_doc_id(&mut self, doc_id: u64, cx: &mut Context<Self>) {
        self.active_doc_id = doc_id;
        cx.notify();
    }

    pub fn sync_replacement_from_walk(&mut self, walk: &SpellingWalkViewState) {
        if let Some(cur) = &walk.current {
            if let Some(first) = cur.suggestions.first() {
                self.replacement_text = first.clone();
                self.selected_suggestion = Some(0);
            } else {
                self.replacement_text = cur.word.clone();
                self.selected_suggestion = None;
            }
        } else {
            self.replacement_text.clear();
            self.selected_suggestion = None;
        }
    }

    pub fn replacement_text(&self) -> &str {
        &self.replacement_text
    }

    pub fn set_replacement_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.replacement_text = text.into();
        cx.notify();
    }

    pub fn selected_suggestion(&self) -> Option<usize> {
        self.selected_suggestion
    }

    pub fn open_added_words(&mut self, cx: &mut Context<Self>) {
        let words = self.spelling.read(cx).added_words();
        self.added_words_dialog.open_with_words(words);
        cx.notify();
    }

    pub fn added_words_dialog(&self) -> &AddedWordsDialogState {
        &self.added_words_dialog
    }

    pub fn added_words_dialog_mut(&mut self) -> &mut AddedWordsDialogState {
        &mut self.added_words_dialog
    }

    pub fn show_replace_all(&self) -> bool {
        self.mode == CheckPanelMode::Spelling
    }

    pub fn show_grammar_ignore_rule(&self, state: &GrammarWalkViewState) -> bool {
        self.mode == CheckPanelMode::Grammar && state.found
    }

    pub fn show_grammar_cancel(&self, state: &GrammarWalkViewState) -> bool {
        self.mode == CheckPanelMode::Grammar && state.walking
    }
}

impl EventEmitter<PanelEvent> for SpellCheckerPanel {}

impl Focusable for SpellCheckerPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SpellCheckerPanel {
    fn panel_name(&self) -> &'static str {
        SPELLCHECKER_PANEL_NAME
    }

    fn dump(&self, _cx: &App) -> PanelState {
        PanelState::new(SPELLCHECKER_PANEL_NAME)
    }
}

impl Panel for SpellCheckerPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("spelling-spellchecker").into_owned())
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        Some(self.render_toolbar(window, cx))
    }
}

impl SpellCheckerPanel {
    pub fn is_checking(&self) -> bool {
        self.checking
    }

    /// Starts (or restarts) the spelling walk from the active line, as Qt's `start()` did.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.checking = true;
        self.run(WalkOp::Start, cx);
    }

    fn run(&mut self, op: WalkOp<'_>, cx: &mut Context<Self>) {
        let Some(shared) = cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let (doc, session) = {
            let shared = shared.read(cx);
            (shared.active_document(), shared.active_session())
        };
        let (Some(doc), Some(session)) = (doc, session) else {
            self.walk = Some(self.spelling.read(cx).walk_view_state(
                None,
                false,
                false,
                false,
                self.i18n.read(cx).runtime(),
            ));
            cx.notify();
            return;
        };
        let doc_id = doc.0;
        let (step, changed) = self.spelling.update(cx, |sp, sp_cx| {
            session.update(sp_cx, |entity, entity_cx| {
                entity.update_session(entity_cx, |s| sp.run_walk_op(doc_id, s, op))
            })
        });
        if changed {
            self.spelling
                .update(cx, |_, cx| cx.emit(SpellingUiEvent::SpellingChanged));
        }
        let step = step.unwrap_or_default();
        if step.unchanged {
            return;
        }
        let state = {
            let session = session.read(cx).session();
            self.spelling.read(cx).walk_view_state(
                Some(session),
                false,
                step.restarted,
                step.unchanged,
                self.i18n.read(cx).runtime(),
            )
        };
        self.context = state
            .current
            .as_ref()
            .and_then(|cur| {
                let doc = session.read(cx).session().document();
                let line = doc.line(cur.line)?;
                let raw = String::from_utf8_lossy(&line.text).into_owned();
                let before = raw.get(..cur.start).map(|t| project(t).text)?;
                let after = raw.get(cur.end..).map(|t| project(t).text)?;
                Some((before, after))
            })
            .unwrap_or_default();
        self.sync_replacement_from_walk(&state);
        self.pending_replacement = Some(self.replacement_text.clone());
        self.walk = Some(state);
        cx.notify();
    }

    fn replacement_value(&self, cx: &App) -> String {
        self.replacement
            .as_ref()
            .map(|r| r.read(cx).value().to_string())
            .unwrap_or_else(|| self.replacement_text.clone())
    }

    fn choose_language(&mut self, symbol: String, cx: &mut Context<Self>) {
        self.language_open = false;
        self.spelling
            .update(cx, |sp, cx| sp.set_dictionary_language(&symbol, cx));
        if self.checking {
            self.run(WalkOp::Start, cx);
        }
        cx.notify();
    }

    fn dictionary_label(&self, symbol: &str, cx: &App) -> String {
        let (lang, region) = symbol
            .split_once(['_', '-'])
            .map_or((symbol, ""), |(l, r)| (l, r));
        let language = hikari_i18n::native_name(lang)
            .map(str::to_owned)
            .unwrap_or_else(|| lang.to_owned());
        if region.is_empty() {
            return language;
        }
        let mut args = FluentArgs::new();
        args.set("arg1", language);
        args.set("arg2", region.to_owned());
        self.i18n
            .read(cx)
            .runtime()
            .format("spelling-text-57cffe9a", &args)
    }

    fn render_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = control_colours(cx);
        let i18n = self.i18n.read(cx).runtime();
        let labels = [
            i18n.get("spelling-spelling").into_owned(),
            i18n.get("spelling-grammar-e289ba5f").into_owned(),
        ];
        let status = self
            .walk
            .as_ref()
            .filter(|w| self.checking && w.current.is_some())
            .map(|w| w.status_line.clone())
            .unwrap_or_default();
        let mut seg = div()
            .flex()
            .flex_row()
            .h(px(24.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(c.control)
            .overflow_hidden();
        for (i, label) in labels.into_iter().enumerate() {
            let mode = if i == 0 {
                CheckPanelMode::Spelling
            } else {
                CheckPanelMode::Grammar
            };
            let on = self.mode == mode;
            seg = seg.child(
                div()
                    .id(("spell-mode", i))
                    .relative()
                    .flex()
                    .items_center()
                    .px(px(12.0))
                    .when(i > 0, |el| el.border_l_1().border_color(c.control))
                    .when(on, |el| {
                        el.bg(c.select).font_weight(FontWeight::SEMIBOLD).child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.0))
                                .bg(c.accent),
                        )
                    })
                    .when(!on, |el| el.cursor_pointer().hover(move |s| s.bg(c.hover)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
                    .child(label),
            );
        }
        let grammar_on = self.grammar.read(cx).grammar_on();
        let language = self.spelling.read(cx).dictionary_language().to_owned();
        let shown = self.dictionary_label(&language, cx);
        let symbols = self.spelling.read(cx).available_languages();
        let items: Vec<SharedString> = symbols
            .iter()
            .map(|s| self.dictionary_label(s, cx).into())
            .collect();
        let current = symbols.iter().position(|s| *s == language);
        let mut combo = div().relative().child(
            combo_face("spell-language", shown, 140.0, self.language_open, true, cx)
                .text_size(px(12.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.language_open = !this.language_open;
                    cx.notify();
                })),
        );
        if self.language_open {
            let pick = cx.entity().downgrade();
            let dismiss = cx.entity().downgrade();
            combo = combo.child(div().absolute().top_0().left_0().child(combo_popup(
                "spell-language-popup",
                items,
                current,
                140.0,
                Rc::new(move |index, _, cx| {
                    let symbol = symbols[index].clone();
                    let _ = pick.update(cx, |this, cx| this.choose_language(symbol, cx));
                }),
                Rc::new(move |_, cx| {
                    let _ = dismiss.update(cx, |this, cx| {
                        this.language_open = false;
                        cx.notify();
                    });
                }),
                cx,
            )));
        }
        let _ = window;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .when(grammar_on, |el| el.child(seg))
            .when(self.mode == CheckPanelMode::Spelling, |el| el.child(combo))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(c.muted)
                    .truncate()
                    .child(status),
            )
            .into_any_element()
    }

    fn render_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = control_colours(cx);
        let walk = self.walk.clone().unwrap_or_else(|| {
            self.spelling.read(cx).walk_view_state(
                None,
                false,
                false,
                false,
                self.i18n.read(cx).runtime(),
            )
        });
        let checking = self.checking;
        let finished = checking && walk.spelling_on && walk.has_dictionary;
        let heading = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .when(checking && walk.show_no_dictionary_mark, |el| {
                el.children(themed_icon(
                    "notice-warning",
                    16.0,
                    hikari_shell::colour_to_rgba(active_theme(cx).roles.danger()),
                    window,
                    cx,
                ))
            })
            .child(
                div()
                    .text_center()
                    .when(checking, |el| {
                        el.font_weight(FontWeight::SEMIBOLD).text_color(c.text)
                    })
                    .when(!checking, |el| el.text_color(c.muted))
                    .child(walk.empty_heading.clone()),
            );
        let detail = (finished && !walk.empty_detail.is_empty()).then(|| {
            div()
                .text_size(px(12.0))
                .text_color(c.muted)
                .text_center()
                .child(walk.empty_detail.clone())
        });
        let on = walk.spelling_on;
        let has_dictionary = walk.has_dictionary;
        let action = if finished {
            flat_button("spell-empty-action", walk.empty_action.clone(), cx)
        } else {
            push_button(
                "spell-empty-action",
                None,
                walk.empty_action.clone(),
                ButtonRole::Normal,
                true,
                window,
                cx,
            )
        }
        .on_click(cx.listener(move |this, _, window, cx| {
            if checking && !has_dictionary {
                open_setting(ids::EDITOR_DICTIONARY_LANGUAGE, window, cx);
            } else if checking && !on {
                open_setting(ids::EDITOR_SPELLCHECKER, window, cx);
            } else {
                this.start(cx);
            }
        }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .px(px(8.0))
            .child(heading)
            .children(detail)
            .child(action)
            .into_any_element()
    }

    fn render_found(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = control_colours(cx);
        let walk = self.walk.clone().unwrap_or_default();
        let Some(cur) = walk.current.clone() else {
            return div().into_any_element();
        };
        let replacement = match self.replacement.clone() {
            Some(r) => r,
            None => {
                let initial = self.replacement_text.clone();
                let r = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                let sub = cx.subscribe(&r, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        let text = this.replacement_value(cx);
                        this.run(WalkOp::Replace(&text), cx);
                    }
                });
                self._subs.push(sub);
                self.replacement = Some(r.clone());
                r
            }
        };
        if let Some(text) = self.pending_replacement.take() {
            replacement.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let focused = replacement.read(cx).focus_handle(cx).is_focused(window);
        let i18n = self.i18n.read(cx).runtime();
        let mut line_args = FluentArgs::new();
        line_args.set("arg1", walk.line_number as i64);
        let line_label = i18n.format("spelling-line-e9c0c363", &line_args);
        let replace_with = i18n.get("spelling-replace-with").into_owned();
        let no_suggestions = i18n.get("spelling-no-suggestions").into_owned();
        let labels = [
            i18n.get("spelling-replace").into_owned(),
            i18n.get("spelling-replace-all").into_owned(),
            i18n.get("spelling-ignore").into_owned(),
            i18n.get("spelling-ignore-all").into_owned(),
            i18n.get("spelling-add-to-dictionary-756732e4").into_owned(),
        ];
        let (before, after) = self.context.clone();
        let word_column = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .min_w(px(220.0))
            .w(px(330.0))
            .flex_shrink()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(cur.word.clone()),
                    )
                    .when(walk.line_number > 0, |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(c.muted)
                                .child(line_label),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .text_color(c.muted)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(before)
                    .child(div().text_color(c.text).child(cur.word.clone()))
                    .child(after),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(c.muted)
                            .child(replace_with),
                    )
                    .child(
                        field_frame(focused, true, cx)
                            .flex_1()
                            .px(px(6.0))
                            .child(Input::new(&replacement).appearance(false).h(px(22.0))),
                    ),
            );
        let mut list = div()
            .id("spell-suggestions")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll();
        if cur.suggestions.is_empty() {
            list = list.items_center().justify_center().child(
                div()
                    .text_size(px(12.0))
                    .text_color(c.muted)
                    .child(no_suggestions),
            );
        }
        for (i, suggestion) in cur.suggestions.iter().enumerate() {
            let on = self.selected_suggestion == Some(i);
            let text = suggestion.clone();
            let click_text = suggestion.clone();
            list = list.child(
                div()
                    .id(("spell-suggestion", i))
                    .relative()
                    .h(px(22.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(8.0))
                    .when(on, |el| {
                        el.bg(c.select).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.0))
                                .bg(c.accent),
                        )
                    })
                    .hover(move |s| s.bg(c.hover))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            this.selected_suggestion = Some(i);
                            this.replacement_text = click_text.clone();
                            if let Some(r) = this.replacement.clone() {
                                let t = click_text.clone();
                                r.update(cx, |state, cx| state.set_value(t, window, cx));
                            }
                            if event.click_count() >= 2 {
                                let t = click_text.clone();
                                this.run(WalkOp::Replace(&t), cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(text),
            );
        }
        let suggestions = div()
            .w(px(220.0))
            .min_w(px(160.0))
            .h_full()
            .p(px(1.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(c.line)
            .bg(c.field)
            .child(list);
        let [replace, replace_all, ignore, ignore_all, add] = labels;
        let action = |id: &'static str, label: String, role: ButtonRole, cx: &mut Context<Self>| {
            push_button(id, None, label, role, true, window, cx).flex_1()
        };
        let actions = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(260.0))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        action("spell-replace", replace, ButtonRole::Primary, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let text = this.replacement_value(cx);
                                this.run(WalkOp::Replace(&text), cx);
                            }),
                        ),
                    )
                    .child(
                        action("spell-replace-all", replace_all, ButtonRole::Normal, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                let text = this.replacement_value(cx);
                                this.run(WalkOp::ReplaceAll(&text), cx);
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        action("spell-ignore", ignore, ButtonRole::Normal, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.run(WalkOp::Ignore, cx))),
                    )
                    .child(
                        action("spell-ignore-all", ignore_all, ButtonRole::Normal, cx).on_click(
                            cx.listener(|this, _, _, cx| this.run(WalkOp::IgnoreAll, cx)),
                        ),
                    ),
            )
            .child(
                push_button(
                    "spell-add-word",
                    Some("dictionary-add"),
                    add,
                    ButtonRole::Normal,
                    true,
                    window,
                    cx,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.run(WalkOp::AddWord(WordTier::Mine), cx)),
                ),
            );
        div()
            .size_full()
            .flex()
            .flex_row()
            .gap(px(24.0))
            .p(px(8.0))
            .child(word_column)
            .child(suggestions)
            .child(actions)
            .into_any_element()
    }
}

fn open_setting(setting: &str, window: &mut Window, cx: &mut App) {
    let link = json!({ "link": format!("hikarisub://settings/{setting}") });
    let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, Some(window), cx);
}

fn flat_button(id: &'static str, label: String, cx: &App) -> gpui::Stateful<gpui::Div> {
    let c = control_colours(cx);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .px(px(12.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.bg(c.hover))
        .active(move |s| s.bg(c.pressed))
        .child(label)
}

impl Render for SpellCheckerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = control_colours(cx);
        let dir = self.i18n.read(cx).direction();
        let found = self.checking
            && self.mode == CheckPanelMode::Spelling
            && self.walk.as_ref().is_some_and(|w| w.current.is_some());
        let body = match self.mode {
            CheckPanelMode::Spelling if found => self.render_found(window, cx),
            CheckPanelMode::Spelling => self.render_empty(window, cx),
            CheckPanelMode::Grammar => self.render_grammar(cx),
        };
        div()
            .id("spellchecker-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(c.panel)
            .text_color(c.text)
            .text_align_for(dir)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl SpellCheckerPanel {
    fn render_grammar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let i18n = self.i18n.read(cx).runtime();
        let state = self.grammar.read(cx).walk_state(self.active_doc_id, i18n);
        let heading = if !state.on {
            i18n.get("spelling-grammar-check-is-off").into_owned()
        } else if state.cancelled {
            i18n.get("spelling-grammar-check-cancelled").into_owned()
        } else if state.done {
            i18n.get("spelling-no-more-grammar-findings").into_owned()
        } else {
            i18n.get("spelling-checks-the-grammar-of-the").into_owned()
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(control_colours(cx).muted)
            .child(heading)
            .into_any_element()
    }
}

/// Registration adapter inserting [`SpellCheckerPanel`] into `hikari-shell` / `hikari-dock`.
pub struct SpellCheckerPanelRegistration {
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
}

impl SpellCheckerPanelRegistration {
    pub fn new(
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
    ) -> Self {
        Self { spelling, grammar }
    }
}

impl PanelRegistration for SpellCheckerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(SPELLCHECKER_PANEL_NAME, "spelling-spellchecker");
        desc.icon = Some(Cow::Borrowed("spellcheck"));
        desc.preferred_placement = DockPlacement::Right;
        desc.minimum_body_hint = size(px(300.0), px(220.0));
        desc.toggle_command = Some(Cow::Borrowed(SPELL_CHECK_COMMAND_ID));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let i18n_entity = i18n.clone();
        let spelling = self.spelling.clone();
        let grammar = self.grammar.clone();
        let view = cx.new(|cx| SpellCheckerPanel::new(i18n_entity, spelling, grammar, cx));
        let start = cx
            .try_global::<OpenSpellchecker>()
            .is_some_and(|open| open.start_pending);
        cx.set_global(OpenSpellchecker {
            panel: view.downgrade(),
            start_pending: false,
        });
        if start {
            view.update(cx, |panel, cx| panel.start(cx));
        }
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        DockPanelEntry::new(meta, view)
    }
}

#[derive(Default)]
struct OpenSpellchecker {
    panel: WeakEntity<SpellCheckerPanel>,
    start_pending: bool,
}

impl Global for OpenSpellchecker {}

/// Shows the Spellchecker panel and starts checking from the active line (`GLOBAL_OPEN_SPELLCHECKER`).
pub fn open_spellchecker(cx: &mut App) {
    hikari_shell::show_panel(SPELLCHECKER_PANEL_NAME, cx);
    let panel = cx
        .try_global::<OpenSpellchecker>()
        .and_then(|open| open.panel.upgrade());
    match panel {
        Some(panel) => panel.update(cx, |panel, cx| panel.start(cx)),
        None => cx.default_global::<OpenSpellchecker>().start_pending = true,
    }
}

pub fn register_spellchecker_panel(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    if !cx.has_global::<PanelRegistrationStore>() {
        cx.set_global(PanelRegistrationStore::new());
    }
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        store.register(SpellCheckerPanelRegistration::new(spelling, grammar));
    });
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(SPELL_CHECK_COMMAND_ID, |_, _, cx| {
                open_spellchecker(cx);
                Ok(json!({ "panel": SPELLCHECKER_PANEL_NAME }))
            });
        });
    }
}

pub fn build_spellchecker_panel_for_test(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) -> Entity<SpellCheckerPanel> {
    let i18n = cx.global::<I18nHandle>().0.clone();
    cx.new(|cx| SpellCheckerPanel::new(i18n, spelling, grammar, cx))
}
