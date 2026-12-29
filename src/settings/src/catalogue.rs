use crate::schema::find_setting;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// Static metadata for a Settings sidebar page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CataloguePage {
    pub id: &'static str,
    pub name_ftl: &'static str,
    pub icon: &'static str,
}

/// Static metadata for a Settings section (`"<page>.<section>"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueSection {
    pub id: &'static str,
    pub title_ftl: &'static str,
    pub keywords_ftl: Option<&'static str>,
}

/// Static metadata for one catalogued setting row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueRow {
    pub setting: &'static str,
    pub section: &'static str,
    pub label_ftl: &'static str,
    pub description_ftl: Option<&'static str>,
}

/// Dynamic setting row contributed by an installed plugin for catalogue search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginCatalogueRow {
    pub setting: String,
    pub plugin: String,
    pub plugin_name: String,
    pub label: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub projectable: bool,
}

/// Resolved section summary returned by [`catalogue_pages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCatalogueSection {
    pub id: &'static str,
    pub title: String,
    pub project: bool,
    pub yours: bool,
}

/// Resolved page summary returned by [`catalogue_pages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCataloguePage {
    pub id: &'static str,
    pub name: String,
    pub icon: &'static str,
    pub sections: Vec<ResolvedCatalogueSection>,
}

/// Matches and per-section / per-page counts returned by [`search_catalogue`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogueSearchResult {
    pub settings: BTreeSet<String>,
    pub sections: BTreeMap<String, usize>,
    pub pages: BTreeMap<String, usize>,
    pub count: usize,
    pub modified: bool,
    pub plugin: String,
}

const PLUGINS_WORD_FTL: &str = "options-plugins-1aed34a5";
const PROJECT_SECTIONS: &[&str] = &["spelling.ruleGroups", "ai.keys"];
const PROJECT_ONLY_SECTIONS: &[&str] = &["ai.keys"];

pub const CATALOGUE_PAGES: &[CataloguePage] = &[
    CataloguePage {
        id: "general",
        name_ftl: "options-general",
        icon: "settings",
    },
    CataloguePage {
        id: "appearance",
        name_ftl: "options-appearance",
        icon: "appearance",
    },
    CataloguePage {
        id: "lineEditor",
        name_ftl: "options-line-editor",
        icon: "editor",
    },
    CataloguePage {
        id: "editing",
        name_ftl: "options-editing",
        icon: "cycle-values",
    },
    CataloguePage {
        id: "spelling",
        name_ftl: "options-spelling-and-grammar",
        icon: "spellchecker",
    },
    CataloguePage {
        id: "grid",
        name_ftl: "options-grid",
        icon: "settings-grid",
    },
    CataloguePage {
        id: "video",
        name_ftl: "options-video",
        icon: "settings-video",
    },
    CataloguePage {
        id: "audio",
        name_ftl: "options-audio",
        icon: "settings-audio",
    },
    CataloguePage {
        id: "conversion",
        name_ftl: "options-conversion",
        icon: "convert",
    },
    CataloguePage {
        id: "subtitleProperties",
        name_ftl: "options-script-properties",
        icon: "script-properties",
    },
    CataloguePage {
        id: "automation",
        name_ftl: "options-automation",
        icon: "automation",
    },
    CataloguePage {
        id: "sourceControl",
        name_ftl: "source-control-panel-title",
        icon: "source-control",
    },
    CataloguePage {
        id: "hotkeys",
        name_ftl: "options-shortcuts",
        icon: "hotkeys",
    },
    CataloguePage {
        id: "ai",
        name_ftl: "options-ai",
        icon: "ai-assistant",
    },
    CataloguePage {
        id: "updates",
        name_ftl: "options-updates-and-privacy",
        icon: "check-updates",
    },
];

pub const CATALOGUE_SECTIONS: &[CatalogueSection] = &[
    CatalogueSection {
        id: "general.language",
        title_ftl: "options-language",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.tabs",
        title_ftl: "options-tabs",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.saving",
        title_ftl: "options-saving-1f0e8abe",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.notices",
        title_ftl: "options-notices",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.folders",
        title_ftl: "options-folders",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.trustedFolders",
        title_ftl: "options-trusted-folders",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "general.legacy",
        title_ftl: "options-legacy",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.theme",
        title_ftl: "options-theme",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.accentColour",
        title_ftl: "options-accent-colour",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.icons",
        title_ftl: "options-icons",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.uiColours",
        title_ftl: "options-ui-colours",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.font",
        title_ftl: "options-font",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "appearance.window",
        title_ftl: "options-window",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "lineEditor.display",
        title_ftl: "options-display",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "lineEditor.editing",
        title_ftl: "options-editing",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "lineEditor.translationMode",
        title_ftl: "options-translation-mode",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "lineEditor.tagButtons",
        title_ftl: "options-tag-buttons",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "editing.cycleValues",
        title_ftl: "options-cycle-values",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "spelling.spelling",
        title_ftl: "options-spelling",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "spelling.grammar",
        title_ftl: "options-grammar",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "spelling.ruleGroups",
        title_ftl: "options-rule-groups",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.activeLine",
        title_ftl: "options-active-line",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.columns",
        title_ftl: "options-columns",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.display",
        title_ftl: "options-display",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.counting",
        title_ftl: "options-counting",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.splitting",
        title_ftl: "options-splitting",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "grid.newLines",
        title_ftl: "options-new-lines",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.fullscreen",
        title_ftl: "options-full-screen",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.playback",
        title_ftl: "options-playback",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.subtitlesOnVideo",
        title_ftl: "options-subtitles-on-video",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.decoding",
        title_ftl: "options-decoding",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.view",
        title_ftl: "options-view",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.visualTools",
        title_ftl: "options-visual-tools",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "video.scriptResolution",
        title_ftl: "options-script-resolution",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.output",
        title_ftl: "options-output",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.playback",
        title_ftl: "options-playback",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.display",
        title_ftl: "options-display",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.snapping",
        title_ftl: "options-snapping",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.karaoke",
        title_ftl: "options-karaoke",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "audio.cache",
        title_ftl: "options-cache",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "conversion.style",
        title_ftl: "options-style",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "conversion.timing",
        title_ftl: "options-timing",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "conversion.ass",
        title_ftl: "options-ass",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "conversion.export",
        title_ftl: "options-export",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "conversion.muxing",
        title_ftl: "options-muxing",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "subtitleProperties.credits",
        title_ftl: "script-properties-credits",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "subtitleProperties.files",
        title_ftl: "options-files-6cd32472",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "automation.debugging",
        title_ftl: "options-debugging",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "automation.scriptDialogs",
        title_ftl: "options-script-dialogs",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "automation.keptAnswersAndPresets",
        title_ftl: "options-kept-answers-and-presets",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "sourceControl.git",
        title_ftl: "source-control-options-git",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "sourceControl.fetching",
        title_ftl: "source-control-options-fetching",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "sourceControl.pullRequests",
        title_ftl: "source-control-pull-requests-title",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "sourceControl.grid",
        title_ftl: "source-control-options-grid",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.aiFeatures",
        title_ftl: "options-ai-features",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.providers",
        title_ftl: "options-providers",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.models",
        title_ftl: "options-models",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.webSearch",
        title_ftl: "options-web-search",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.externalAgents",
        title_ftl: "options-external-agents",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.mcp",
        title_ftl: "options-mcp",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.agent",
        title_ftl: "options-agent",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.skills",
        title_ftl: "options-skills",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.inlineActions",
        title_ftl: "options-inline-actions",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.aiComponents",
        title_ftl: "options-ai-components",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.privacy",
        title_ftl: "options-privacy",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "ai.keys",
        title_ftl: "options-keys",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "updates.checking",
        title_ftl: "options-checking-a0ed4786",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "updates.installing",
        title_ftl: "options-installing",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "updates.plugins",
        title_ftl: "options-plugins-1aed34a5",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "updates.privacy",
        title_ftl: "options-privacy",
        keywords_ftl: None,
    },
    CatalogueSection {
        id: "updates.discord",
        title_ftl: "options-discord",
        keywords_ftl: None,
    },
];

pub const CATALOGUE_ROWS: &[CatalogueRow] = &[
    CatalogueRow {
        setting: "program.language",
        section: "general.language",
        label_ftl: "options-interface-language",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "subtitles.openInNewTab",
        section: "general.tabs",
        label_ftl: "options-always-open-subtitles-in-a",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "program.tabTextMaxChars",
        section: "general.tabs",
        label_ftl: "options-tab-name-length",
        description_ftl: Some("options-number-of-tab-name-characters"),
    },
    CatalogueRow {
        setting: "documents.newFormat",
        section: "general.saving",
        label_ftl: "options-new-documents-save-as",
        description_ftl: Some("options-opened-file-keeps-its-format"),
    },
    CatalogueRow {
        setting: "documents.alsoWriteAss",
        section: "general.saving",
        label_ftl: "options-also-write-an-ass-file",
        description_ftl: Some("options-ass-is-written-beside-the-hss"),
    },
    CatalogueRow {
        setting: "documents.generatedLines",
        section: "general.saving",
        label_ftl: "options-generated-lines",
        description_ftl: Some("options-what-to-do-when-a-finished-ass"),
    },
    CatalogueRow {
        setting: "autosave.maxFiles",
        section: "general.saving",
        label_ftl: "options-autosave-files-kept",
        description_ftl: Some("options-number-of-autosaves-can-be"),
    },
    CatalogueRow {
        setting: "autosave.intervalSeconds",
        section: "general.saving",
        label_ftl: "options-autosave-every",
        description_ftl: Some("options-seconds-from-a-change-to"),
    },
    CatalogueRow {
        setting: "autosave.savedCopies",
        section: "general.saving",
        label_ftl: "options-backup-copies-kept",
        description_ftl: Some("options-earlier-saves-of-each-file"),
    },
    CatalogueRow {
        setting: "notices.toasts",
        section: "general.notices",
        label_ftl: "options-show-notices-as-toasts",
        description_ftl: Some("options-off-notices-go-to-the"),
    },
    CatalogueRow {
        setting: "fonts.externalDirectory",
        section: "general.folders",
        label_ftl: "options-fonts-folder",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "appearance.iconTheme",
        section: "appearance.icons",
        label_ftl: "options-icons",
        description_ftl: Some("options-replaces-hikarisub-s-interface-icons"),
    },
    CatalogueRow {
        setting: "editor.hideTags",
        section: "lineEditor.display",
        label_ftl: "options-hide-tags",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "editor.timesToFramesSwitch",
        section: "lineEditor.display",
        label_ftl: "options-show-video-frames-instead-of",
        description_ftl: Some("options-in-the-line-editor-and"),
    },
    CatalogueRow {
        setting: "editor.showAsItWas",
        section: "lineEditor.display",
        label_ftl: "options-show-the-line-as-it",
        description_ftl: Some("options-above-the-text-with-what"),
    },
    CatalogueRow {
        setting: "textEditor.fontSize",
        section: "lineEditor.display",
        label_ftl: "options-font-size",
        description_ftl: Some("options-set-to-0-to-match-the"),
    },
    CatalogueRow {
        setting: "editor.dontGoToNextLineOnTimesEdit",
        section: "lineEditor.editing",
        label_ftl: "options-stay-on-the-line-when",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "editor.allowNumpadHotkeys",
        section: "lineEditor.editing",
        label_ftl: "options-use-numpad-shortcuts-in-text",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "editor.softLineBreak",
        section: "lineEditor.editing",
        label_ftl: "options-shift-enter-inserts-a-soft",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.showOriginal",
        section: "lineEditor.translationMode",
        label_ftl: "options-show-the-original",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.hideOriginalOnVideo",
        section: "lineEditor.translationMode",
        label_ftl: "options-hide-the-original-on-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.autoMoveTagsFromOriginal",
        section: "lineEditor.translationMode",
        label_ftl: "translation-tags-from-original",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.sourceLanguage",
        section: "lineEditor.translationMode",
        label_ftl: "project-source-language",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.targetLanguage",
        section: "lineEditor.translationMode",
        label_ftl: "project-target-language",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.glossary",
        section: "lineEditor.translationMode",
        label_ftl: "options-glossary",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "editor.spellchecker",
        section: "spelling.spelling",
        label_ftl: "options-check-spelling",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "editor.dictionaryLanguage",
        section: "spelling.spelling",
        label_ftl: "options-primary-language",
        description_ftl: Some("options-words-in-other-languages-are"),
    },
    CatalogueRow {
        setting: "editor.suggestionsOnDoubleClick",
        section: "spelling.spelling",
        label_ftl: "options-show-suggestions-on-double-click",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grammar.language",
        section: "spelling.grammar",
        label_ftl: "options-grammar-check",
        description_ftl: Some("options-harper-checks-the-text-field"),
    },
    CatalogueRow {
        setting: "grid.changeActiveOnSelection",
        section: "grid.activeLine",
        label_ftl: "options-change-the-active-line-when",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.dontCenterActiveLine",
        section: "grid.activeLine",
        label_ftl: "options-do-not-centre-the-active",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.duplicationDontChangeSelection",
        section: "grid.activeLine",
        label_ftl: "options-keep-the-selection-when-duplicating",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.setVisibleLineAfterFullScreen",
        section: "grid.activeLine",
        label_ftl: "options-find-the-visible-line-after",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.autoHideColumns",
        section: "grid.columns",
        label_ftl: "options-hide-empty-columns",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.calcSpacesAndPunctuationForWraps",
        section: "grid.counting",
        label_ftl: "options-count-spaces-and-punctuation-for-f1091407",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.calcSpacesAndPunctuationForCps",
        section: "grid.counting",
        label_ftl: "options-count-spaces-and-punctuation-for-16b5e325",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.cpsWarning",
        section: "grid.counting",
        label_ftl: "options-cps-warning",
        description_ftl: Some("options-lines-that-read-faster-are"),
    },
    CatalogueRow {
        setting: "grid.cpsError",
        section: "grid.counting",
        label_ftl: "options-cps-error",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.lineLength",
        section: "grid.counting",
        label_ftl: "options-characters-per-line",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.maxLines",
        section: "grid.counting",
        label_ftl: "options-lines",
        description_ftl: Some("options-a-subtitle-file-can-set"),
    },
    CatalogueRow {
        setting: "problems.reading",
        section: "grid.counting",
        label_ftl: "options-show-reading-limit-problems",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.splitFramesBakeAnimations",
        section: "grid.splitting",
        label_ftl: "options-bake-animations-when-splitting-into",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.splitKaraokeKeepLayout",
        section: "grid.splitting",
        label_ftl: "options-keep-the-layout-when-splitting",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.insertStartOffset",
        section: "grid.newLines",
        label_ftl: "options-start-frame-offset",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.insertEndOffset",
        section: "grid.newLines",
        label_ftl: "options-end-frame-offset",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.tagsMode",
        section: "grid.display",
        label_ftl: "options-tags-in-the-grid",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "grid.tagsSwapCharacter",
        section: "grid.display",
        label_ftl: "options-ass-tag-replacement",
        description_ftl: Some("options-the-symbol-that-stands-for"),
    },
    CatalogueRow {
        setting: "grid.markCurrentFrame",
        section: "grid.display",
        label_ftl: "options-mark-lines-on-the-current",
        description_ftl: Some("options-tints-the-lines-that-show"),
    },
    CatalogueRow {
        setting: "grid.scrollBar",
        section: "grid.display",
        label_ftl: "options-scroll-bar",
        description_ftl: Some("options-the-minimap-shows-the-whole"),
    },
    CatalogueRow {
        setting: "video.fullscreenBarPosition",
        section: "video.fullscreen",
        label_ftl: "options-bar-position",
        description_ftl: Some("options-below-keeps-the-whole-picture"),
    },
    CatalogueRow {
        setting: "video.fullscreenBar",
        section: "video.fullscreen",
        label_ftl: "options-show-bar",
        description_ftl: Some("options-auto-hide-shows-it-when"),
    },
    CatalogueRow {
        setting: "video.fullscreenHidePointer",
        section: "video.fullscreen",
        label_ftl: "options-hide-the-pointer-with-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.fullscreenOverlays",
        section: "video.fullscreen",
        label_ftl: "options-show-the-render-time-and",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.fullscreenOpensIn",
        section: "video.fullscreen",
        label_ftl: "options-opens-in",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.pauseOnClick",
        section: "video.playback",
        label_ftl: "options-left-mouse-button-pauses-video",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.fullScreenOnStart",
        section: "video.playback",
        label_ftl: "options-open-video-from-the-context",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.openAtActiveLine",
        section: "video.playback",
        label_ftl: "options-open-video-at-the-active",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.moveToActiveLine",
        section: "video.playback",
        label_ftl: "video-move-video-to-the-selected",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.playAfterSelection",
        section: "video.playback",
        label_ftl: "video-after-moving-play",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.subtitleProvider",
        section: "video.subtitlesOnVideo",
        label_ftl: "options-subtitle-display-filter",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.previewSubtitlesAt",
        section: "video.subtitlesOnVideo",
        label_ftl: "options-preview-subtitles-at",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.disableLiveEditing",
        section: "video.subtitlesOnVideo",
        label_ftl: "options-turn-off-the-edits-preview",
        description_ftl: Some("options-applies-when-the-tab-opens"),
    },
    CatalogueRow {
        setting: "video.hardwareDecoding",
        section: "video.decoding",
        label_ftl: "options-decode-video-with-the-graphics-card",
        description_ftl: Some("options-plays-large-videos-more-smoothly-turn"),
    },
    CatalogueRow {
        setting: "video.acceptedAudioStream",
        section: "video.decoding",
        label_ftl: "options-preferred-audio",
        description_ftl: Some("options-separated-by-semicolons-applies-when"),
    },
    CatalogueRow {
        setting: "video.zoomModel",
        section: "video.view",
        label_ftl: "options-zoom-and-pan",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.scrollAction",
        section: "video.view",
        label_ftl: "options-wheel-on-the-video",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.ctrlScrollAction",
        section: "video.view",
        label_ftl: "options-ctrl-wheel-on-the-video",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.shiftScrollAction",
        section: "video.view",
        label_ftl: "options-shift-wheel-on-the-video",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.zoomPercent",
        section: "video.view",
        label_ftl: "options-start-zoom",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.fitPanelToVideo",
        section: "video.view",
        label_ftl: "options-always-fit-the-video-panel",
        description_ftl: Some("options-resize-the-video-panel-to-match"),
    },
    CatalogueRow {
        setting: "video.handleSize",
        section: "video.visualTools",
        label_ftl: "options-handle-size",
        description_ftl: Some("options-size-of-the-visual-tools"),
    },
    CatalogueRow {
        setting: "video.vectorClipSmoothing",
        section: "video.visualTools",
        label_ftl: "options-vector-clip-smoothing",
        description_ftl: Some("options-how-closely-a-freehand-stroke"),
    },
    CatalogueRow {
        setting: "video.drawingSmoothing",
        section: "video.visualTools",
        label_ftl: "options-drawing-smoothing",
        description_ftl: Some("options-how-closely-a-freehand-stroke"),
    },
    CatalogueRow {
        setting: "video.visualWarningsOff",
        section: "video.scriptResolution",
        label_ftl: "options-turn-off-the-visual-tools",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.dontAskForBadResolution",
        section: "video.scriptResolution",
        label_ftl: "options-don-t-warn-about-a",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "automation.scriptResolutionFromVideo",
        section: "video.scriptResolution",
        label_ftl: "options-set-a-missing-script-resolution",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.missingMatrix",
        section: "video.scriptResolution",
        label_ftl: "options-no-ycbcr-matrix-in-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.matrixMismatch",
        section: "video.scriptResolution",
        label_ftl: "options-a-different-ycbcr-matrix-from",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.missingLayoutRes",
        section: "video.scriptResolution",
        label_ftl: "options-no-layout-resolution-in-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.layoutResMismatch",
        section: "video.scriptResolution",
        label_ftl: "options-a-different-layout-resolution-from",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.untaggedMatrixWarning",
        section: "video.scriptResolution",
        label_ftl: "options-warn-when-the-video-has-00a40865",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "video.hdrWarning",
        section: "video.scriptResolution",
        label_ftl: "options-warn-when-the-video-has-9c878c26",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.outputDevice",
        section: "audio.output",
        label_ftl: "options-device",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.delay",
        section: "audio.playback",
        label_ftl: "options-audio-delay",
        description_ftl: Some("options-applies-when-the-audio-opens"),
    },
    CatalogueRow {
        setting: "audio.markPlayTime",
        section: "audio.playback",
        label_ftl: "options-play-around-the-marker",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.leadInValue",
        section: "audio.playback",
        label_ftl: "options-lead-in",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.leadOutValue",
        section: "audio.playback",
        label_ftl: "options-lead-out",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.defaultDuration",
        section: "audio.playback",
        label_ftl: "options-default-line-duration",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.lockScrollOnCursor",
        section: "audio.playback",
        label_ftl: "options-follow-audio-during-playback",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.dontPlayWhenLineChanges",
        section: "audio.playback",
        label_ftl: "options-don-t-play-after-changing",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.autoFocus",
        section: "audio.playback",
        label_ftl: "options-focus-the-panel-under-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.timingKeysEverywhere",
        section: "audio.playback",
        label_ftl: "options-timing-keys-work-in-every",
        description_ftl: Some("options-the-audio-panel-s-shortcuts"),
    },
    CatalogueRow {
        setting: "audio.playMono",
        section: "audio.playback",
        label_ftl: "options-play-in-mono",
        description_ftl: Some("options-mixes-the-channels-for-the"),
    },
    CatalogueRow {
        setting: "audio.drawTimeCursor",
        section: "audio.display",
        label_ftl: "options-show-the-time-beside-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.drawSecondaryLines",
        section: "audio.display",
        label_ftl: "options-show-seconds-markers",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.drawSelectionBackground",
        section: "audio.display",
        label_ftl: "options-show-the-selection-background",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.drawVideoPosition",
        section: "audio.display",
        label_ftl: "options-show-the-video-position",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.drawKeyframes",
        section: "audio.display",
        label_ftl: "options-show-keyframes",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.lineBoundariesThickness",
        section: "audio.display",
        label_ftl: "options-line-boundaries-thickness",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.inactiveLinesDisplayMode",
        section: "audio.display",
        label_ftl: "options-inactive-lines",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.spectrumCurve",
        section: "audio.display",
        label_ftl: "options-frequency-curve",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.snapToKeyframes",
        section: "audio.snapping",
        label_ftl: "options-snap-to-keyframes",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.snapToOtherLines",
        section: "audio.snapping",
        label_ftl: "options-snap-to-other-lines",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.mergeEveryNWithSyllable",
        section: "audio.karaoke",
        label_ftl: "options-merge-every-n-with-the",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.karaokeMoveOnClick",
        section: "audio.karaoke",
        label_ftl: "options-move-the-syllable-line-after",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.karaokeDoubleConsonantApart",
        section: "audio.karaoke",
        label_ftl: "options-give-a-double-consonant-its",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "audio.karaokeThaiClusters",
        section: "audio.karaoke",
        label_ftl: "options-split-thai-into-character-clusters",
        description_ftl: Some("options-auto-split-gives-each-thai"),
    },
    CatalogueRow {
        setting: "audio.karaokeKfThreshold",
        section: "audio.karaoke",
        label_ftl: "options-long-syllables-for",
        description_ftl: Some("options-switch-long-syllables-between-and"),
    },
    CatalogueRow {
        setting: "audio.ramCache",
        section: "audio.cache",
        label_ftl: "options-load-audio-into-ram",
        description_ftl: Some("options-applies-when-the-audio-opens"),
    },
    CatalogueRow {
        setting: "audio.cacheFilesLimit",
        section: "audio.cache",
        label_ftl: "options-cache-files-kept",
        description_ftl: Some("options-0-keeps-them-all-applies"),
    },
    CatalogueRow {
        setting: "convert.styleCatalog",
        section: "conversion.style",
        label_ftl: "options-catalogue",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.style",
        section: "conversion.style",
        label_ftl: "options-style",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.fpsFromVideo",
        section: "conversion.timing",
        label_ftl: "options-frame-rate-from-the-video",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.newEndTimes",
        section: "conversion.timing",
        label_ftl: "options-new-end-times",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.timePerCharacter",
        section: "conversion.timing",
        label_ftl: "options-time-per-letter",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.resolutionWidth",
        section: "conversion.ass",
        label_ftl: "options-width",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.resolutionHeight",
        section: "conversion.ass",
        label_ftl: "options-height",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "convert.assTagsToInsertInLine",
        section: "conversion.ass",
        label_ftl: "options-tags-at-the-start-of",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "export.format",
        section: "conversion.export",
        label_ftl: "project-export-format",
        description_ftl: Some("project-used-for-files-that-haven"),
    },
    CatalogueRow {
        setting: "mux.mkvToolNixFolder",
        section: "conversion.muxing",
        label_ftl: "options-mkvtoolnix-folder",
        description_ftl: Some("options-the-mkvtoolnix-that-muxes"),
    },
    CatalogueRow {
        setting: "mux.jobsAtOnce",
        section: "conversion.muxing",
        label_ftl: "options-jobs-at-once",
        description_ftl: Some("options-how-many-queued-muxes-run"),
    },
    CatalogueRow {
        setting: "scriptProperties.askForChange",
        section: "subtitleProperties.credits",
        label_ftl: "project-ask-before-changing-them-on",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.title",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-title",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.titleOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-title",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.script",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-author",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.scriptOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-author",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.translation",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-translator",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.translationOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-translator",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.editing",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-proofreading",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.editingOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-proofreading",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.timing",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-timer",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.timingOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-timer",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.update",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-editing",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "scriptProperties.updateOn",
        section: "subtitleProperties.credits",
        label_ftl: "script-properties-editing",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "subtitles.layoutInFile",
        section: "subtitleProperties.files",
        label_ftl: "options-save-the-panel-layout-in",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "new.styleCatalog",
        section: "subtitleProperties.files",
        label_ftl: "options-styles-for-new-files",
        description_ftl: Some("options-file-new-starts-with-this"),
    },
    CatalogueRow {
        setting: "automation.traceLevel",
        section: "automation.debugging",
        label_ftl: "options-lua-trace-level",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "automation.fillLastAnswers",
        section: "automation.scriptDialogs",
        label_ftl: "options-fill-in-my-last-answers",
        description_ftl: Some("options-script-dialogs-open-with-the"),
    },
    CatalogueRow {
        setting: "scm.gitPath",
        section: "sourceControl.git",
        label_ftl: "source-control-options-git-path",
        description_ftl: Some("source-control-options-git-path-help"),
    },
    CatalogueRow {
        setting: "scm.fetchAutomatically",
        section: "sourceControl.fetching",
        label_ftl: "source-control-options-fetch",
        description_ftl: Some("source-control-options-fetch-help"),
    },
    CatalogueRow {
        setting: "scm.notifications",
        section: "sourceControl.pullRequests",
        label_ftl: "source-control-options-notifications",
        description_ftl: Some("source-control-options-notifications-help"),
    },
    CatalogueRow {
        setting: "scm.rowMarks",
        section: "sourceControl.grid",
        label_ftl: "source-control-options-row-marks",
        description_ftl: Some("source-control-options-row-marks-help"),
    },
    CatalogueRow {
        setting: "scm.lineHistoryHover",
        section: "sourceControl.grid",
        label_ftl: "source-control-options-line-history",
        description_ftl: Some("source-control-options-line-history-help"),
    },
    CatalogueRow {
        setting: "ai.off",
        section: "ai.aiFeatures",
        label_ftl: "options-turn-off-all-ai-features",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.translator",
        section: "ai.models",
        label_ftl: "options-translator-model",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "translation.reviewer",
        section: "ai.models",
        label_ftl: "options-reviewer-model",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.webSearch",
        section: "ai.webSearch",
        label_ftl: "options-let-ai-search-the-web",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.mcp.server",
        section: "ai.mcp",
        label_ftl: "options-let-agents-outside-hikarisub-edit",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.mcp.http",
        section: "ai.mcp",
        label_ftl: "options-also-listen-on-http-127-a88a4a78",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.mcp.skills",
        section: "ai.mcp",
        label_ftl: "options-let-them-read-your-skills",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.agent.costMeter",
        section: "ai.agent",
        label_ftl: "options-show-the-cost-meter",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.agent.autoCompact",
        section: "ai.agent",
        label_ftl: "options-compact-long-conversations-automatically",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.agent.threadCapCents",
        section: "ai.agent",
        label_ftl: "options-cost-cap-per-thread",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.agent.dailyCapCents",
        section: "ai.agent",
        label_ftl: "options-cost-cap-per-day",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.autoUpdate",
        section: "ai.aiComponents",
        label_ftl: "options-update-ai-components-automatically",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.promptCaching",
        section: "ai.privacy",
        label_ftl: "options-use-prompt-caching",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "ai.exclude",
        section: "ai.privacy",
        label_ftl: "options-never-send-to-ai",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "updater.autoCheck",
        section: "updates.checking",
        label_ftl: "options-check-for-updates-automatically",
        description_ftl: Some("options-at-most-once-a-day"),
    },
    CatalogueRow {
        setting: "updater.checkForStable",
        section: "updates.checking",
        label_ftl: "options-stable-versions-only",
        description_ftl: Some("options-off-prereleases-beta-versions-are"),
    },
    CatalogueRow {
        setting: "updater.autoInstall",
        section: "updates.installing",
        label_ftl: "options-install-updates-automatically",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "plugins.checkUpdates",
        section: "updates.plugins",
        label_ftl: "plugins-check-for-plugin-updates",
        description_ftl: Some("plugins-at-start-and-once-a"),
    },
    CatalogueRow {
        setting: "plugins.autoUpdate",
        section: "updates.plugins",
        label_ftl: "plugins-install-updates-automatically",
        description_ftl: Some("plugins-only-for-marketplace-plugins-once"),
    },
    CatalogueRow {
        setting: "privacy.usageData",
        section: "updates.privacy",
        label_ftl: "options-send-anonymous-usage-data",
        description_ftl: Some("options-which-features-are-used-errors"),
    },
    CatalogueRow {
        setting: "privacy.alwaysSendCrashReports",
        section: "updates.privacy",
        label_ftl: "options-always-send-crash-reports",
        description_ftl: Some("options-after-a-crash-or-a"),
    },
    CatalogueRow {
        setting: "plugins.network",
        section: "updates.privacy",
        label_ftl: "options-let-plugins-connect-to-the",
        description_ftl: Some("options-hikarisub-makes-each-request-over"),
    },
    CatalogueRow {
        setting: "privacy.discordPresence",
        section: "updates.discord",
        label_ftl: "options-show-what-i-am-doing",
        description_ftl: Some("options-your-discord-status-shows-what"),
    },
    CatalogueRow {
        setting: "privacy.discordMode",
        section: "updates.discord",
        label_ftl: "options-the-mode",
        description_ftl: Some("options-the-mode-follows-your-layout"),
    },
    CatalogueRow {
        setting: "privacy.discordActivities",
        section: "updates.discord",
        label_ftl: "options-activities",
        description_ftl: Some("options-unticked-activities-show-the-layout"),
    },
    CatalogueRow {
        setting: "privacy.discordModeIcon",
        section: "updates.discord",
        label_ftl: "options-the-mode-s-icon",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordProjectName",
        section: "updates.discord",
        label_ftl: "options-the-project-s-name",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordFileName",
        section: "updates.discord",
        label_ftl: "options-the-file-name",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordText",
        section: "updates.discord",
        label_ftl: "options-text-d7c1da12",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordDetails",
        section: "updates.discord",
        label_ftl: "options-details-first-line",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordState",
        section: "updates.discord",
        label_ftl: "options-state-second-line",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordPlugin",
        section: "updates.discord",
        label_ftl: "options-text-from-plugin",
        description_ftl: Some("options-shows-only-where-you-put"),
    },
    CatalogueRow {
        setting: "privacy.discordTime",
        section: "updates.discord",
        label_ftl: "options-time-shown",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordIdleMinutes",
        section: "updates.discord",
        label_ftl: "options-minutes-without-input",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordIdle",
        section: "updates.discord",
        label_ftl: "options-when-idle",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordIdleBackground",
        section: "updates.discord",
        label_ftl: "options-do-the-same-while-hikarisub",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordGetButton",
        section: "updates.discord",
        label_ftl: "options-get-hikarisub",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordLink",
        section: "updates.discord",
        label_ftl: "options-a-link-of-your-own",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordLinkLabel",
        section: "updates.discord",
        label_ftl: "options-label",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordLinkUrl",
        section: "updates.discord",
        label_ftl: "options-address",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordProject",
        section: "updates.discord",
        label_ftl: "project-in-this-project",
        description_ftl: None,
    },
    CatalogueRow {
        setting: "privacy.discordShow",
        section: "updates.discord",
        label_ftl: "project-show-name",
        description_ftl: Some("project-an-empty-line-uses-yours"),
    },
];

fn page_id_of_section(section: &str) -> &str {
    section.split('.').next().unwrap_or(section)
}

fn find_row(setting: &str) -> Option<&'static CatalogueRow> {
    CATALOGUE_ROWS.iter().find(|row| row.setting == setting)
}

fn find_section(section: &str) -> Option<&'static CatalogueSection> {
    CATALOGUE_SECTIONS.iter().find(|sec| sec.id == section)
}

fn find_page(page: &str) -> Option<&'static CataloguePage> {
    CATALOGUE_PAGES.iter().find(|p| p.id == page)
}

fn has_rows(section: &str) -> bool {
    CATALOGUE_ROWS.iter().any(|row| row.section == section)
}

/// Whether `setting` may be overridden on the Project tab.
pub fn catalogue_projectable(setting: &str) -> bool {
    find_setting(setting).is_some_and(|def| def.projectable())
}

/// Whether the Project tab displays `section`.
pub fn section_shows_in_project(section: &str) -> bool {
    PROJECT_SECTIONS.contains(&section)
        || CATALOGUE_ROWS
            .iter()
            .any(|row| row.section == section && catalogue_projectable(row.setting))
}

/// Whether the Yours tab displays `section`.
pub fn section_shows_in_yours(section: &str) -> bool {
    !PROJECT_ONLY_SECTIONS.contains(&section)
}

/// Section ID (`"<page>.<section>"`) for `setting`, or empty string when uncatalogued.
pub fn catalogue_section_of(setting: &str) -> &'static str {
    if setting.starts_with("grammar.group.") {
        return "spelling.ruleGroups";
    }
    find_row(setting).map_or("", |row| row.section)
}

/// Page ID for `setting`, or empty string when uncatalogued.
pub fn catalogue_page_of(setting: &str) -> &'static str {
    let section = catalogue_section_of(setting);
    if section.is_empty() {
        ""
    } else {
        page_id_of_section(section)
    }
}

/// The tags and codes that a catalogued text names, as its Fluent arguments.
pub fn catalogue_text_args(ftl: &str) -> &'static [(&'static str, &'static str)] {
    match ftl {
        "options-shift-enter-inserts-a-soft" => &[("arg1", "\\n")],
        "options-long-syllables-for" => &[("arg1", "\\kf")],
        "options-switch-long-syllables-between-and" => &[("arg1", "\\k"), ("arg2", "\\kf")],
        _ => &[],
    }
}

/// Translated label for `setting`, or empty string when uncatalogued.
pub fn catalogue_label<'a>(
    setting: &str,
    translate: &impl Fn(&'static str) -> Cow<'a, str>,
) -> String {
    find_row(setting)
        .map(|row| translate(row.label_ftl).into_owned())
        .unwrap_or_default()
}

/// Translated description for `setting`, or empty string when absent or uncatalogued.
pub fn catalogue_description<'a>(
    setting: &str,
    translate: &impl Fn(&'static str) -> Cow<'a, str>,
) -> String {
    find_row(setting)
        .and_then(|row| row.description_ftl)
        .map(|ftl| translate(ftl).into_owned())
        .unwrap_or_default()
}

/// Translated title for `section`, or empty string when unknown.
pub fn catalogue_section_title<'a>(
    section: &str,
    translate: &impl Fn(&'static str) -> Cow<'a, str>,
) -> String {
    find_section(section)
        .map(|sec| translate(sec.title_ftl).into_owned())
        .unwrap_or_default()
}

/// Ordered list of all Settings pages with resolved names and section visibility flags.
pub fn catalogue_pages<'a>(
    translate: &impl Fn(&'static str) -> Cow<'a, str>,
) -> Vec<ResolvedCataloguePage> {
    CATALOGUE_PAGES
        .iter()
        .map(|page| {
            let sections = CATALOGUE_SECTIONS
                .iter()
                .filter(|sec| page_id_of_section(sec.id) == page.id)
                .map(|sec| ResolvedCatalogueSection {
                    id: sec.id,
                    title: translate(sec.title_ftl).into_owned(),
                    project: section_shows_in_project(sec.id),
                    yours: section_shows_in_yours(sec.id),
                })
                .collect();
            ResolvedCataloguePage {
                id: page.id,
                name: translate(page.name_ftl).into_owned(),
                icon: page.icon,
                sections,
            }
        })
        .collect()
}

/// All catalogued setting IDs in catalogue order.
pub fn catalogue_settings() -> impl Iterator<Item = &'static str> {
    CATALOGUE_ROWS.iter().map(|row| row.setting)
}

struct ParsedQuery<'a> {
    words: Vec<String>,
    modified: bool,
    plugin: &'a str,
}

fn parse_query(text: &str) -> ParsedQuery<'_> {
    let mut words = Vec::new();
    let mut modified = false;
    let mut plugin = "";
    for token in text.split(' ').filter(|s| !s.is_empty()) {
        if token == "@modified" {
            modified = true;
        } else if let Some(rest) = token.strip_prefix("@plugin:") {
            plugin = rest;
        } else {
            words.push(token.to_lowercase());
        }
    }
    ParsedQuery {
        words,
        modified,
        plugin,
    }
}

fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    if haystack.is_ascii() && needle_lower.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle_lower.len())
            .any(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()))
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

fn fields_match(words: &[String], fields: &[&str]) -> bool {
    words
        .iter()
        .all(|word| word.is_empty() || fields.iter().any(|field| contains_ci(field, word)))
}

/// Searches catalogued and plugin settings by words, `@modified`, `@plugin:<id>`, and tab scope.
pub fn search_catalogue<'a, S: AsRef<str>>(
    query_text: &str,
    plugins: &[PluginCatalogueRow],
    changed: &[S],
    project: bool,
    translate: &impl Fn(&'static str) -> Cow<'a, str>,
) -> CatalogueSearchResult {
    let query = parse_query(query_text);
    let mut result = CatalogueSearchResult {
        modified: query.modified,
        plugin: query.plugin.to_owned(),
        ..CatalogueSearchResult::default()
    };

    let mut record = |setting: Option<&str>, section: Option<&str>, page: &str| {
        if let Some(id) = setting
            && !id.is_empty()
        {
            result.settings.insert(id.to_owned());
        }
        if let Some(section) = section {
            *result.sections.entry(section.to_owned()).or_insert(0) += 1;
        }
        *result.pages.entry(page.to_owned()).or_insert(0) += 1;
        result.count += 1;
    };

    let is_changed = |id: &str| changed.iter().any(|c| c.as_ref() == id);

    if query.plugin.is_empty() {
        for row in CATALOGUE_ROWS {
            if (project && !catalogue_projectable(row.setting))
                || (!project && !section_shows_in_yours(row.section))
                || (query.modified && !is_changed(row.setting))
            {
                continue;
            }
            let Some(section) = find_section(row.section) else {
                continue;
            };
            let page_id = page_id_of_section(row.section);
            let Some(page) = find_page(page_id) else {
                continue;
            };
            let label = translate(row.label_ftl);
            let desc = row
                .description_ftl
                .map(translate)
                .unwrap_or(Cow::Borrowed(""));
            let sec_title = translate(section.title_ftl);
            let sec_kw = section
                .keywords_ftl
                .map(translate)
                .unwrap_or(Cow::Borrowed(""));
            let page_name = translate(page.name_ftl);
            if fields_match(
                &query.words,
                &[
                    label.as_ref(),
                    desc.as_ref(),
                    row.setting,
                    sec_title.as_ref(),
                    sec_kw.as_ref(),
                    page_name.as_ref(),
                ],
            ) {
                record(Some(row.setting), Some(row.section), page.id);
            }
        }

        for section in CATALOGUE_SECTIONS {
            if query.modified
                || has_rows(section.id)
                || (project && !section_shows_in_project(section.id))
                || (!project && !section_shows_in_yours(section.id))
            {
                continue;
            }
            let page_id = page_id_of_section(section.id);
            let Some(page) = find_page(page_id) else {
                continue;
            };
            let sec_title = translate(section.title_ftl);
            let sec_kw = section
                .keywords_ftl
                .map(translate)
                .unwrap_or(Cow::Borrowed(""));
            let page_name = translate(page.name_ftl);
            if fields_match(
                &query.words,
                &[sec_title.as_ref(), sec_kw.as_ref(), page_name.as_ref()],
            ) {
                record(None, Some(section.id), page.id);
            }
        }

        for page in CATALOGUE_PAGES {
            let has_sections = CATALOGUE_SECTIONS
                .iter()
                .any(|section| page_id_of_section(section.id) == page.id);
            if !has_sections
                && !query.modified
                && !project
                && fields_match(&query.words, &[translate(page.name_ftl).as_ref()])
            {
                record(None, None, page.id);
            }
        }
    }

    let plugins_word = translate(PLUGINS_WORD_FTL);
    for entry in plugins {
        if (!query.plugin.is_empty() && entry.plugin != query.plugin)
            || (project && !entry.projectable)
            || (query.modified && !is_changed(&entry.setting))
        {
            continue;
        }
        let kw_joined;
        let kw_ref = if entry.keywords.is_empty() {
            ""
        } else {
            kw_joined = entry.keywords.join(" ");
            kw_joined.as_str()
        };
        if fields_match(
            &query.words,
            &[
                entry.label.as_str(),
                entry.description.as_str(),
                kw_ref,
                entry.setting.as_str(),
                entry.plugin_name.as_str(),
                plugins_word.as_ref(),
            ],
        ) {
            let section = format!("plugins.{}", entry.plugin);
            record(Some(&entry.setting), Some(&section), "plugins");
        }
    }

    result
}
