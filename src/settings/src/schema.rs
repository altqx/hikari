use crate::value::{SettingType, SettingValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingScope {
    Profile,
    Collection,
    Workspace,
}

impl SettingScope {
    /// The name of the file group the setting is stored in.
    pub fn name(self) -> &'static str {
        match self {
            SettingScope::Profile => "profile",
            SettingScope::Collection => "collections",
            SettingScope::Workspace => "workspace",
        }
    }
}

/// Unresolved keeps the value without a consumer yet; Excluded is never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingDisposition {
    Mapped,
    Unresolved,
    Excluded,
}

/// What an API, AI or plugin caller could gain by changing a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingGuard {
    /// Which programs and scripts run.
    Programs,
    /// Which folders' code runs.
    Trust,
    /// What is updated, and when.
    Updates,
    /// What plugins may do.
    Plugins,
    /// Where requests go.
    Network,
    /// What leaves the computer about the user.
    Privacy,
    /// What the AI may do, read or spend.
    AiRights,
    /// What the user is warned about.
    Warnings,
}

/// Who may change a setting through the app's API. The user always can, in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingAccess {
    Anyone,
    UserOnly(SettingGuard),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultValue {
    Bool(bool),
    Int(i64),
    Text(&'static str),
    List(&'static [&'static str]),
}

impl DefaultValue {
    pub fn to_value(self) -> SettingValue {
        match self {
            DefaultValue::Bool(b) => SettingValue::Bool(b),
            DefaultValue::Int(i) => SettingValue::Int(i),
            DefaultValue::Text(s) => SettingValue::Text(s.to_owned()),
            DefaultValue::List(l) => {
                SettingValue::List(l.iter().map(|s| (*s).to_owned()).collect())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingDefinition {
    /// Stable persisted identity, e.g. "grid.hideColumns".
    pub id: &'static str,
    /// The Config.txt / AudioConfig.txt name; empty for HikariSub's own settings.
    pub legacy_key: &'static str,
    pub setting_type: SettingType,
    pub scope: SettingScope,
    pub disposition: SettingDisposition,
    /// Kept in AudioConfig.txt.
    pub legacy_audio_file: bool,
    pub default: DefaultValue,
    pub access: SettingAccess,
}

/// Ids, or prefixes ending in ".", that a Project may set (ADR 0030).
pub const PROJECTABLE: &[&str] = &[
    "editor.dictionaryLanguage",
    "editor.spellchecker",
    "grammar.",
    "scriptProperties.title",
    "scriptProperties.titleOn",
    "scriptProperties.script",
    "scriptProperties.scriptOn",
    "scriptProperties.translation",
    "scriptProperties.translationOn",
    "scriptProperties.editing",
    "scriptProperties.editingOn",
    "scriptProperties.timing",
    "scriptProperties.timingOn",
    "scriptProperties.update",
    "scriptProperties.updateOn",
    "scriptProperties.askForChange",
    "translation.autoMoveTagsFromOriginal",
    "translation.glossary",
    "translation.translator",
    "translation.reviewer",
    "ai.exclude",
    "translation.sourceLanguage",
    "translation.targetLanguage",
    "export.format",
    "explorer.exclude",
    "privacy.discordProject",
    "privacy.discordShow",
    "privacy.discordDetails",
    "privacy.discordState",
    "new.styleCatalog",
];

/// Projectable ids whose Project value waits for trust.
pub const WIDENING: &[&str] = &[
    "translation.translator",
    "translation.reviewer",
    "privacy.discordShow",
    "privacy.discordDetails",
    "privacy.discordState",
];

fn listed(rules: &[&str], id: &str) -> bool {
    rules.iter().any(|rule| {
        if rule.ends_with('.') {
            id.starts_with(rule)
        } else {
            id == *rule
        }
    })
}

impl SettingDefinition {
    /// A Project may set it (ADR 0030).
    pub fn projectable(&self) -> bool {
        listed(PROJECTABLE, self.id)
    }

    /// A Project's value applies only once its folder is trusted.
    pub fn widens(&self) -> bool {
        listed(WIDENING, self.id)
    }

    /// Why only the user may change it, or `None` when callers may too.
    pub fn guard(&self) -> Option<SettingGuard> {
        match self.access {
            SettingAccess::Anyone => None,
            SettingAccess::UserOnly(guard) => Some(guard),
        }
    }
}

/// A trusted Project sets every projectable setting; an untrusted one only those that don't widen.
pub fn project_may_set(setting: &SettingDefinition, trusted: bool) -> bool {
    setting.projectable() && (trusted || !setting.widens())
}

pub fn find_setting(id: &str) -> Option<&'static SettingDefinition> {
    crate::definitions::SETTING_DEFINITIONS
        .iter()
        .find(|s| s.id == id)
}

pub fn find_legacy_setting(legacy_key: &str) -> Option<&'static SettingDefinition> {
    if legacy_key.is_empty() {
        return None;
    }
    crate::definitions::SETTING_DEFINITIONS
        .iter()
        .find(|s| s.legacy_key == legacy_key)
}

/// Mapped settings nothing in HikariSub reads: kept for import and hand edits, never offered to
/// API callers.
pub const UNREAD_SETTINGS: &[&str] = &[
    "audio.grabTimesOnSelect",
    "workspace.audioBoxHeight",
    "automation.loadingMethod",
    "automation.oldScriptsCompatibility",
    "grid.autoSelectLinesFromLastTab",
    "convert.showSettings",
    "grid.font",
    "grid.fontSize",
    "grid.loadSortedSubs",
    "grid.dontCenterActiveLine",
    "shiftTimes.changeValuesWithTab",
    "workspace.shiftTimesOn",
    "workspace.styleManagerPosition",
    "workspace.styleManagerDetachEditWindow",
    "textEditor.fontSize",
    "textEditor.hideStatusBar",
    "textEditor.changeQuotes",
    "toolbar.actions",
    "toolbar.alignment",
    "video.index",
    "workspace.videoWindowSize",
    "workspace.windowMaximized",
    "workspace.windowPosition",
    "workspace.windowSize",
    "workspace.monitorPosition",
    "workspace.monitorSize",
];
