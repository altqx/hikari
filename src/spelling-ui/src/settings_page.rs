use std::borrow::Cow;

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _, SettingsEntity, SettingsHandle,
    SettingsPageId, SettingsPageMeta, SettingsPageRegistration, SettingsPageRegistry,
    SettingsPageState, SettingsSectionMeta, active_theme, colour_to_rgba, panel_padding_px,
};

use crate::controller::SpellingServiceEntity;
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

impl Render for SpellingSettingsPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dir = self.i18n.read(cx).direction();
        let i18n = self.i18n.read(cx).runtime();
        let spelling_heading = SharedString::from(i18n.get("options-spelling").into_owned());
        let check_spelling_lbl =
            SharedString::from(i18n.get("options-check-spelling").into_owned());
        let grammar_heading = SharedString::from(i18n.get("options-grammar").into_owned());
        let licence = SharedString::from(format_harper_licence_notice(i18n));
        let groups = self.grammar.read(cx).groups(i18n);
        let _ = self
            .settings
            .read(cx)
            .boolean(ids::EDITOR_SPELLCHECKER, WindowId(0));

        let mut list = div()
            .id("settings-grammar-groups")
            .flex()
            .flex_col()
            .gap(px(4.0));
        for group in groups {
            let label = SharedString::from(group.title);
            list = list.child(div().child(label));
        }

        div()
            .id("settings-page-spelling")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(div().child(spelling_heading))
            .child(div().child(check_spelling_lbl))
            .child(div().child(grammar_heading))
            .child(list)
            .child(div().id("settings-grammar-licence").child(licence))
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
            icon: Some(Cow::Borrowed("spellcheck")),
            order: 30,
            supports_project_tab: true,
            sections: vec![
                SettingsSectionMeta {
                    id: Cow::Borrowed("spelling"),
                    title_ftl: Cow::Borrowed("options-spelling"),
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
                    keywords_ftl: None,
                    project: true,
                    setting_ids: vec![
                        Cow::Borrowed(ids::GRAMMAR_LANGUAGE),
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
    cx.update_global::<SettingsPageRegistry, _>(|reg, _| {
        reg.register(SpellingSettingsPageRegistration::new(spelling, grammar));
    });
}
