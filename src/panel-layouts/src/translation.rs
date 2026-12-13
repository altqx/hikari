use std::collections::BTreeSet;

use hikari_dock::{
    GroupHeaderLayout, PanelHeaderDescriptor, TabMeasurement, ToolbarSpec,
    compute_group_header_layout,
};
use hikari_document::DocumentSession;
use hikari_grid_core::LineTableModel;
use hikari_hotkeys::{HotkeyKey, HotkeyMap, HotkeyWindow, display_shortcut, hotkey_id_of};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_subtitle::{LineId, SubtitleFormat};
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};

use crate::presets::{PRESET_EDITING, PRESET_TRANSLATION, PanelRect, PresetArrangement};

pub const TRANSLATION_QUESTION_WIDTH: f32 = 360.0;
pub const TRANSLATION_QUESTION_BUTTON_HEIGHT: f32 = 24.0;
pub const ORIGINAL_TOOLBAR_FULL_WIDTH: f32 = 220.0;
pub const ORIGINAL_TOOLBAR_FOLDED_WIDTH: f32 = 28.0;

/// Where the original subtitle text field is currently hosted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginalTextSlot {
    OriginalPanel,
    LineEditor,
}

/// Which text field currently holds keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusField {
    Original,
    Translated,
    Other,
}

/// Which window is currently active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveWindow {
    Main,
    FloatingOriginal,
    FloatingEditor,
    OffConfirmDialog,
}

/// Active mode-switch question anchored to the layout switcher or confirmation box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationQuestionKind {
    TurnOnFromPreset,
    ConfirmTurnOff,
}

/// Actions exposed in the Original Text panel's header toolbar / overflow menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OriginalToolbarAction {
    PasteAll,
    PasteSelection,
    CommentOut,
    NotConfirmed,
    MovingTags,
    MoreOptions,
}

/// Resolved toolbar layout for the Original Text header (expanded buttons vs folded `More options`).
#[derive(Clone, Debug, PartialEq)]
pub struct OriginalToolbarLayout {
    pub folded: bool,
    pub buttons_visible: bool,
    pub more_button_visible: bool,
    pub more_menu_count: usize,
    pub more_button_tab_focus: bool,
    pub header: GroupHeaderLayout,
}

/// Translation progress readout shown in the grid footer while translation mode is active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationProgress {
    pub visible: bool,
    pub translated: usize,
    pub total: usize,
    pub text: String,
    pub colour: Colour,
}

/// Per-tab state tracked by [`TranslationModeController`].
#[derive(Clone, Debug)]
pub struct TranslationTabHost {
    pub format: SubtitleFormat,
    pub preset: String,
    pub translation_mode: bool,
    pub asked_for_preset: bool,
    pub original_panel_open: bool,
    pub original_floating: bool,
    pub editor_floating: bool,
    pub original_tabbed_with_editor: bool,
    pub active_tab_is_original: bool,
    pub original_joined_floating_editor: bool,
    pub original_above_editor: bool,
    pub move_tags: bool,
    pub last_focused_field: FocusField,
    pub original_text: String,
    pub translated_text: String,
    pub original_open_changes: Vec<bool>,
}

impl TranslationTabHost {
    pub fn new(format: SubtitleFormat, translation_mode: bool) -> Self {
        let preset = if translation_mode {
            PRESET_TRANSLATION.to_owned()
        } else {
            PRESET_EDITING.to_owned()
        };
        Self {
            format,
            preset,
            translation_mode,
            asked_for_preset: false,
            original_panel_open: translation_mode,
            original_floating: false,
            editor_floating: false,
            original_tabbed_with_editor: false,
            active_tab_is_original: false,
            original_joined_floating_editor: false,
            original_above_editor: translation_mode,
            move_tags: false,
            last_focused_field: FocusField::Translated,
            original_text: String::new(),
            translated_text: String::new(),
            original_open_changes: Vec::new(),
        }
    }
}

/// Coordinates translation mode, the Original Text panel lifecycle, mode questions, Tab/Shift+Tab
/// focus crossing, tag/alignment targeting, and grid translation progress across document tabs.
pub struct TranslationModeController {
    tabs: Vec<TranslationTabHost>,
    active_tab: usize,
    active_window: ActiveWindow,
    question: Option<TranslationQuestionKind>,
    question_anchor: &'static str,
    theme: BuiltinTheme,
}

impl Default for TranslationModeController {
    fn default() -> Self {
        Self::new()
    }
}

impl TranslationModeController {
    pub fn new() -> Self {
        Self {
            tabs: vec![TranslationTabHost::new(SubtitleFormat::Ass, false)],
            active_tab: 0,
            active_window: ActiveWindow::Main,
            question: None,
            question_anchor: "layoutSwitcher",
            theme: BuiltinTheme::Dark,
        }
    }

    pub fn open_tab(
        &mut self,
        index: usize,
        format: SubtitleFormat,
        translation_mode: bool,
        original: &str,
        translated: &str,
    ) {
        while self.tabs.len() <= index {
            self.tabs
                .push(TranslationTabHost::new(SubtitleFormat::Ass, false));
        }
        let mut host = TranslationTabHost::new(format, translation_mode);
        host.original_text = original.to_owned();
        host.translated_text = translated.to_owned();
        self.tabs[index] = host;
        self.active_tab = index;
        self.question = None;
    }

    pub fn add_tab(&mut self) -> usize {
        self.tabs
            .push(TranslationTabHost::new(SubtitleFormat::Ass, false));
        self.tabs.len() - 1
    }

    pub fn select_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.question = None;
        self.active_tab = index;
        if self.tabs[index].original_panel_open {
            self.tabs[index].original_open_changes.push(true);
        }
    }

    pub fn tab(&self) -> &TranslationTabHost {
        &self.tabs[self.active_tab]
    }

    pub fn tab_mut(&mut self) -> &mut TranslationTabHost {
        &mut self.tabs[self.active_tab]
    }

    pub fn active_window(&self) -> ActiveWindow {
        self.active_window
    }

    pub fn set_active_window(&mut self, window: ActiveWindow) {
        self.active_window = window;
    }

    pub fn question(&self) -> Option<TranslationQuestionKind> {
        self.question
    }

    pub fn question_anchor(&self) -> &'static str {
        self.question_anchor
    }

    pub fn original_slot(&self) -> OriginalTextSlot {
        if self.tab().translation_mode && self.tab().original_panel_open {
            OriginalTextSlot::OriginalPanel
        } else {
            OriginalTextSlot::LineEditor
        }
    }

    pub fn original_read_only(&self) -> bool {
        self.original_slot() == OriginalTextSlot::OriginalPanel
    }

    pub fn inline_translation_buttons_active(&self) -> bool {
        self.tab().translation_mode && !self.tab().original_panel_open
    }

    pub fn editor_panel_title<'a>(&self, i18n: &'a I18n) -> std::borrow::Cow<'a, str> {
        if self.original_slot() == OriginalTextSlot::OriginalPanel {
            i18n.get("editor-line-editor-translated")
        } else {
            i18n.get("editor-line-editor-e316c392")
        }
    }

    pub fn original_frame_colours(&self) -> (Colour, Colour) {
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        (roles.background(), roles.line())
    }

    pub fn mode_action_enabled(&self) -> bool {
        self.tab().format == SubtitleFormat::Ass
    }

    pub fn apply_preset(&mut self, preset: &str) {
        let should_ask = {
            let t = self.tab_mut();
            t.preset = preset.to_owned();
            preset == PRESET_TRANSLATION
                && !t.translation_mode
                && t.format == SubtitleFormat::Ass
                && !t.asked_for_preset
        };
        if should_ask {
            self.question = Some(TranslationQuestionKind::TurnOnFromPreset);
            self.question_anchor = "layoutSwitcher";
        }
    }

    /// Answers the active preset-mode prompt (`true` = Turn on, `false` = Not now / Escape).
    pub fn answer_preset_question(&mut self, turn_on: bool) {
        if self.question != Some(TranslationQuestionKind::TurnOnFromPreset) {
            return;
        }
        self.question = None;
        let t = self.tab_mut();
        t.asked_for_preset = true;
        if turn_on {
            t.translation_mode = true;
            t.original_panel_open = true;
            t.original_above_editor = true;
        }
    }

    /// Menu command toggle: turns translation mode on immediately (keeping the current preset),
    /// or opens the confirmation dialog when turning off (activating the dialog window).
    pub fn trigger_mode_command(&mut self) -> bool {
        if !self.mode_action_enabled() {
            return false;
        }
        if !self.tab().translation_mode {
            let t = self.tab_mut();
            t.translation_mode = true;
            t.original_panel_open = true;
            t.original_above_editor = true;
            true
        } else {
            self.question = Some(TranslationQuestionKind::ConfirmTurnOff);
            self.active_window = ActiveWindow::OffConfirmDialog;
            true
        }
    }

    pub fn answer_off_confirm(&mut self, confirm_off: bool) {
        if self.question != Some(TranslationQuestionKind::ConfirmTurnOff) {
            return;
        }
        self.question = None;
        self.active_window = ActiveWindow::Main;
        if confirm_off {
            let t = self.tab_mut();
            t.translation_mode = false;
            t.original_panel_open = false;
            t.original_floating = false;
        }
    }

    /// Undoing the turn-on edit reverts translation mode directly without prompting.
    pub fn undo_turn_on_without_prompt(&mut self) {
        self.question = None;
        let t = self.tab_mut();
        t.translation_mode = false;
        t.original_panel_open = false;
        t.original_floating = false;
    }

    pub fn show_original_panel(&mut self) -> bool {
        if !self.tab().translation_mode {
            return false;
        }
        let t = self.tab_mut();
        t.original_panel_open = true;
        t.original_above_editor = true;
        if t.editor_floating {
            t.original_floating = true;
            t.original_joined_floating_editor = true;
        }
        true
    }

    pub fn can_place_original_panel(&self) -> bool {
        self.tab().translation_mode
    }

    pub fn close_original_panel(&mut self) {
        let t = self.tab_mut();
        t.original_panel_open = false;
        t.original_floating = false;
        t.original_joined_floating_editor = false;
    }

    pub fn set_original_floating(&mut self, floating: bool) {
        if !self.tab().original_panel_open {
            return;
        }
        self.tab_mut().original_floating = floating;
        if floating {
            self.tab_mut().original_tabbed_with_editor = false;
        }
    }

    pub fn set_editor_floating(&mut self, floating: bool) {
        self.tab_mut().editor_floating = floating;
    }

    pub fn tab_original_with_editor(&mut self) -> bool {
        if !self.tab().translation_mode || !self.tab().original_panel_open {
            return false;
        }
        let t = self.tab_mut();
        t.original_floating = false;
        t.original_tabbed_with_editor = true;
        t.active_tab_is_original = true;
        true
    }

    pub fn focus_field(&mut self, field: FocusField) {
        self.tab_mut().last_focused_field = field;
        match field {
            FocusField::Original => {
                if self.tab().original_floating {
                    self.active_window = ActiveWindow::FloatingOriginal;
                } else {
                    self.active_window = ActiveWindow::Main;
                }
                if self.tab().original_tabbed_with_editor {
                    self.tab_mut().active_tab_is_original = true;
                }
            }
            FocusField::Translated => {
                if self.tab().editor_floating {
                    self.active_window = ActiveWindow::FloatingEditor;
                } else {
                    self.active_window = ActiveWindow::Main;
                }
                if self.tab().original_tabbed_with_editor {
                    self.tab_mut().active_tab_is_original = false;
                }
            }
            FocusField::Other => {}
        }
    }

    /// Handles Tab / Shift+Tab crossing between Original and Translated fields across docks,
    /// tabbed groups, and floating windows without inserting tab characters into either field.
    pub fn handle_tab_navigation(&mut self, shift: bool) -> FocusField {
        let next = match (self.tab().last_focused_field, shift) {
            (FocusField::Original, false) => FocusField::Translated,
            (FocusField::Translated, true) => FocusField::Original,
            (other, _) => other,
        };
        self.focus_field(next);
        next
    }

    /// Simulates typing a key into the focused field; ignored when Original is read-only.
    pub fn type_char(&mut self, ch: char) -> bool {
        match self.tab().last_focused_field {
            FocusField::Original => {
                if self.original_read_only() {
                    return false;
                }
                self.tab_mut().original_text.push(ch);
                true
            }
            FocusField::Translated => {
                self.tab_mut().translated_text.push(ch);
                true
            }
            FocusField::Other => false,
        }
    }

    /// Applies an inline formatting tag button (e.g. `{\b1}`): always targets Translated while
    /// Original is hosted in its own panel, or whichever field was focused last inside LineEditor.
    pub fn apply_tag_button(&mut self, tag: &str) {
        let target_original = self.original_slot() == OriginalTextSlot::LineEditor
            && self.tab().last_focused_field == FocusField::Original;
        if target_original {
            let t = self.tab_mut();
            t.original_text = format!("{tag}{}", t.original_text);
        } else {
            let t = self.tab_mut();
            t.translated_text = format!("{tag}{}", t.translated_text);
        }
    }

    pub fn paste_all_to_translation(&mut self) {
        let orig = self.tab().original_text.clone();
        self.tab_mut().translated_text = orig;
    }

    /// Toggling Moving Tags moves focus to the Translated field in the main window (raising the
    /// Editor tab when tabbed with Original).
    pub fn set_move_tags(&mut self, on: bool) {
        self.tab_mut().move_tags = on;
        if on {
            self.focus_field(FocusField::Translated);
        }
    }

    /// Choosing an alignment tag when Translated is empty routes focus to the floating Original
    /// window so the user sees the original line's tag placement.
    pub fn choose_alignment(&mut self) {
        if self.tab().translated_text.is_empty() && self.tab().original_panel_open {
            self.focus_field(FocusField::Original);
        }
    }

    /// Computes placeholder text for an untranslated line, incorporating the current Paste All
    /// hotkey binding when bound.
    pub fn untranslated_placeholder(&self, hotkeys: &HotkeyMap, i18n: &I18n) -> String {
        let keys = self.paste_all_shortcut_text(hotkeys);
        if !keys.is_empty() {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(keys));
            i18n.format("translation-type-the-translation-pastes-the", &args)
        } else {
            i18n.get("translation-type-the-translation").into_owned()
        }
    }

    /// Computes grid translation progress (`translated` of `total` non-comment lines).
    pub fn grid_progress(
        &self,
        session: &DocumentSession,
        model: &LineTableModel,
        i18n: &I18n,
    ) -> TranslationProgress {
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        if !self.tab().translation_mode {
            return TranslationProgress {
                visible: false,
                translated: 0,
                total: 0,
                text: String::new(),
                colour: roles.muted(),
            };
        }
        let total = model.row_count();
        let untranslated = (0..total).filter(|&r| model.is_untranslated(r)).count();
        let translated = total.saturating_sub(untranslated);
        let _ = session;
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(translated));
        args.set("count", FluentValue::from(total));
        TranslationProgress {
            visible: true,
            translated,
            total,
            text: i18n.format("grid-of-line-s-translated", &args),
            colour: roles.muted(),
        }
    }

    /// Computes whether the Original Text header toolbar fits expanded or folds into `More options`.
    pub fn original_toolbar_layout(&self, header_width: f32) -> OriginalToolbarLayout {
        let descriptor = PanelHeaderDescriptor::with_toolbar(
            ToolbarSpec::new("originalTextButtons", ORIGINAL_TOOLBAR_FULL_WIDTH)
                .with_folded_width(ORIGINAL_TOOLBAR_FOLDED_WIDTH),
        );
        let tabs = [TabMeasurement::new("Original", "Original", 56.0)];
        let header = compute_group_header_layout(&tabs, 0, &descriptor, header_width);
        let folded = header.toolbar_room < ORIGINAL_TOOLBAR_FULL_WIDTH;
        OriginalToolbarLayout {
            folded,
            buttons_visible: !folded && header.toolbar_visible,
            more_button_visible: folded,
            more_menu_count: 6,
            more_button_tab_focus: true,
            header,
        }
    }

    pub fn more_button_label<'a>(&self, i18n: &'a I18n) -> std::borrow::Cow<'a, str> {
        i18n.get("workspace-more-options")
    }

    pub fn paste_all_shortcut_text(&self, hotkeys: &HotkeyMap) -> String {
        let Some(id) = hotkey_id_of("EDITBOX_PASTE_ALL_TO_TRANSLATION") else {
            return String::new();
        };
        let Some(binding) = hotkeys.get(&HotkeyKey {
            id,
            window: HotkeyWindow::Editor,
        }) else {
            return String::new();
        };
        if binding.accel.is_empty() {
            String::new()
        } else {
            display_shortcut(&binding.accel)
        }
    }

    pub fn arrangement_rects(
        &self,
        width: f32,
        height: f32,
    ) -> (Option<PanelRect>, Option<PanelRect>) {
        let arr = PresetArrangement::for_preset(&self.tab().preset, width, height);
        (
            arr.rects.get("Original").copied(),
            arr.rects.get("Editor").copied(),
        )
    }

    pub fn distinct_open_ids(&self, session: &DocumentSession) -> BTreeSet<LineId> {
        session.document().lines().map(|l| l.id).collect()
    }
}
