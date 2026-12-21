use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Entity,
    FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    canvas, div, point, prelude::FluentBuilder as _, px, size,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{
    SettingValue, WindowId, catalogue_description, catalogue_label, catalogue_section_title, ids,
};
use hikari_shell::controls::{
    CheckBox, ComboPopupList, ControlColours, FieldLook, field_frame, over, paint_chevron, rgba,
};
use hikari_shell::{
    CommandRegistry, I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _,
    SettingsEntity, SettingsHandle, SettingsPageId, SettingsPageMeta, SettingsPageRegistration,
    SettingsPageRegistry, SettingsPageState, SettingsSectionMeta, SpellingProjectChoices,
    SpellingProjectChoicesSource, project_overrides,
};
use serde_json::json;

use crate::controller::{SpellingServiceEntity, dictionary_display_name};
use crate::grammar::{GrammarDialect, GrammarGroupInfo, GrammarServiceEntity};

pub const SPELLING_SETTINGS_PAGE_ID: &str = "spelling";
pub const HARPER_VERSION: &str = "3.1.0";

/// Third-party credits entries contributed by the spelling and grammar subsystem.
pub fn credits_entries() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "Hunspell",
            "MPL 1.1 / GPL 2.0 / LGPL 2.1",
            "https://hunspell.github.io/",
        ),
        (
            "Harper",
            "Apache License 2.0",
            "https://writewithharper.com/",
        ),
    ]
}

/// Staged grammar dialect control for the Getting Started dialog (writes `grammar.language` only on Finish).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GettingStartedGrammarControl {
    staged_dialect: GrammarDialect,
}

impl GettingStartedGrammarControl {
    pub fn new(initial: GrammarDialect) -> Self {
        Self {
            staged_dialect: initial,
        }
    }

    pub const fn option_count(&self) -> usize {
        5
    }

    pub fn current_index(&self) -> usize {
        self.staged_dialect.as_setting() as usize
    }

    pub fn select_index(&mut self, index: usize) {
        self.staged_dialect = GrammarDialect::from_setting(index as i64);
    }

    pub fn staged_dialect(&self) -> GrammarDialect {
        self.staged_dialect
    }

    /// Commits the staged dialect into [`SettingsEntity`] when the user finishes Getting Started.
    pub fn finish(&self, settings: &Entity<SettingsEntity>, cx: &mut App) {
        let value = self.staged_dialect.as_setting();
        let _ = settings.update(cx, |s, cx| s.set(ids::GRAMMAR_LANGUAGE, value, cx));
    }
}

/// L3 GPUI view for the "Spelling and grammar" settings page.
pub struct SpellingSettingsPageView {
    i18n: Entity<I18nEntity>,
    settings: Entity<SettingsEntity>,
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    _state: Entity<SettingsPageState>,
    _i18n_sub: Option<Subscription>,
    open_combo: Option<&'static str>,
    combo_anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
}

impl SpellingSettingsPageView {
    pub fn new(
        i18n: Entity<I18nEntity>,
        settings: Entity<SettingsEntity>,
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
        state: Entity<SettingsPageState>,
    ) -> Self {
        Self {
            i18n,
            settings,
            spelling,
            grammar,
            _state: state,
            _i18n_sub: None,
            open_combo: None,
            combo_anchors: Rc::default(),
        }
    }

    pub fn dialect_option_count(&self) -> usize {
        5
    }

    pub fn dialect_index(&self, cx: &App) -> usize {
        self.grammar.read(cx).dialect().as_setting() as usize
    }

    pub fn groups_enabled(&self, cx: &App) -> bool {
        self.grammar.read(cx).grammar_on()
    }

    pub fn groups(&self, cx: &App) -> Vec<GrammarGroupInfo> {
        let i18n = self.i18n.read(cx).runtime();
        self.grammar.read(cx).groups(i18n)
    }

    pub fn licence_notice(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx).runtime();
        format_harper_licence_notice(i18n)
    }

    pub fn set_dialect_index(&self, index: usize, cx: &mut App) {
        let _ = self
            .settings
            .update(cx, |s, cx| s.set(ids::GRAMMAR_LANGUAGE, index as i64, cx));
    }

    pub fn spelling_checked(&self, cx: &App) -> bool {
        self.spelling.read(cx).spelling_on()
    }
}

pub fn format_harper_licence_notice(i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", HARPER_VERSION);
    args.set("arg2", i18n.get("options-licence-notice").into_owned());
    i18n.format("options-harper-by-automattic-apache-license", &args)
}

const LABEL_LINE: f32 = 16.0;
const NOTE_LINE: f32 = 15.0;
const COMBO_WIDTH: f32 = 260.0;
const GRAMMAR_CHOICES: [&str; 5] = [
    "options-off",
    "options-english-us",
    "options-english-uk",
    "options-english-canada",
    "options-english-australia",
];

impl SpellingSettingsPageView {
    fn put(&self, id: &'static str, value: impl Into<SettingValue>, cx: &mut App) {
        let value = value.into();
        let _ = self.settings.update(cx, |s, cx| s.set(id, value, cx));
    }

    fn section(index: usize, title: String, body: Vec<AnyElement>, cx: &App) -> gpui::Div {
        let c = ControlColours::active(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(index > 0, |el| {
                el.mt(px(12.0))
                    .child(div().h(px(1.0)).my(px(6.0)).bg(rgba(c.line)))
            })
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(LABEL_LINE))
                    .child(title),
            )
            .child(div().flex().flex_col().gap(px(8.0)).children(body))
    }

    fn note(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
        div()
            .text_size(px(12.0))
            .line_height(px(NOTE_LINE))
            .text_color(rgba(ControlColours::active(cx).muted))
            .child(text.into())
    }

    fn set_in_project(&self, id: &'static str, cx: &App) -> Option<AnyElement> {
        if !project_overrides(WindowId(0), cx).contains(&id) {
            return None;
        }
        Some(
            div()
                .id(SharedString::from(format!("yours-elsewhere-{id}")))
                .text_size(px(12.0))
                .line_height(px(NOTE_LINE))
                .text_color(rgba(ControlColours::active(cx).muted))
                .underline()
                .cursor_pointer()
                .child(
                    self.i18n
                        .read(cx)
                        .get("project-set-in-this-project")
                        .into_owned(),
                )
                .on_click(move |_, _, cx| {
                    let link =
                        json!({ "link": format!("hikarisub://settings/{id}?scope=project") });
                    let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, None, cx);
                })
                .into_any_element(),
        )
    }

    fn setting_check(&self, id: &'static str, label: String, cx: &mut Context<Self>) -> AnyElement {
        let on = self.settings.read(cx).boolean(id, WindowId::YOURS);
        let view = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .child(
                CheckBox::new(id, label)
                    .checked(on)
                    .on_toggle(move |checked, _, cx| {
                        let _ = view.update(cx, |this, cx| this.put(id, checked, cx));
                    }),
            )
            .children(self.set_in_project(id, cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn choice_row(
        &self,
        id: &'static str,
        label: String,
        note: String,
        items: Vec<SharedString>,
        current: Option<usize>,
        shown: SharedString,
        enabled: bool,
        on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = enabled && self.open_combo == Some(id);
        let mut control = div()
            .relative()
            .w(px(COMBO_WIDTH))
            .child(self.choice_face(id, shown, open, enabled, cx));
        let anchor = self.combo_anchors.borrow().get(id).copied();
        if open && let Some(anchor) = anchor {
            let pick = cx.entity().downgrade();
            let dismiss = cx.entity().downgrade();
            control = control.child(
                ComboPopupList::new(
                    SharedString::from(format!("{id}-popup")),
                    anchor,
                    items,
                    current,
                )
                .on_select(move |index, _, cx| {
                    let _ = pick.update(cx, |this, cx| {
                        this.open_combo = None;
                        on_pick(this, index, cx);
                        cx.notify();
                    });
                })
                .on_dismiss(move |_, cx| {
                    let _ = dismiss.update(cx, |this, cx| {
                        this.open_combo = None;
                        cx.notify();
                    });
                }),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(div().line_height(px(LABEL_LINE)).child(label))
            .when(!note.is_empty(), |el| el.child(Self::note(note, cx)))
            .children(self.set_in_project(id, cx))
            .child(div().mt(px(4.0)).child(control))
            .into_any_element()
    }

    fn choice_face(
        &self,
        id: &'static str,
        shown: SharedString,
        open: bool,
        enabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let anchors = self.combo_anchors.clone();
        let chevron = rgba(if enabled { c.muted } else { c.disabled });
        let look = FieldLook {
            disabled: !enabled,
            editing: open,
            hover_fill: Some(over(c.hover, Some(c.raised))),
            ..FieldLook::default()
        };
        let down = over(c.pressed, Some(c.raised));
        field_frame(look, &c)
            .id(id)
            .bg(rgba(c.raised))
            .pl(px(8.0))
            .pr(px(26.0))
            .text_color(rgba(if enabled { c.text } else { c.disabled }))
            .when(enabled, |face| {
                face.active(move |s| s.bg(rgba(down))).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.open_combo = if this.open_combo == Some(id) {
                            None
                        } else {
                            Some(id)
                        };
                        cx.notify();
                    }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(shown),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        anchors.borrow_mut().insert(id, bounds);
                    },
                    move |bounds, _, window, _| {
                        let at = Bounds::new(
                            point(
                                bounds.origin.x + bounds.size.width - px(18.0),
                                bounds.origin.y + (bounds.size.height - px(5.0)) / 2.0,
                            ),
                            size(px(10.0), px(5.0)),
                        );
                        paint_chevron(window, at, false, chevron);
                    },
                )
                .absolute()
                .top(px(-1.0))
                .bottom(px(-1.0))
                .left(px(-1.0))
                .right(px(-1.0)),
            )
    }

    fn render_group(
        &self,
        group: GrammarGroupInfo,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let on = self
            .settings
            .read(cx)
            .boolean(group.setting_id, WindowId::YOURS);
        let mut args = FluentArgs::new();
        args.set("count", group.rule_count as i64);
        let rules = self.i18n.read(cx).runtime().format("options-rules", &args);
        let setting = group.setting_id;
        let set_in_project = self.set_in_project(setting, cx);
        let view = cx.entity().downgrade();
        let texts = div()
            .id(SharedString::from(format!("{setting}-text")))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgba(if enabled { c.text } else { c.muted }))
                            .child(group.title),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgba(c.muted))
                            .child(rules),
                    ),
            )
            .child(div().text_color(rgba(c.muted)).child(group.description))
            .when(enabled, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| this.put(setting, !on, cx)))
            });
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .child(
                CheckBox::new(setting, "")
                    .checked(on)
                    .disabled(!enabled)
                    .on_toggle(move |checked, _, cx| {
                        let _ = view.update(cx, |this, cx| this.put(setting, checked, cx));
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .min_w_0()
                    .child(texts)
                    .children(set_in_project),
            )
            .into_any_element()
    }
}

impl Render for SpellingSettingsPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = self.i18n.read(cx).direction();
        let (spelling_on, language, grammar_index) = {
            let s = self.settings.read(cx);
            (
                s.boolean(ids::EDITOR_SPELLCHECKER, WindowId::YOURS),
                s.text(ids::EDITOR_DICTIONARY_LANGUAGE, WindowId::YOURS),
                s.integer(ids::GRAMMAR_LANGUAGE, WindowId::YOURS)
                    .clamp(0, 4) as usize,
            )
        };
        let grammar_on = grammar_index > 0;
        let symbols = self.spelling.read(cx).available_languages();
        let (tr_label, tr_note, sections, dictionary_items, grammar_items, texts) = {
            let i18n = self.i18n.read(cx).runtime();
            let tr = |id: &'static str| i18n.get(id);
            let label = |id: &'static str| catalogue_label(id, &tr);
            let note = |id: &'static str| catalogue_description(id, &tr);
            let tr_label = [
                label(ids::EDITOR_SPELLCHECKER),
                label(ids::EDITOR_DICTIONARY_LANGUAGE),
                label(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK),
                label(ids::GRAMMAR_LANGUAGE),
            ];
            let tr_note = [
                note(ids::EDITOR_DICTIONARY_LANGUAGE),
                note(ids::GRAMMAR_LANGUAGE),
            ];
            let sections = [
                "spelling.spelling",
                "spelling.grammar",
                "spelling.ruleGroups",
            ]
            .map(|id| catalogue_section_title(id, &tr));
            let dictionary_items: Vec<SharedString> = symbols
                .iter()
                .map(|s| dictionary_display_name(s, i18n).into())
                .collect();
            let grammar_items: Vec<SharedString> = GRAMMAR_CHOICES
                .iter()
                .map(|id| SharedString::from(i18n.get(id).into_owned()))
                .collect();
            let texts = [
                i18n.get("options-none-chosen").into_owned(),
                i18n.get("options-no-dictionaries-found").into_owned(),
                i18n.get("options-while-spelling-is-checked-harper")
                    .into_owned(),
                i18n.get("options-choose-an-english-above-to").into_owned(),
                format_harper_licence_notice(i18n),
            ];
            (
                tr_label,
                tr_note,
                sections,
                dictionary_items,
                grammar_items,
                texts,
            )
        };
        let [
            check_label,
            language_label,
            double_click_label,
            grammar_label,
        ] = tr_label;
        let [language_note, grammar_note] = tr_note;
        let [spelling_title, grammar_title, groups_title] = sections;
        let [
            none_chosen,
            no_dictionaries,
            harper_note,
            choose_english,
            licence,
        ] = texts;

        let current_dictionary = symbols.iter().position(|s| *s == language);
        let shown_dictionary: SharedString = match current_dictionary {
            Some(i) => dictionary_items[i].clone(),
            None if !symbols.is_empty() => none_chosen.into(),
            None => no_dictionaries.into(),
        };
        let has_dictionaries = !symbols.is_empty();

        let spelling_rows = vec![
            self.setting_check(ids::EDITOR_SPELLCHECKER, check_label, cx),
            self.choice_row(
                ids::EDITOR_DICTIONARY_LANGUAGE,
                language_label,
                language_note,
                dictionary_items,
                current_dictionary,
                shown_dictionary,
                has_dictionaries,
                move |this, index, cx| {
                    if let Some(symbol) = symbols.get(index).cloned() {
                        this.put(ids::EDITOR_DICTIONARY_LANGUAGE, symbol, cx);
                    }
                },
                cx,
            ),
            self.setting_check(
                ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK,
                double_click_label,
                cx,
            ),
        ];
        let shown_grammar = grammar_items[grammar_index].clone();
        let mut grammar_rows = vec![self.choice_row(
            ids::GRAMMAR_LANGUAGE,
            grammar_label,
            grammar_note,
            grammar_items,
            Some(grammar_index),
            shown_grammar,
            true,
            |this, index, cx| this.put(ids::GRAMMAR_LANGUAGE, index as i64, cx),
            cx,
        )];
        if grammar_on && spelling_on {
            grammar_rows.push(Self::note(harper_note, cx).into_any_element());
        }

        let groups = {
            let i18n = self.i18n.read(cx).runtime();
            self.grammar.read(cx).groups(i18n)
        };
        let mut grid = div().flex().flex_col().gap(px(8.0)).ml(px(24.0));
        let mut pending = groups.into_iter().peekable();
        while pending.peek().is_some() {
            let mut row = div().flex().flex_row().gap(px(24.0)).w_full();
            for _ in 0..2 {
                match pending.next() {
                    Some(group) => row = row.child(self.render_group(group, grammar_on, cx)),
                    None => row = row.child(div().flex_1()),
                }
            }
            grid = grid.child(row);
        }
        let mut group_rows = Vec::new();
        if !grammar_on {
            group_rows.push(
                Self::note(choose_english, cx)
                    .mt(px(-4.0))
                    .into_any_element(),
            );
        }
        group_rows.push(grid.into_any_element());
        group_rows.push(
            Self::note(licence, cx)
                .id("settings-grammar-licence")
                .into_any_element(),
        );

        div()
            .id("settings-page-spelling")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_align_for(dir)
            .child(Self::section(0, spelling_title, spelling_rows, cx))
            .child(Self::section(1, grammar_title, grammar_rows, cx))
            .child(Self::section(2, groups_title, group_rows, cx))
    }
}

/// Settings page registration contributing the `"spelling"` page to [`SettingsPageRegistry`].
pub struct SpellingSettingsPageRegistration {
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
}

impl SpellingSettingsPageRegistration {
    pub fn new(
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
    ) -> Self {
        Self { spelling, grammar }
    }
}

impl SettingsPageRegistration for SpellingSettingsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(SPELLING_SETTINGS_PAGE_ID),
            title_ftl: Cow::Borrowed("options-spelling-and-grammar"),
            icon: Some(Cow::Borrowed("spellchecker")),
            order: 30,
            supports_project_tab: true,
            sections: vec![
                SettingsSectionMeta {
                    id: Cow::Borrowed("spelling"),
                    title_ftl: Cow::Borrowed("options-spelling"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: true,
                    setting_ids: vec![
                        Cow::Borrowed(ids::EDITOR_SPELLCHECKER),
                        Cow::Borrowed(ids::EDITOR_DICTIONARY_LANGUAGE),
                        Cow::Borrowed(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("grammar"),
                    title_ftl: Cow::Borrowed("options-grammar"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: true,
                    setting_ids: vec![Cow::Borrowed(ids::GRAMMAR_LANGUAGE)],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ruleGroups"),
                    title_ftl: Cow::Borrowed("options-rule-groups"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: true,
                    setting_ids: vec![
                        Cow::Borrowed(ids::GRAMMAR_GROUP_PROPER_NOUNS),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_INITIALISMS),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_CLOSED_COMPOUNDS),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_PHRASE_CORRECTIONS),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_CAPITALIZATION_AND_CASE),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_PUNCTUATION_AND_SPACING),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_NUMBERS_AND_UNITS),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_PRONOUNS_AND_POSSESSION),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_COMPOUNDS_AND_HYPHENATION),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_SPELLING_AND_ORTHOGRAPHY),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_STYLE_AND_REDUNDANCY),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_GRAMMAR_AND_AGREEMENT),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_WORD_CHOICE_AND_USAGE),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_REGIONALISMS_AND_DIALECT),
                        Cow::Borrowed(ids::GRAMMAR_GROUP_MISCELLANEOUS),
                    ],
                },
            ],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let spelling = self.spelling.clone();
        let grammar = self.grammar.clone();
        cx.new(|_| SpellingSettingsPageView::new(i18n, settings, spelling, grammar, state))
            .into()
    }
}

pub fn register_spelling_settings_page(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    if !cx.has_global::<SettingsPageRegistry>() {
        cx.set_global(SettingsPageRegistry::new());
    }
    let choices = SpellingProjectChoicesSource(Rc::new({
        let (spelling, grammar) = (spelling.clone(), grammar.clone());
        move |cx: &App| {
            let bundled;
            let i18n = match cx.try_global::<I18nHandle>() {
                Some(handle) => handle.0.read(cx).runtime(),
                None => {
                    bundled = I18n::bundled();
                    &bundled
                }
            };
            SpellingProjectChoices {
                dictionaries: spelling.read(cx).dictionary_choices(i18n),
                grammar_groups: grammar
                    .read(cx)
                    .groups(i18n)
                    .into_iter()
                    .map(|group| (group.setting_id, group.title))
                    .collect(),
            }
        }
    }));
    cx.set_global(choices);
    cx.update_global::<SettingsPageRegistry, _>(|reg, _| {
        reg.register(SpellingSettingsPageRegistration::new(spelling, grammar));
    });
}
