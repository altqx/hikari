/// An INI key HikariSub used before the registry (hikari.ini), migrated once onto a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterimKey {
    /// QSettings key, "Group/Name".
    pub key: &'static str,
    pub setting: &'static str,
}

/// One of the ShiftTimes panel's booleans, kept as a bit of one setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterimBit {
    pub key: &'static str,
    pub bit: i64,
}

/// A setting id that moved; a stored value moves to the new id once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenamedSetting {
    pub from: &'static str,
    pub to: &'static str,
}

/// A setting whose value became the entry "<entry_key>=<value>" of the list setting `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldedSetting {
    pub from: &'static str,
    pub to: &'static str,
    pub entry_key: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum GridTagsMode {
    Show = 0,
    ReplaceWithSymbol = 1,
    Hide = 2,
}

pub const INTERIM_AUTOMATION_HOTKEYS_GROUP: &str = "AutomationHotkeys";
pub const AUTOMATION_HOTKEYS_SETTING: &str = "shortcuts.automationMacros";
pub const HOTKEYS_SETTING: &str = "shortcuts.hotkeys";
pub const AUDIO_HOTKEYS_SETTING: &str = "shortcuts.audioHotkeys";
pub const GRID_TAGS_MODE_SETTING: &str = "grid.tagsMode";
/// The Bool that grid.tagsMode replaced; a profile holding it moves to grid.tagsMode once.
pub const RETIRED_HIDE_TAGS_SETTING: &str = "grid.hideTags";

const fn interim(key: &'static str, setting: &'static str) -> InterimKey {
    InterimKey { key, setting }
}

pub const INTERIM_KEYS: &[InterimKey] = &[
    interim("SelectLines/Options", "selectLines.options"),
    interim("SelectLines/Recent", "selectLines.recentSelections"),
    interim("Subtitles/SaveWithVideoName", "subtitles.saveWithVideoName"),
    interim(
        "Video/DontAskForBadResolution",
        "video.dontAskForBadResolution",
    ),
    interim("Convert/fps", "convert.fps"),
    interim("Convert/fpsFromVideo", "convert.fpsFromVideo"),
    interim("Convert/style", "convert.style"),
    interim("Convert/styleCatalog", "convert.styleCatalog"),
    interim("Convert/newEndTimes", "convert.newEndTimes"),
    interim("Convert/timePerCharacter", "convert.timePerCharacter"),
    interim("Convert/prefix", "convert.assTagsToInsertInLine"),
    interim("Convert/resolutionWidth", "convert.resolutionWidth"),
    interim("Convert/resolutionHeight", "convert.resolutionHeight"),
    interim("Updates/AutoCheck", "updater.autoCheck"),
    interim("Updates/StableOnly", "updater.checkForStable"),
    interim("Updates/NextCheck", "updater.nextCheck"),
    interim("ShiftTimes/timeMs", "shiftTimes.time"),
    interim("ShiftTimes/frames", "shiftTimes.displayFrames"),
    interim("ShiftTimes/whichLines", "shiftTimes.whichLines"),
    interim("ShiftTimes/whichTimes", "shiftTimes.whichTimes"),
    interim("ShiftTimes/correctEndTimes", "shiftTimes.correctEndTimes"),
    interim("ShiftTimes/styles", "shiftTimes.styles"),
    interim("ShiftTimes/postprocessor", "postprocessor.on"),
    interim("ShiftTimes/leadIn", "postprocessor.leadIn"),
    interim("ShiftTimes/leadOut", "postprocessor.leadOut"),
    interim("ShiftTimes/thresholdStart", "postprocessor.thresholdStart"),
    interim("ShiftTimes/thresholdEnd", "postprocessor.thresholdEnd"),
    interim(
        "ShiftTimes/keyframeBeforeStart",
        "postprocessor.keyframeBeforeStart",
    ),
    interim(
        "ShiftTimes/keyframeAfterStart",
        "postprocessor.keyframeAfterStart",
    ),
    interim(
        "ShiftTimes/keyframeBeforeEnd",
        "postprocessor.keyframeBeforeEnd",
    ),
    interim(
        "ShiftTimes/keyframeAfterEnd",
        "postprocessor.keyframeAfterEnd",
    ),
    interim("ShiftTimes/Profiles", "shiftTimes.profiles"),
    interim("ColorPicker/Recent", "colourPicker.recentColours"),
    interim(
        "ScriptInfo/LinkResolutions",
        "scriptProperties.linkResolutions",
    ),
    interim("Grid/FilterBy", "grid.filterBy"),
    interim("Grid/FilterStyles", "grid.filterStyles"),
    interim("Grid/FilterInverted", "grid.filterInverted"),
    interim("Grid/AddToFilter", "grid.addToFilter"),
    interim("Grid/FilterAfterLoad", "grid.filterAfterLoad"),
    interim("Grid/IgnoreFiltering", "grid.ignoreFiltering"),
    interim("Grid/HiddenColumns", "grid.hideColumns"),
    interim("Grid/CopyColumns", "grid.copyColumns"),
    interim("Grid/PasteColumns", "grid.pasteColumns"),
    interim("Editor/TagButtons", "editor.tagButtons"),
    interim("Editor/TagButton1", "editor.tagButton1"),
    interim("Editor/TagButton2", "editor.tagButton2"),
    interim("Editor/TagButton3", "editor.tagButton3"),
    interim("Editor/TagButton4", "editor.tagButton4"),
    interim("Editor/TagButton5", "editor.tagButton5"),
    interim("Editor/TagButton6", "editor.tagButton6"),
    interim("Editor/TagButton7", "editor.tagButton7"),
    interim("Editor/TagButton8", "editor.tagButton8"),
    interim("Editor/TagButton9", "editor.tagButton9"),
    interim("Editor/TagButton10", "editor.tagButton10"),
    interim("Editor/TagButton11", "editor.tagButton11"),
    interim("Editor/TagButton12", "editor.tagButton12"),
    interim("Editor/TagButton13", "editor.tagButton13"),
    interim("Editor/TagButton14", "editor.tagButton14"),
    interim("Editor/TagButton15", "editor.tagButton15"),
    interim("Editor/TagButton16", "editor.tagButton16"),
    interim("Editor/TagButton17", "editor.tagButton17"),
    interim("Editor/TagButton18", "editor.tagButton18"),
    interim("Editor/TagButton19", "editor.tagButton19"),
    interim("Editor/TagButton20", "editor.tagButton20"),
    interim("Recent/Subtitles", "recent.subtitles"),
    interim("Recovery/Capacity", "autosave.maxFiles"),
];

pub const INTERIM_SHIFT_OPTION_BITS: &[InterimBit] = &[
    InterimBit {
        key: "ShiftTimes/forward",
        bit: 1,
    },
    InterimBit {
        key: "ShiftTimes/fromStartTime",
        bit: 2,
    },
    InterimBit {
        key: "ShiftTimes/moveToVideoTime",
        bit: 4,
    },
    InterimBit {
        key: "ShiftTimes/moveToAudioTime",
        bit: 8,
    },
    InterimBit {
        key: "ShiftTimes/byFrames",
        bit: 16,
    },
    InterimBit {
        key: "ShiftTimes/tagTimes",
        bit: 32,
    },
];

pub const RENAMED_SETTINGS: &[RenamedSetting] = &[RenamedSetting {
    from: "automation.trustedFolders",
    to: "trust.folders",
}];

const fn folded(from: &'static str, to: &'static str, entry_key: &'static str) -> FoldedSetting {
    FoldedSetting {
        from,
        to,
        entry_key,
    }
}

pub const FOLDED_SETTINGS: &[FoldedSetting] = &[
    folded("appearance.lightAccent", "appearance.accents", "light"),
    folded("appearance.darkAccent", "appearance.accents", "dark"),
    folded(
        "appearance.highContrastWhite.accent",
        "appearance.colours",
        "highContrastWhite/accent",
    ),
    folded(
        "appearance.highContrastWhite.text",
        "appearance.colours",
        "highContrastWhite/text",
    ),
    folded(
        "appearance.highContrastWhite.border",
        "appearance.colours",
        "highContrastWhite/line",
    ),
    folded(
        "appearance.highContrastBlack.accent",
        "appearance.colours",
        "highContrastBlack/accent",
    ),
    folded(
        "appearance.highContrastBlack.text",
        "appearance.colours",
        "highContrastBlack/text",
    ),
    folded(
        "appearance.highContrastBlack.border",
        "appearance.colours",
        "highContrastBlack/line",
    ),
];

/// Withdrawn setting ids a profile may still hold.
pub const RETIRED_SETTINGS: &[&str] = &[
    "audio.spectrumBackground",
    "audio.spectrumEcho",
    "audio.spectrumInner",
    "icons.light.normal",
    "icons.light.accent",
    "icons.light.active",
    "icons.light.disabled",
    "icons.dark.normal",
    "icons.dark.accent",
    "icons.dark.active",
    "icons.dark.disabled",
    "icons.highContrast.normal",
    "icons.highContrast.accent",
    "icons.highContrast.active",
    "icons.highContrast.disabled",
    "video.volume",
    "workspace.editorOn",
];

/// `list` with the folded value as its entry, unless it has an entry for the key already or the value is empty.
pub fn fold_into(mut list: Vec<String>, folded: &FoldedSetting, value: &str) -> Vec<String> {
    let key = format!("{}=", folded.entry_key);
    if !value.is_empty() && !list.iter().any(|entry| entry.starts_with(&key)) {
        list.push(key + value);
    }
    list
}

/// The mode of the old hide flag: off shows tags; on replaces them with the swap character, or hides them
/// when it is empty. `None` is the default swap character.
pub fn grid_tags_mode_of_hide_tags(hide_tags: bool, swap_character: Option<&str>) -> GridTagsMode {
    match (hide_tags, swap_character) {
        (false, _) => GridTagsMode::Show,
        (true, Some("")) => GridTagsMode::Hide,
        (true, _) => GridTagsMode::ReplaceWithSymbol,
    }
}
