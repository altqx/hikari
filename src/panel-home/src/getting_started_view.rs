use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use gpui::accesskit::{Role, Toggled};
use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, ClickEvent, Context, ElementId,
    Entity, FocusHandle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeystrokeEvent, MouseButton, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, TextRun,
    UnderlineStyle, Window, div, img, prelude::FluentBuilder as _, px,
};
use hikari_i18n::{FluentArgs, native_name};
use hikari_onboarding::{
    GETTING_STARTED_DONE, GETTING_STARTED_SETTINGS, getting_started_page_of,
    getting_started_page_settings, getting_started_state,
};
use hikari_settings::{
    MemoryStorage, OptionsLists, OptionsState, OutputDeviceChoice, OutputDeviceKind, SettingValue,
    Settings, UserFolder, UserFolderEnv, WindowId, commit_options_dialog, ids,
};
use hikari_settings_import::SharedMacroProblemFn;
use hikari_shell::widgets::icon;
use hikari_shell::window_frame::{Desktop, uses_system_title_bar};
use hikari_shell::{
    CommandRegistry, DialogAction, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle,
    LayoutDirection, LocaleDirectionExt as _, Modality, SettingsHandle, active_theme,
    builtin_theme_title, colour_to_rgba, dialog_text_size, open_dialog_window, set_active_theme,
    text_direction, text_tooltip, theme_pair_setting,
};
use hikari_theme::{
    BuiltinTheme, ColourTheme, HikariTheme, IconBridge, ResolvedTheme, ThemeMetrics, ThemeName,
    TypeRole, UiFont, UiFontStyled as _, accent_choice_for, colour_themes, effective_colour_theme,
    picks_from_settings, resolve,
};

mod bring_over;

use bring_over::BringOver;
use hikari_shell::controls::{
    BODY_TEXT, Button, CheckBox, ComboBox, ControlColours, FieldLook, FooterRole, LinkButton,
    ScrollBar, Segment, SegmentedButtons, SpinBox, SpinBoxEvent, control_focus, field_frame,
    focus_outline, footer_order, pressable, tab_focused,
};

use crate::home_view::direction;

fn margin_start<E: gpui::Styled>(e: E, amount: f32, cx: &App) -> E {
    match direction(cx) {
        LayoutDirection::Ltr => e.ml(px(amount)),
        LayoutDirection::Rtl => e.mr(px(amount)),
    }
}

fn padding_start<E: gpui::Styled>(e: E, amount: f32, cx: &App) -> E {
    match direction(cx) {
        LayoutDirection::Ltr => e.pl(px(amount)),
        LayoutDirection::Rtl => e.pr(px(amount)),
    }
}

const BODY_WIDTH: f32 = 860.0;
const BODY_HEIGHT: f32 = 535.0;
const STEPS_WIDTH: f32 = 210.0;
pub const SAMPLE_FRAME_WIDTH: f32 = 420.0;
pub const SAMPLE_FRAME_HEIGHT: f32 = 118.0;
const LABEL_COLUMN: f32 = 110.0;
const THEME_CARD_HEIGHT: f32 = 117.0;
const THEME_CARD_PADDING: f32 = 6.0;
const VIDEO_BLOCK: gpui::Rgba = gpui::Rgba {
    r: 0x0B as f32 / 255.0,
    g: 0x0E as f32 / 255.0,
    b: 0x12 as f32 / 255.0,
    a: 1.0,
};
const VIDEO_INK: gpui::Rgba = gpui::Rgba {
    r: 0xC8 as f32 / 255.0,
    g: 0xCE as f32 / 255.0,
    b: 0xD4 as f32 / 255.0,
    a: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Page {
    Language,
    Import,
    Look,
    Layout,
    Media,
    Editing,
    Ai,
    Updates,
    Ready,
}

impl Page {
    fn step(self) -> &'static str {
        match self {
            Self::Language => "getting-started-welcome",
            Self::Import => "getting-started-bring-over",
            Self::Look => "getting-started-look",
            Self::Layout => "getting-started-how-you-work",
            Self::Media => "getting-started-video-and-audio",
            Self::Editing => "getting-started-editing",
            Self::Ai => "getting-started-ai",
            Self::Updates => "getting-started-updates-and-privacy",
            Self::Ready => "getting-started-ready",
        }
    }

    fn later(self) -> Option<(&'static str, Option<&'static str>)> {
        match self {
            Self::Language => Some((
                "getting-started-later-settings-general-language",
                Some("program.language"),
            )),
            Self::Import => Some((
                "getting-started-later-settings-general-import-settings",
                None,
            )),
            Self::Look => Some((
                "getting-started-later-settings-appearance",
                Some("appearance.theme"),
            )),
            Self::Layout => Some(("getting-started-later-view-layout-or-the", None)),
            Self::Media => Some((
                "getting-started-later-settings-video-and-settings",
                Some("video.subtitleProvider"),
            )),
            Self::Editing => Some((
                "getting-started-later-settings-general-saving-and",
                Some("autosave.maxFiles"),
            )),
            Self::Ai => Some(("getting-started-later-settings-ai", Some("ai.off"))),
            Self::Updates => Some((
                "getting-started-later-settings-updates-and-privacy",
                Some("updater.checkForStable"),
            )),
            Self::Ready => None,
        }
    }
}

/// The layout presets offered on "How do you mostly work?", by Qt preset name.
pub const GETTING_STARTED_LAYOUTS: [&str; 6] = [
    "",
    "Translation",
    "Timing",
    "Typesetting",
    "Karaoke",
    "fullScreen",
];

const LAYOUT_TEXT: [(&str, &str); 6] = [
    (
        "getting-started-editing",
        "getting-started-video-audio-the-line-editor",
    ),
    (
        "getting-started-translate",
        "getting-started-the-original-text-above-your",
    ),
    (
        "getting-started-time",
        "getting-started-audio-across-the-top-for",
    ),
    (
        "getting-started-typeset",
        "getting-started-a-large-video-with-the",
    ),
    (
        "getting-started-karaoke",
        "getting-started-the-template-editor-beside-the",
    ),
    (
        "getting-started-full-screen",
        "getting-started-just-the-picture-and-a",
    ),
];

const GRAMMAR_CHOICES: [&str; 5] = [
    "getting-started-off",
    "getting-started-english-us",
    "getting-started-english-uk",
    "getting-started-english-canada",
    "getting-started-english-australia",
];

const THEMES_PER_ROW: usize = 4;
const OWN_ICONS: &str = "hikarisub";

/// How the dialog closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GettingStartedOutcome {
    /// Finish: `layout` is one of [`GETTING_STARTED_LAYOUTS`]; `setting_shown` is the setting a "Later" link asked for.
    Finished {
        layout: &'static str,
        ai_on: bool,
        setting_shown: Option<String>,
        /// The pages whose settings Finish changed, by `getting_started_page_of`.
        pages_changed: BTreeSet<&'static str>,
    },
    /// Skip setup; `due` when this was the first start.
    Skipped { due: bool },
}

/// What the host passes in when opening Getting started.
pub struct GettingStartedSetup {
    pub due: bool,
    pub desktop: Desktop,
    pub output_devices: Vec<OutputDeviceChoice>,
    pub dictionaries: Vec<(String, String)>,
    pub renderers: Vec<String>,
    pub renderer_labels: Vec<String>,
    /// Why an imported macro shortcut would run nothing; `None` when it works.
    pub macro_problem: SharedMacroProblemFn,
    pub open_anything_keys: String,
    pub sample_frames: Vec<Option<std::sync::Arc<gpui::RenderImage>>>,
    pub sample_spelling: SampleSpellingMarks,
}

/// Misspelt byte ranges of a sample line checked with one dictionary symbol.
pub type SampleSpellingMarks = Box<dyn FnMut(&str, &str) -> Vec<Range<usize>>>;

/// Opens Qt's `GettingStartedDialog` over `window`; `on_outcome` runs in `window` once it closes.
pub fn open_getting_started(
    setup: GettingStartedSetup,
    on_outcome: impl Fn(GettingStartedOutcome, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| GettingStartedView::new(setup, cx));
    let next_focus = view.read(cx).next_focus.clone();
    let next = view.clone();
    let closed = view.clone();
    let on_closed: DialogAction = Rc::new(move |window, cx| {
        let outcome = closed.update(cx, |this, cx| this.outcome(cx));
        on_outcome(outcome, window, cx);
    });
    let spec = DialogWindowSpec {
        modality: Modality::Window,
        resizable: true,
        flush: true,
        footer_rule: true,
        smallest_width: Some(px(760.0)),
        smallest_height: Some(px(560.0)),
        default_button: Some(next_focus),
        on_enter: Some(Rc::new(move |_, cx| {
            next.update(cx, |this, cx| this.next(cx));
        })),
        on_accept: Some(on_closed.clone()),
        on_reject: Some(on_closed),
        ..DialogWindowSpec::new("gettingStarted", tr("getting-started-getting-started", cx))
    };
    let Some(dialog) = open_dialog_window(window, cx, view.clone(), spec) else {
        eprintln!("getting started: the window has no dialog host");
        return;
    };
    view.update(cx, |this, _| this.dialog = Some(dialog));
}

pub struct GettingStartedView {
    dialog: Option<DialogWindowHandle>,
    next_focus: FocusHandle,
    steps_focus: FocusHandle,
    languages_focus: FocusHandle,
    languages_scroll: ScrollHandle,
    page_scrolls: BTreeMap<Page, ScrollHandle>,
    autosave_files: Option<(Entity<SpinBox>, Subscription)>,
    _shortcuts: Subscription,
    pages: Vec<Page>,
    page: usize,
    visited: BTreeSet<Page>,
    values: OptionsState,
    opened: OptionsState,
    touched: BTreeSet<String>,
    dictionary_chosen_by_user: bool,
    lists: OptionsLists,
    renderer_labels: Vec<String>,
    sample_frames: Vec<Option<std::sync::Arc<gpui::RenderImage>>>,
    sample_spelling: RefCell<SampleSpellingMarks>,
    sample_marks: RefCell<Option<(String, Vec<Range<usize>>)>>,
    device_labels: Vec<String>,
    devices_looking: bool,
    devices_stale: Arc<AtomicBool>,
    imported: Option<BringOver>,
    importing: bool,
    layout: usize,
    desktop: Desktop,
    open_anything_keys: String,
    start_language: String,
    start_theme: Option<(String, ResolvedTheme)>,
    user_folder: PathBuf,
    finished: Option<GettingStartedOutcome>,
    due: bool,
}

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_with(id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).format(id, args)
}

fn theme_name(theme: &ColourTheme, cx: &App) -> String {
    match &theme.name {
        ThemeName::BuiltIn(theme) => tr(builtin_theme_title(*theme), cx),
        ThemeName::Plugin { title, .. } => title.clone(),
    }
}

fn accent_name(title: &str, cx: &App) -> String {
    let id = format!("options-{}", title.to_lowercase().replace(' ', "-"));
    cx.global::<I18nHandle>()
        .0
        .read(cx)
        .try_get(&id)
        .map_or_else(|| title.to_owned(), |s| s.into_owned())
}

impl GettingStartedView {
    fn new(setup: GettingStartedSetup, cx: &mut Context<Self>) -> Self {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let start_language = i18n.language().to_owned();
        let mut language_tags = vec![String::new()];
        language_tags.extend(i18n.runtime().available_languages().iter().cloned());
        let language_names = language_tags
            .iter()
            .map(|tag| native_name(tag).unwrap_or(tag).to_owned())
            .collect();
        let lists = OptionsLists {
            language_tags,
            language_names,
            dictionary_symbols: setup.dictionaries.iter().map(|d| d.0.clone()).collect(),
            dictionary_names: setup.dictionaries.iter().map(|d| d.1.clone()).collect(),
            renderers: setup.renderers.clone(),
            output_devices: setup.output_devices,
            find_language: Some(Box::new(|tag: &str| {
                native_name(tag).unwrap_or(tag).to_owned()
            })),
            ..OptionsLists::default()
        };

        let live = live_copy(cx);
        let user_folder = UserFolder::locate(&UserFolderEnv::current())
            .root()
            .to_path_buf();
        let imported = BringOver::discover(&user_folder, &setup.renderers, setup.macro_problem, cx);
        let opened = getting_started_state(&live, &lists, &BTreeMap::new());
        let mut pages = vec![Page::Language];
        if imported.is_some() {
            pages.push(Page::Import);
        }
        pages.extend([
            Page::Look,
            Page::Layout,
            Page::Media,
            Page::Editing,
            Page::Ai,
            Page::Updates,
            Page::Ready,
        ]);
        let start_theme = HikariTheme::try_global(cx).map(|t| (t.id.clone(), t.resolved));
        Self {
            dialog: None,
            next_focus: cx.focus_handle().tab_stop(true).tab_index(1),
            steps_focus: cx.focus_handle().tab_stop(true),
            languages_focus: cx.focus_handle().tab_stop(true),
            languages_scroll: ScrollHandle::new(),
            page_scrolls: BTreeMap::new(),
            autosave_files: None,
            _shortcuts: cx.observe_keystrokes(Self::on_shortcut),
            pages,
            page: 0,
            visited: BTreeSet::from([Page::Language]),
            values: opened.clone(),
            opened,
            touched: BTreeSet::new(),
            dictionary_chosen_by_user: false,
            importing: imported.is_some(),
            imported,
            lists,
            renderer_labels: setup.renderer_labels,
            sample_frames: setup.sample_frames,
            sample_spelling: RefCell::new(setup.sample_spelling),
            sample_marks: RefCell::new(None),
            device_labels: Vec::new(),
            devices_looking: false,
            devices_stale: outputs_changed_flag(cx),
            layout: 0,
            desktop: setup.desktop,
            open_anything_keys: setup.open_anything_keys,
            start_language,
            start_theme,
            user_folder,
            finished: None,
            due: setup.due,
        }
    }

    fn page_id(&self) -> Page {
        self.pages[self.page]
    }

    fn last_page(&self) -> bool {
        self.page + 1 == self.pages.len()
    }

    fn int(&self, id: &str) -> i64 {
        match self.values.get(id) {
            Some(SettingValue::Int(v)) => *v,
            _ => -1,
        }
    }

    fn flag(&self, id: &str) -> Option<bool> {
        match self.values.get(id) {
            Some(SettingValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    /// Qt's `loadOutputDevices`: the devices listed off the UI thread, "Looking for devices…" until then.
    fn load_output_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.devices_stale.swap(false, Ordering::Relaxed) && !self.devices_looking {
            return;
        }
        let Ok(choices) = CommandRegistry::dispatch_global(
            AUDIO_OUTPUT_CHOICES,
            &serde_json::json!({}),
            Some(window),
            cx,
        ) else {
            self.devices_looking = false;
            return;
        };
        self.devices_looking = choices["looking"] == true;
        if self.devices_looking {
            return;
        }
        let labels = json_strings(&choices["labels"]);
        let ids = json_strings(&choices["ids"]);
        let names = json_strings(&choices["names"]);
        if labels.is_empty() || ids.len() != labels.len() || names.len() != labels.len() {
            return;
        }
        let devices = ids
            .into_iter()
            .zip(names)
            .enumerate()
            .map(|(row, (id, name))| OutputDeviceChoice {
                kind: if row == 0 {
                    OutputDeviceKind::SystemDefault
                } else {
                    OutputDeviceKind::Device
                },
                id,
                name,
            })
            .collect();
        self.device_labels = labels;
        self.replace_output_devices(devices, choices["index"].as_i64().unwrap_or(0));
    }

    fn replace_output_devices(&mut self, devices: Vec<OutputDeviceChoice>, saved_row: i64) {
        const SETTING: &str = "audio.outputDevice";
        let row = usize::try_from(self.int(SETTING))
            .ok()
            .filter(|_| self.touched.contains(SETTING))
            .and_then(|picked| self.lists.output_devices.get(picked))
            .and_then(|picked| devices.iter().position(|device| device.id == picked.id));
        if row.is_none() {
            self.touched.remove(SETTING);
        }
        let row = row.map_or(saved_row, |row| row as i64);
        self.values.insert(SETTING.into(), SettingValue::Int(row));
        self.lists.output_devices = devices;
    }

    fn text(&self, id: &str) -> String {
        match self.values.get(id) {
            Some(SettingValue::Text(v)) => v.clone(),
            _ => String::new(),
        }
    }

    fn list(&self, id: &str) -> Vec<String> {
        match self.values.get(id) {
            Some(SettingValue::List(v)) => v.clone(),
            _ => Vec::new(),
        }
    }

    fn turns_ai_on(&self) -> bool {
        self.flag("ai.off") == Some(false)
            && self.opened.get("ai.off") != Some(&SettingValue::Bool(false))
    }

    fn staged_theme(&self, cx: &App) -> ColourTheme {
        effective_colour_theme(
            &colour_themes(cx),
            &self.text("appearance.theme"),
            self.flag("appearance.followSystem") == Some(true),
            self.start_theme
                .as_ref()
                .map(|(_, theme)| theme.theme_type.is_dark()),
            |side| self.text(theme_pair_setting(side)),
        )
    }

    fn resolved(&self, theme: &ColourTheme) -> ResolvedTheme {
        let picks = picks_from_settings(
            &theme.id,
            &self.list("appearance.accents"),
            &self.list("appearance.colours"),
        );
        resolve(&theme.file, &picks)
    }

    fn chosen_accent(&self, theme: &ColourTheme) -> String {
        accent_choice_for(&self.list("appearance.accents"), &theme.id, &theme.file)
    }

    fn icon_choices(&self, cx: &App) -> (Vec<(String, String)>, usize) {
        let own = (
            OWN_ICONS.to_owned(),
            tr("getting-started-hikarisub-built-in", cx),
        );
        let packs = IconBridge::try_global(cx)
            .map(|icons| icons.plugin_themes())
            .unwrap_or_default();
        let choices: Vec<_> = std::iter::once(own)
            .chain(
                packs
                    .into_iter()
                    .map(|(id, title, plugin)| (id, format!("{title} — {plugin}"))),
            )
            .collect();
        let staged = self.text("appearance.iconTheme");
        let chosen = choices.iter().position(|(id, _)| *id == staged);
        (choices, chosen.unwrap_or(0))
    }

    fn put(&mut self, setting: &str, value: SettingValue, cx: &mut Context<Self>) {
        self.values.insert(setting.to_owned(), value);
        self.touched.insert(setting.to_owned());
        self.preview(Some(setting), cx);
        cx.notify();
    }

    fn preview(&self, setting: Option<&str>, cx: &mut App) {
        if setting.is_none_or(|s| s.starts_with("appearance.")) {
            let theme = self.staged_theme(cx);
            let resolved = self.resolved(&theme);
            set_active_theme(theme.id, resolved, cx);
            preview_icons(Some(&self.text("appearance.iconTheme")), cx);
        }
        if setting.is_none_or(|s| s == "program.language") {
            let index = self.int("program.language").max(0) as usize;
            let tag = self
                .lists
                .language_tags
                .get(index)
                .cloned()
                .unwrap_or_default();
            preview_language(&tag, cx);
            if let Some(dialog) = &self.dialog {
                dialog.set_title(tr("getting-started-getting-started", cx), cx);
            }
        }
    }

    fn end_preview(&self, cx: &mut App) {
        if let Some((id, resolved)) = self.start_theme.clone() {
            set_active_theme(id, resolved, cx);
        }
        preview_icons(None, cx);
        preview_language(&self.start_language, cx);
    }

    fn fill_from_import(&mut self, cx: &mut Context<Self>) {
        let from = match (&self.imported, self.importing) {
            (Some(imported), true) => {
                let chosen = imported.review.read(cx).importer().chosen_values();
                getting_started_state(&live_copy(cx), &self.lists, &chosen)
            }
            _ => self.opened.clone(),
        };
        for (id, value) in from {
            if !self.touched.contains(&id) {
                self.values.insert(id, value);
            }
        }
        self.preview(None, cx);
    }

    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.pages.len() || index == self.page {
            return;
        }
        self.take_typed_number(cx);
        if self.page_id() == Page::Import {
            self.fill_from_import(cx);
        }
        self.page = index;
        self.visited.insert(self.page_id());
        cx.notify();
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.last_page() {
            self.finish(None, cx);
        } else {
            self.go_to(self.page + 1, cx);
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.page > 0 {
            self.go_to(self.page - 1, cx);
        }
    }

    fn finish(&mut self, setting_shown: Option<String>, cx: &mut Context<Self>) {
        self.take_typed_number(cx);
        if self.page_id() == Page::Import {
            self.fill_from_import(cx);
        }
        if self.finished.is_some() {
            return;
        }
        if self.importing
            && let Some(bring) = self.imported.as_mut()
            && !bring.import(&getting_started_page_settings(&self.values), cx)
        {
            if let Some(page) = self.pages.iter().position(|p| *p == Page::Import) {
                self.page = page;
            }
            cx.notify();
            return;
        }
        let ai_on = self.turns_ai_on();
        let mut pages_changed: BTreeSet<_> = self
            .commit(cx)
            .iter()
            .map(|id| getting_started_page_of(id))
            .collect();
        if self.importing && self.imported.is_some() {
            pages_changed.insert("import");
        }
        self.finished = Some(GettingStartedOutcome::Finished {
            layout: GETTING_STARTED_LAYOUTS[self.layout],
            ai_on,
            setting_shown,
            pages_changed,
        });
        self.end_preview(cx);
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::WORKSPACE_GETTING_STARTED, GETTING_STARTED_DONE, cx);
            });
        }
        if let Some(dialog) = &self.dialog {
            dialog.accept(cx);
        }
    }

    fn skip(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = &self.dialog {
            dialog.reject(cx);
        }
    }

    fn outcome(&mut self, cx: &mut Context<Self>) -> GettingStartedOutcome {
        if let Some(finished) = self.finished.take() {
            return finished;
        }
        self.end_preview(cx);
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::WORKSPACE_GETTING_STARTED, GETTING_STARTED_DONE, cx);
            });
        }
        GettingStartedOutcome::Skipped { due: self.due }
    }

    fn commit(&self, cx: &mut App) -> BTreeSet<String> {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
            return BTreeSet::new();
        };
        let mut scratch = live_copy(cx);
        let chosen = getting_started_page_settings(&self.values);
        let state: OptionsState = self
            .values
            .iter()
            .filter(|(id, _)| chosen.contains(id.as_str()))
            .map(|(id, value)| (id.clone(), value.clone()))
            .collect();
        let mut written: BTreeSet<String> =
            commit_options_dialog(&mut scratch, &self.lists, &state)
                .into_iter()
                .collect();
        for (id, value) in &state {
            if id.starts_with("appearance.") && !written.contains(id) && scratch.value(id) != *value
            {
                let _ = scratch.set(id, value.clone());
                written.insert(id.clone());
            }
        }
        settings.update(cx, |s, cx| {
            for id in &written {
                let _ = s.set(id, scratch.value(id), cx);
            }
        });
        written
    }

    fn choose(&mut self, setting: &'static str, index: usize, cx: &mut Context<Self>) {
        if setting == "editor.dictionaryLanguage" {
            self.dictionary_chosen_by_user = true;
        }
        self.put(setting, SettingValue::Int(index as i64), cx);
    }

    fn choose_language(&mut self, index: usize, cx: &mut Context<Self>) {
        self.languages_scroll.scroll_to_item(index);
        if self.int("program.language") != index as i64 {
            self.autosave_files = None;
            self.sync_dictionary_for_language(index);
            self.put("program.language", SettingValue::Int(index as i64), cx);
        }
    }

    fn sync_dictionary_for_language(&mut self, language_index: usize) {
        if self.dictionary_chosen_by_user {
            return;
        }
        let Some(tag) = self.lists.language_tags.get(language_index) else {
            return;
        };
        let Some(dict_index) = best_matching_dictionary(tag, &self.lists.dictionary_symbols) else {
            return;
        };
        let dict_value = dict_index as i64;
        self.touched.insert("editor.dictionaryLanguage".to_owned());
        if self.int("editor.dictionaryLanguage") != dict_value {
            self.values.insert(
                "editor.dictionaryLanguage".to_owned(),
                SettingValue::Int(dict_value),
            );
            *self.sample_marks.borrow_mut() = None;
        }
    }

    /// Takes a number that is still being typed, as leaving the field would.
    fn take_typed_number(&mut self, cx: &mut Context<Self>) {
        let typed = self
            .autosave_files
            .as_ref()
            .filter(|_| self.page_id() == Page::Editing)
            .and_then(|(field, _)| field.read(cx).typed_value(cx));
        if let Some(value) = typed.filter(|&value| value != self.int(AUTOSAVE_FILES)) {
            self.put(AUTOSAVE_FILES, SettingValue::Int(value), cx);
        }
    }

    fn on_shortcut(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let own_window = self.dialog.as_ref().and_then(|dialog| dialog.window(cx));
        if own_window != Some(window.window_handle()) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "pagedown" if modifiers.control => self.go_to(self.page + 1, cx),
            "pageup" if modifiers.control => self.back(cx),
            "left" if modifiers.alt => self.back(cx),
            _ => {}
        }
    }

    fn on_steps_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.back(cx),
            "down" => self.go_to(self.page + 1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_languages_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let step = match event.keystroke.key.as_str() {
            "up" => -1,
            "down" => 1,
            _ => return,
        };
        let last = self.lists.language_names.len() as i64 - 1;
        let index = (self.int("program.language").max(0) + step).clamp(0, last);
        self.choose_language(index as usize, cx);
        cx.stop_propagation();
    }
}

const AUTOSAVE_FILES: &str = "autosave.maxFiles";
const FEWEST_AUTOSAVE_FILES: i64 = 2;
const MOST_AUTOSAVE_FILES: i64 = 1_000_000;
/// Space around a page's controls, so its scroll area doesn't cut their focus frames.
const FOCUS_ROOM: f32 = 3.0;
const SCROLL_BAR_ROOM: f32 = 12.0;
const AUDIO_OUTPUT_CHOICES: &str = "AUDIO_OUTPUT_CHOICES";
const AUDIO_OUTPUTS_CHANGED: &str = "AUDIO_OUTPUTS_CHANGED";

fn outputs_changed_flag(cx: &mut App) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(true));
    let weak: Weak<AtomicBool> = Arc::downgrade(&flag);
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.add_observer(move |id, _, _| {
                if id == AUDIO_OUTPUTS_CHANGED
                    && let Some(flag) = weak.upgrade()
                {
                    flag.store(true, Ordering::Relaxed);
                }
            });
        });
    }
    flag
}

fn json_strings(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|v| v.as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn live_copy(cx: &App) -> Settings<MemoryStorage> {
    let mut copy = Settings::new(MemoryStorage::default());
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        let live = settings.0.read(cx);
        for &id in GETTING_STARTED_SETTINGS
            .iter()
            .chain(&["audio.outputDeviceName"])
        {
            let _ = copy.set(id, live.value(id, WindowId::YOURS));
        }
    }
    copy
}

fn preview_icons(theme: Option<&str>, cx: &mut App) {
    let Some(icons) = IconBridge::try_global(cx) else {
        return;
    };
    let before = icons.generation();
    icons.set_preview_icon_theme(theme);
    if icons.generation() != before {
        cx.refresh_windows();
    }
}

fn preview_language(tag: &str, cx: &mut App) {
    let i18n = cx.global::<I18nHandle>().0.clone();
    if i18n.read(cx).language() != tag {
        i18n.update(cx, |i18n, cx| {
            i18n.set_language(tag, cx);
        });
    }
}

fn muted_text(text: impl Into<gpui::SharedString>, reference: f32, cx: &App) -> gpui::Div {
    div()
        .text_size(dialog_text_size(reference, cx))
        .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
        .child(text.into())
}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

impl GettingStartedView {
    fn render_steps(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let total = self.pages.len();
        let rows = self
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let current = index == self.page;
                let done = !current && self.visited.contains(page);
                let (circle, circle_ink) = if current {
                    (Some(roles.accent()), roles.on_accent())
                } else if done {
                    (Some(roles.raised()), roles.text())
                } else {
                    (None, roles.muted())
                };
                let mut name_args = FluentArgs::new();
                name_args.set("arg1", (index + 1).to_string());
                name_args.set("arg2", total.to_string());
                name_args.set("arg3", tr(page.step(), cx));
                let mut name = tr_with("getting-started-step-of-edee6b0e", &name_args, cx);
                if current || done {
                    let state = if current {
                        "getting-started-current"
                    } else {
                        "getting-started-done"
                    };
                    name = format!("{name}, {}", tr(state, cx));
                }
                div()
                    .id(("getting-started-step", index))
                    .role(Role::ListItem)
                    .aria_label(name)
                    .aria_selected(current)
                    .flex()
                    .flex_row_for(direction(cx))
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(30.0))
                    .px(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .when(current, |d| d.bg(colour_to_rgba(roles.select())))
                    .when(!current, |d| {
                        d.hover(|s| s.bg(colour_to_rgba(roles.hover())))
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(index, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_row_for(direction(cx))
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded_full()
                            .when_some(circle, |d, c| d.bg(colour_to_rgba(c)))
                            .when(circle.is_none(), |d| {
                                d.border_1().border_color(colour_to_rgba(roles.line()))
                            })
                            .text_size(dialog_text_size(10.0, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colour_to_rgba(circle_ink))
                            .when(done, |d| {
                                d.children(icon("commit", 12.0, circle_ink, circle_ink, window, cx))
                            })
                            .when(!done, |d| d.child((index + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colour_to_rgba(if current || done {
                                roles.text()
                            } else {
                                roles.muted()
                            }))
                            .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(tr(page.step(), cx)),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(STEPS_WIDTH))
            .h_full()
            .bg(colour_to_rgba(roles.panel()))
            .map(|d| match direction(cx) {
                LayoutDirection::Ltr => d.border_r_1(),
                LayoutDirection::Rtl => d.border_l_1(),
            })
            .border_color(colour_to_rgba(roles.line()))
            .px(px(14.0))
            .py(px(10.0))
            .child(
                div()
                    .id("getting-started-steps")
                    .role(Role::List)
                    .aria_label(tr("getting-started-steps", cx))
                    .track_focus(&self.steps_focus)
                    .on_key_down(cx.listener(Self::on_steps_key))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .children(rows),
            )
            .into_any_element()
    }

    fn render_check(
        &self,
        id: &'static str,
        setting: &'static str,
        label: String,
        checked: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_toggle(
            id,
            label,
            checked,
            enabled,
            move |this, cx| {
                let next = this.flag(setting) != Some(true);
                this.put(setting, SettingValue::Bool(next), cx);
            },
            cx,
        )
    }

    fn render_toggle(
        &self,
        id: &'static str,
        label: String,
        checked: bool,
        enabled: bool,
        toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.weak_entity();
        div()
            .flex()
            .flex_none()
            .flex_row_for(direction(cx))
            .child(
                CheckBox::new(id, label)
                    .checked(checked)
                    .disabled(!enabled)
                    .on_toggle(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| toggle(this, cx));
                    }),
            )
            .into_any_element()
    }

    fn render_choice(
        &self,
        setting: &'static str,
        name: String,
        items: Vec<String>,
        width: f32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = usize::try_from(self.int(setting))
            .ok()
            .filter(|&index| index < items.len());
        let placeholder = (!enabled && items.len() == 1).then(|| items[0].clone());
        let view = cx.weak_entity();
        let choice = ComboBox::new(
            setting,
            items.into_iter().map(Into::into).collect(),
            current,
        )
        .when_some(placeholder, ComboBox::display_text)
        .aria_label(name)
        .min_width(width)
        .disabled(!enabled)
        .on_select(move |index, _, cx| {
            let _ = view.update(cx, |this, cx| this.choose(setting, index, cx));
        });
        div()
            .flex_none()
            .w(px(width))
            .when(direction(cx).is_rtl(), |d| d.self_end())
            .child(choice)
            .into_any_element()
    }
}

struct OptionCard {
    id: &'static str,
    icon: &'static str,
    title: String,
    badge: Option<String>,
    description: String,
    chosen: bool,
}

/// How a [`GettingStartedView::card`] looks and is announced.
struct Card {
    id: ElementId,
    name: String,
    description: String,
    chosen: bool,
    padding: f32,
}

impl GettingStartedView {
    fn card(
        &self,
        card: Card,
        on_pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let roles = active_theme(cx).roles;
        let raised = colour_to_rgba(roles.raised());
        let border = if card.chosen { 2.0 } else { 1.0 };
        let view = cx.weak_entity();
        let frame = div()
            .id(card.id.clone())
            .role(Role::RadioButton)
            .aria_label(card.name)
            .aria_description(card.description)
            .aria_toggled(toggled(card.chosen))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .flex_basis(px(0.0))
            .min_w_0()
            .gap(px(8.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .p(px(card.padding - border))
            .cursor_pointer()
            .bg(colour_to_rgba(if card.chosen {
                roles.select()
            } else {
                roles.field()
            }))
            .when(card.chosen, |d| {
                d.border_2().border_color(colour_to_rgba(roles.accent()))
            })
            .when(!card.chosen, |d| {
                d.border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .hover(move |s| s.bg(raised))
            });
        let on_press = move |_: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |this, cx| on_pick(this, cx));
        };
        let (frame, ring) = pressable(&card.id, frame, on_press, window, cx);
        frame.when(ring, |d| {
            d.child(focus_outline(
                ThemeMetrics::POPUP_RADIUS,
                border,
                &ControlColours::active(cx),
            ))
        })
    }

    fn render_option_card(
        &self,
        card: OptionCard,
        on_pick: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let frame = Card {
            id: card.id.into(),
            name: card.title.clone(),
            description: card.description.clone(),
            chosen: card.chosen,
            padding: 14.0,
        };
        self.card(frame, on_pick, window, cx)
            .child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .children(icon(
                        card.icon,
                        18.0,
                        roles.text(),
                        roles.accent(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(card.title),
                    )
                    .when_some(card.badge, |d, badge| {
                        d.child(
                            div()
                                .px(px(6.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .border_1()
                                .border_color(colour_to_rgba(roles.accent()))
                                .text_color(colour_to_rgba(roles.accent()))
                                .text_size(dialog_text_size(11.0, cx))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(badge),
                        )
                    }),
            )
            .child(muted_text(card.description, 12.0, cx))
            .into_any_element()
    }

    fn render_theme_card(
        &self,
        theme: ColourTheme,
        chosen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = self.resolved(&theme).roles;
        let rgba = colour_to_rgba;
        let preview = div()
            .relative()
            .h(px(74.0))
            .w_full()
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(rgba(r.background()))
            .border_1()
            .border_color(rgba(r.line()))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_0()
                    .h(px(12.0))
                    .bg(rgba(r.panel())),
            )
            .child(
                div()
                    .absolute()
                    .left(px(6.0))
                    .top(px(18.0))
                    .w(gpui::relative(0.42))
                    .h(px(50.0))
                    .rounded(px(2.0))
                    .bg(VIDEO_BLOCK),
            )
            .child(
                div()
                    .absolute()
                    .left(gpui::relative(0.42))
                    .ml(px(10.0))
                    .right(px(6.0))
                    .top(px(18.0))
                    .h(px(22.0))
                    .rounded(px(2.0))
                    .bg(rgba(r.field()))
                    .border_1()
                    .border_color(rgba(r.line()))
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_center()
                    .px(px(4.0))
                    .child(div().w_full().h(px(2.0)).bg(rgba(r.accent()))),
            )
            .child(
                div()
                    .absolute()
                    .left(gpui::relative(0.42))
                    .ml(px(10.0))
                    .right(px(6.0))
                    .top(px(44.0))
                    .h(px(24.0))
                    .rounded(px(2.0))
                    .bg(rgba(r.panel()))
                    .border_1()
                    .border_color(rgba(r.line()))
                    .p(px(3.0))
                    .child(div().w_full().h(px(6.0)).bg(rgba(r.select()))),
            );
        let name = theme_name(&theme, cx);
        let plugin = match &theme.name {
            ThemeName::BuiltIn(_) => None,
            ThemeName::Plugin { plugin, .. } => Some(plugin.clone()),
        };
        let card = Card {
            id: ElementId::Name(format!("theme-{}", theme.id).into()),
            name: name.clone(),
            description: String::new(),
            chosen,
            padding: THEME_CARD_PADDING,
        };
        let pick = move |this: &mut Self, cx: &mut Context<Self>| this.choose_theme(&theme, cx);
        self.card(card, pick, window, cx)
            .min_h(px(THEME_CARD_HEIGHT))
            .child(preview)
            .child(div().w_full().line_clamp(2).text_ellipsis().child(name))
            .children(plugin.map(|plugin| muted_text(plugin, 11.0, cx).w_full().truncate()))
            .into_any_element()
    }

    fn render_theme_rows(
        &self,
        themes: Vec<ColourTheme>,
        staged: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows = div().flex().flex_col().gap(px(10.0));
        for row in themes.chunks(THEMES_PER_ROW) {
            let cards: Vec<_> = row
                .iter()
                .map(|t| self.render_theme_card(t.clone(), t.id == staged, window, cx))
                .collect();
            let empty = THEMES_PER_ROW - cards.len();
            rows = rows.child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .gap(px(10.0))
                    .children(cards)
                    .children(
                        (0..empty)
                            .map(|_| div().flex_1().flex_basis(px(0.0)).p(px(THEME_CARD_PADDING))),
                    ),
            );
        }
        rows.into_any_element()
    }

    fn toggle_high_contrast(&mut self, cx: &mut Context<Self>) {
        let staged = self.staged_theme(cx).file.theme_type;
        let next = match (staged.is_high_contrast(), staged.is_dark()) {
            (false, true) => BuiltinTheme::HighContrastBlack,
            (false, false) => BuiltinTheme::HighContrastWhite,
            (true, true) => BuiltinTheme::Dark,
            (true, false) => BuiltinTheme::Light,
        };
        self.put(
            "appearance.theme",
            SettingValue::Text(next.id().to_owned()),
            cx,
        );
    }

    fn choose_theme(&mut self, theme: &ColourTheme, cx: &mut Context<Self>) {
        self.put("appearance.theme", SettingValue::Text(theme.id.clone()), cx);
        let pair = theme_pair_setting(theme.file.theme_type);
        self.put(pair, SettingValue::Text(theme.id.clone()), cx);
        if self.flag("appearance.followSystem") == Some(true) {
            self.put("appearance.followSystem", SettingValue::Bool(false), cx);
        }
    }

    fn choose_accent(&mut self, key: &str, cx: &mut Context<Self>) {
        let theme = self.staged_theme(cx).id;
        let prefix = format!("{theme}=");
        let mut list: Vec<String> = self
            .list("appearance.accents")
            .into_iter()
            .filter(|entry| !entry.starts_with(&prefix))
            .collect();
        list.push(format!("{prefix}{key}"));
        self.put("appearance.accents", SettingValue::List(list), cx);
    }

    fn render_accents(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = self.staged_theme(cx);
        let file = &theme.file;
        if file.accents.is_empty() {
            return None;
        }
        let roles = active_theme(cx).roles;
        let chosen = self.chosen_accent(&theme);
        let chosen_title = file
            .accents
            .iter()
            .find(|a| a.id == chosen)
            .map(|a| accent_name(&a.title, cx))
            .unwrap_or_default();
        let swatches = file
            .accents
            .iter()
            .map(|accent| {
                let key = accent.id.clone();
                let is_chosen = key == chosen;
                let name = accent_name(&accent.title, cx);
                let id = ElementId::from(SharedString::from(format!("accent-{key}")));
                let view = cx.weak_entity();
                let swatch = div()
                    .id(id.clone())
                    .role(Role::RadioButton)
                    .aria_label(name.clone())
                    .aria_toggled(toggled(is_chosen))
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded_full()
                    .border_2()
                    .border_color(colour_to_rgba(if is_chosen {
                        roles.text()
                    } else {
                        roles.text().with_alpha(0)
                    }))
                    .cursor_pointer()
                    .tooltip(text_tooltip(name))
                    .child(
                        div()
                            .size(px(18.0))
                            .rounded_full()
                            .bg(colour_to_rgba(accent.accent)),
                    );
                let on_press = move |_: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |this, cx| this.choose_accent(&key, cx));
                };
                let (swatch, ring) = pressable(&id, swatch, on_press, window, cx);
                swatch
                    .when(ring, |d| {
                        d.child(focus_outline(12.0, 2.0, &ControlColours::active(cx)))
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .w(px(LABEL_COLUMN))
                        .child(tr("getting-started-accent-colour", cx)),
                )
                .children(swatches)
                .child(muted_text(chosen_title, 12.0, cx).map(|d| margin_start(d, 8.0, cx)))
                .into_any_element(),
        )
    }

    fn render_segments(&self, cx: &mut Context<Self>) -> AnyElement {
        let setting = self.text("appearance.titleBar");
        let system = uses_system_title_bar(
            if setting.is_empty() { "auto" } else { &setting },
            self.desktop,
        );
        let system_default = uses_system_title_bar("auto", self.desktop);
        let view = cx.weak_entity();
        let segments = SegmentedButtons::new(
            "title-bar-choice",
            vec![
                Segment::new(tr("getting-started-hikarisub-s", cx)),
                Segment::new(tr("getting-started-system", cx)),
            ],
            usize::from(system),
        )
        .aria_label(tr("getting-started-title-bar", cx))
        .on_activate(move |index, _, cx| {
            let _ = view.update(cx, |this, cx| {
                let stored = if (index == 1) == system_default {
                    "auto"
                } else if index == 1 {
                    "system"
                } else {
                    "custom"
                };
                this.put(
                    "appearance.titleBar",
                    SettingValue::Text(stored.to_owned()),
                    cx,
                );
            });
        });
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .w(px(LABEL_COLUMN))
                    .child(tr("getting-started-title-bar", cx)),
            )
            .child(div().flex_none().child(segments))
            .child(
                muted_text(
                    tr(
                        if system_default {
                            "getting-started-the-system-s-suits-this"
                        } else {
                            "getting-started-hikarisub-s-suits-this-desktop"
                        },
                        cx,
                    ),
                    12.0,
                    cx,
                )
                .map(|d| margin_start(d, 8.0, cx)),
            )
            .into_any_element()
    }

    fn render_layout_card(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, description) = LAYOUT_TEXT[index];
        let (name, description) = (tr(name, cx), tr(description, cx));
        let card = Card {
            id: ("layout", index).into(),
            name: name.clone(),
            description: description.clone(),
            chosen: self.layout == index,
            padding: 8.0,
        };
        let pick = move |this: &mut Self, cx: &mut Context<Self>| {
            this.layout = index;
            cx.notify();
        };
        self.card(card, pick, window, cx)
            .child(layout_thumb(GETTING_STARTED_LAYOUTS[index], cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(muted_text(description, 12.0, cx).min_h(px(44.0)))
            .into_any_element()
    }

    fn render_autosave_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kept = self.int(AUTOSAVE_FILES).max(FEWEST_AUTOSAVE_FILES);
        let name = tr("getting-started-autosave-files-kept", cx);
        let (field, _) = self.autosave_files.get_or_insert_with(|| {
            let field = cx.new(|cx| {
                let mut field =
                    SpinBox::new(kept, FEWEST_AUTOSAVE_FILES, MOST_AUTOSAVE_FILES, window, cx);
                field.set_aria_label(name, cx);
                field
            });
            let changes = cx.subscribe(&field, |this: &mut Self, _, event, cx| {
                let SpinBoxEvent::Changed(value) = event;
                this.put(AUTOSAVE_FILES, SettingValue::Int(*value), cx);
            });
            (field, changes)
        });
        if field.read(cx).value() != kept {
            field.update(cx, |field, cx| field.set_value_quiet(kept, window, cx));
        }
        div()
            .flex_none()
            .w(px(110.0))
            .when(direction(cx).is_rtl(), |d| d.self_end())
            .child(field.clone())
            .into_any_element()
    }

    fn render_language_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let roles = active_theme(cx).roles;
        let current = self.int("program.language").max(0) as usize;
        let rows = self
            .lists
            .language_names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let chosen = index == current;
                div()
                    .id(("language", index))
                    .role(Role::RadioButton)
                    .aria_label(name.clone())
                    .aria_toggled(toggled(chosen))
                    .flex()
                    .flex_row_for(text_direction(name))
                    .items_center()
                    .h(px(30.0))
                    .px(px(6.0))
                    .cursor_pointer()
                    .when(chosen, |d| {
                        d.bg(colour_to_rgba(roles.select()))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.choose_language(index, cx);
                    }))
                    .child(name.clone())
            })
            .collect::<Vec<_>>();
        let visible = self.lists.language_names.len().min(9) as f32;
        vec![
            div()
                .id("languages")
                .role(Role::List)
                .aria_label(tr("getting-started-interface-language", cx))
                .track_focus(&self.languages_focus)
                .track_scroll(&self.languages_scroll)
                .on_key_down(cx.listener(Self::on_languages_key))
                .w(px(380.0))
                .when(direction(cx).is_rtl(), |d| d.self_end())
                .h(px(visible * 30.0 + 2.0))
                .p(px(1.0))
                .overflow_y_scroll()
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.field()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .children(rows)
                .into_any_element(),
        ]
    }

    fn render_import_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(12.0))
                .child(self.render_option_card(
                    OptionCard {
                        id: "import-yes",
                        icon: "import",
                        title: tr("getting-started-import-my-old-settings", cx),
                        badge: Some(tr("getting-started-recommended", cx)),
                        description: tr("getting-started-shortcuts-fonts-audio-and-video", cx),
                        chosen: self.importing,
                    },
                    |this, cx| {
                        this.importing = true;
                        cx.notify();
                    },
                    window,
                    cx,
                ))
                .child(self.render_option_card(
                    OptionCard {
                        id: "import-no",
                        icon: "settings",
                        title: tr("getting-started-set-up-from-scratch", cx),
                        badge: None,
                        description: tr("getting-started-start-from-hikarisub-s-defaults", cx),
                        chosen: !self.importing,
                    },
                    |this, cx| {
                        this.importing = false;
                        cx.notify();
                    },
                    window,
                    cx,
                ))
                .into_any_element(),
        ]
        .into_iter()
        .chain(self.render_import_extras(window, cx))
        .collect()
    }

    fn render_look_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let staged = self.staged_theme(cx);
        let high_contrast = staged.file.theme_type.is_high_contrast();
        let (built_in, from_plugins): (Vec<_>, Vec<_>) = colour_themes(cx)
            .into_iter()
            .partition(|theme| matches!(theme.name, ThemeName::BuiltIn(_)));
        let follow = self.flag("appearance.followSystem") == Some(true);
        let mut out = vec![
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(24.0))
                .child(self.render_check(
                    "follow-system",
                    "appearance.followSystem",
                    tr("getting-started-follow-system-theme", cx),
                    follow,
                    true,
                    cx,
                ))
                .child(self.render_toggle(
                    "high-contrast",
                    tr("getting-started-high-contrast", cx),
                    high_contrast,
                    true,
                    Self::toggle_high_contrast,
                    cx,
                ))
                .into_any_element(),
            muted_text(tr("getting-started-built-in", cx), 11.5, cx)
                .font_weight(FontWeight::SEMIBOLD)
                .into_any_element(),
            self.render_theme_rows(built_in, &staged.id, window, cx),
        ];
        if !from_plugins.is_empty() {
            out.push(
                muted_text(tr("getting-started-from-plugins", cx), 11.5, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
            );
            out.push(self.render_theme_rows(from_plugins, &staged.id, window, cx));
        }
        out.extend(self.render_accents(window, cx));
        if high_contrast {
            out.push(
                muted_text(
                    tr("getting-started-further-high-contrast-settings-are", cx),
                    12.0,
                    cx,
                )
                .into_any_element(),
            );
        }
        let (icon_choices, chosen_icons) = self.icon_choices(cx);
        let (icon_ids, icon_names): (Vec<_>, Vec<SharedString>) = icon_choices
            .into_iter()
            .map(|(id, name)| (id, name.into()))
            .unzip();
        let view = cx.weak_entity();
        out.push(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .w(px(LABEL_COLUMN))
                        .child(tr("getting-started-icons-3972097e", cx)),
                )
                .child(
                    div().flex_none().w(px(300.0)).child(
                        ComboBox::new("icons", icon_names, Some(chosen_icons))
                            .aria_label(tr("getting-started-icons-3972097e", cx))
                            .on_select(move |index, _, cx| {
                                let icons = SettingValue::Text(icon_ids[index].clone());
                                let _ = view.update(cx, |this, cx| {
                                    this.put("appearance.iconTheme", icons, cx);
                                });
                            }),
                    ),
                )
                .into_any_element(),
        );
        if self.desktop != Desktop::Unsupported {
            out.push(self.render_segments(cx));
        }
        out
    }

    fn render_layout_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut row = |range: Range<usize>| {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(10.0))
                .children(range.map(|i| self.render_layout_card(i, window, cx)))
                .into_any_element()
        };
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(row(0..3))
                .child(row(3..6))
                .into_any_element(),
        ]
    }

    fn render_media_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let renderer = if self.renderer_labels.len() > 1 {
            self.render_choice(
                "video.subtitleProvider",
                tr("getting-started-subtitles-drawn-by", cx),
                self.renderer_labels.clone(),
                300.0,
                true,
                cx,
            )
        } else {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(12.0))
                .child("libass")
                .child(muted_text(
                    tr("getting-started-the-only-renderer-here", cx),
                    12.0,
                    cx,
                ))
                .into_any_element()
        };
        let system_default = tr("options-system-default", cx);
        let devices: Vec<String> = if self.devices_looking {
            vec![tr("getting-started-looking-for-devices", cx)]
        } else if !self.device_labels.is_empty() {
            self.device_labels.clone()
        } else {
            self.lists
                .output_devices
                .iter()
                .map(|d| {
                    if d.id.is_empty() {
                        system_default.clone()
                    } else {
                        d.name.clone()
                    }
                })
                .collect()
        };
        vec![form_grid(
            vec![
                (
                    FormLabel::Text(tr("getting-started-subtitles-drawn-by", cx)),
                    renderer,
                ),
                (FormLabel::None, self.render_sample_frame(cx)),
                (
                    FormLabel::Text(tr("getting-started-sound-plays-on", cx)),
                    div()
                        .flex()
                        .flex_row_for(direction(cx))
                        .items_center()
                        .gap(px(12.0))
                        .child(self.render_choice(
                            "audio.outputDevice",
                            tr("getting-started-sound-plays-on", cx),
                            devices,
                            300.0,
                            !self.devices_looking,
                            cx,
                        ))
                        .child(self.render_test_sound(cx))
                        .into_any_element(),
                ),
            ],
            window,
            cx,
        )]
    }

    fn render_test_sound(&self, cx: &App) -> AnyElement {
        let device = self.int("audio.outputDevice").max(0);
        let enabled = !self.devices_looking && !self.lists.output_devices.is_empty();
        Button::new("test-sound", tr("getting-started-test-sound", cx))
            .icon("volume")
            .disabled(!enabled)
            .on_click(move |_, window, cx| {
                let args = serde_json::json!({ "device": device });
                if let Err(err) =
                    CommandRegistry::dispatch_global("AUDIO_TEST_SOUND", &args, Some(window), cx)
                {
                    eprintln!("AUDIO_TEST_SOUND: {err}");
                }
            })
            .into_any_element()
    }

    fn render_sample_frame(&self, cx: &App) -> AnyElement {
        div()
            .id("sample-frame")
            .role(Role::Image)
            .aria_label(tr("getting-started-a-sample-frame-with-a", cx))
            .w(px(SAMPLE_FRAME_WIDTH))
            .when(direction(cx).is_rtl(), |d| d.self_end())
            .h(px(SAMPLE_FRAME_HEIGHT))
            .rounded(px(ThemeMetrics::RADIUS))
            .overflow_hidden()
            .when_some(
                self.sample_frames
                    .get(self.int("video.subtitleProvider").max(0) as usize)
                    .cloned()
                    .flatten(),
                |d, frame| {
                    d.child(img(frame).size_full().rounded(px(ThemeMetrics::RADIUS)))
                        .tooltip(text_tooltip(tr(
                            "getting-started-a-sample-frame-with-a",
                            cx,
                        )))
                },
            )
            .into_any_element()
    }

    fn render_editing_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let spelling = self.flag("editor.spellchecker") == Some(true);
        let grammar: Vec<String> = GRAMMAR_CHOICES.iter().map(|id| tr(id, cx)).collect();
        let autosave_files = self.render_autosave_files(window, cx);
        vec![form_grid(
            vec![
                (
                    FormLabel::Text(tr("getting-started-autosave-files-kept", cx)),
                    autosave_files,
                ),
                (
                    FormLabel::Text(tr("getting-started-spelling", cx)),
                    div()
                        .flex()
                        .flex_row_for(direction(cx))
                        .items_center()
                        .gap(px(12.0))
                        .child(self.render_check(
                            "spelling",
                            "editor.spellchecker",
                            tr("getting-started-check-spelling", cx),
                            spelling,
                            true,
                            cx,
                        ))
                        .child(self.render_choice(
                            "editor.dictionaryLanguage",
                            tr("getting-started-primary-language", cx),
                            self.lists.dictionary_names.clone(),
                            240.0,
                            spelling,
                            cx,
                        ))
                        .into_any_element(),
                ),
                (
                    FormLabel::Text(tr("getting-started-grammar", cx)),
                    self.render_choice(
                        "grammar.language",
                        tr("getting-started-grammar-check", cx),
                        grammar,
                        240.0,
                        true,
                        cx,
                    ),
                ),
                (
                    FormLabel::Small(tr("getting-started-example", cx)),
                    self.render_spelling_sample(spelling, window, cx),
                ),
            ],
            window,
            cx,
        )]
    }

    fn render_spelling_sample(
        &self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "spelling-sample";
        let focus = control_focus(&id.into(), None, true, window, cx);
        let look = FieldLook {
            editing: focus.is_focused(window),
            keyboard_focus: tab_focused(&focus, window, cx),
            ..FieldLook::default()
        };
        field_frame(look, &ControlColours::active(cx))
            .id(id)
            .role(Role::Label)
            .aria_label(tr("getting-started-example", cx))
            .aria_description(tr("getting-started-she-has-seen-teh-last", cx))
            .track_focus(&focus)
            .cursor_text()
            .flex_row_for(direction(cx))
            .w_full()
            .h_auto()
            .px(px(7.0))
            .py(px(5.0))
            .child(self.marked_spelling_sample(on, cx))
            .into_any_element()
    }

    fn marked_spelling_sample(&self, on: bool, cx: &mut Context<Self>) -> StyledText {
        let text = tr("getting-started-she-has-seen-teh-last", cx);
        let symbol = usize::try_from(self.int("editor.dictionaryLanguage"))
            .ok()
            .and_then(|i| self.lists.dictionary_symbols.get(i))
            .filter(|_| on);
        let Some(symbol) = symbol else {
            return StyledText::new(text);
        };
        let key = format!("{symbol}\n{text}");
        let mut cache = self.sample_marks.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let marks = (self.sample_spelling.borrow_mut())(&text, symbol);
            *cache = Some((key, marks));
        }
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                color: Some(active_theme(cx).content.spellcheck.to_hsla()),
                thickness: px(1.5),
                wavy: true,
            }),
            ..HighlightStyle::default()
        };
        let highlights: Vec<_> = cache
            .as_ref()
            .map(|(_, marks)| marks.iter().map(|r| (r.clone(), underline)).collect())
            .unwrap_or_default();
        StyledText::new(text).with_highlights(highlights)
    }

    fn render_ai_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on = self.flag("ai.off") == Some(false);
        vec![
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(12.0))
                .child(self.render_option_card(
                    OptionCard {
                        id: "ai-off",
                        icon: "ai-assistant",
                        title: tr("getting-started-keep-ai-off", cx),
                        badge: None,
                        description: tr("getting-started-no-ai-menus-panels-or", cx),
                        chosen: !on,
                    },
                    |this, cx| this.put("ai.off", SettingValue::Bool(true), cx),
                    window,
                    cx,
                ))
                .child(self.render_option_card(
                    OptionCard {
                        id: "ai-on",
                        icon: "ai-assistant",
                        title: tr("getting-started-turn-ai-on", cx),
                        badge: None,
                        description: tr("getting-started-hikarisub-downloads-the-ai-component", cx),
                        chosen: on,
                    },
                    |this, cx| this.put("ai.off", SettingValue::Bool(false), cx),
                    window,
                    cx,
                ))
                .into_any_element(),
        ]
    }

    fn render_updates_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let stable = self.flag("updater.checkForStable");
        let checked_row = |this: &Self,
                           id: &'static str,
                           setting: &'static str,
                           label: String,
                           hint: String,
                           cx: &mut Context<Self>| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(this.render_check(
                    id,
                    setting,
                    label,
                    this.flag(setting) == Some(true),
                    true,
                    cx,
                ))
                .child(muted_text(hint, 12.0, cx).map(|d| margin_start(d, 28.0, cx)))
        };
        vec![
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(12.0))
                .child(self.render_option_card(
                    OptionCard {
                        id: "stable",
                        icon: "check-updates",
                        title: tr("getting-started-stable-versions-only", cx),
                        badge: Some(tr("getting-started-recommended", cx)),
                        description: tr("getting-started-tested-releases", cx),
                        chosen: stable == Some(true),
                    },
                    |this, cx| this.put("updater.checkForStable", SettingValue::Bool(true), cx),
                    window,
                    cx,
                ))
                .child(self.render_option_card(
                    OptionCard {
                        id: "prereleases",
                        icon: "whats-new",
                        title: tr("getting-started-pre-releases-too", cx),
                        badge: None,
                        description: tr("getting-started-beta-versions-as-well-to", cx),
                        chosen: stable == Some(false),
                    },
                    |this, cx| this.put("updater.checkForStable", SettingValue::Bool(false), cx),
                    window,
                    cx,
                ))
                .into_any_element(),
            checked_row(
                self,
                "auto-check",
                "updater.autoCheck",
                tr("getting-started-check-for-updates-automatically", cx),
                tr("getting-started-at-most-once-a-day-10246040", cx),
                cx,
            )
            .into_any_element(),
            checked_row(
                self,
                "usage-data",
                "privacy.usageData",
                tr("getting-started-send-anonymous-usage-data", cx),
                tr("getting-started-which-features-are-used-errors", cx),
                cx,
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .map(|d| margin_start(d, 24.0, cx))
                    .child(self.render_link(
                        "what-is-sent",
                        "help",
                        tr("getting-started-what-is-sent", cx),
                        |_, _, cx| cx.open_url(hikari_telemetry::WHAT_IS_SENT_URL),
                        cx,
                    )),
            )
            .into_any_element(),
            checked_row(
                self,
                "discord",
                "privacy.discordPresence",
                tr("options-show-what-i-am-doing", cx),
                tr("getting-started-your-discord-status-shows-the", cx),
                cx,
            )
            .into_any_element(),
        ]
    }

    fn render_link(
        &self,
        id: &'static str,
        role: &'static str,
        text: String,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        LinkButton::new(id, text)
            .icon(role)
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)),
            )
            .into_any_element()
    }

    fn summary_row(
        &self,
        step: Page,
        role: &'static str,
        name: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let target = self.pages.iter().position(|p| *p == step);
        let id = ElementId::from(("summary", step as usize));
        let view = cx.weak_entity();
        let row = div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("{name}, {value}"))
            .relative()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(12.0))
            .h(px(30.0))
            .px(px(8.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(colour_to_rgba(roles.hover())))
            .children(icon(role, 16.0, roles.muted(), roles.accent(), window, cx))
            .child(
                div()
                    .w(px(LABEL_COLUMN))
                    .flex_none()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(name),
            )
            .child(div().flex_1().min_w_0().truncate().child(value));
        let on_press = move |_: &mut Window, cx: &mut App| {
            if let Some(index) = target {
                let _ = view.update(cx, |this, cx| this.go_to(index, cx));
            }
        };
        let (row, ring) = pressable(&id, row, on_press, window, cx);
        row.when(ring, |d| {
            d.child(focus_outline(
                ThemeMetrics::RADIUS,
                0.0,
                &ControlColours::active(cx),
            ))
        })
        .into_any_element()
    }

    fn render_ready_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let roles = active_theme(cx).roles;
        let language = self
            .lists
            .language_names
            .get(self.int("program.language").max(0) as usize)
            .cloned()
            .unwrap_or_default();
        let theme = self.staged_theme(cx);
        let accent = self.chosen_accent(&theme);
        let mut look = vec![theme_name(&theme, cx)];
        if let Some(choice) = theme.file.accents.iter().find(|a| a.id == accent) {
            let mut args = FluentArgs::new();
            args.set("arg1", accent_name(&choice.title, cx));
            look.push(tr_with("getting-started-accent", &args, cx));
        }
        let (icon_choices, chosen_icons) = self.icon_choices(cx);
        look.push(match icon_choices.get(chosen_icons) {
            Some((id, name)) if id != OWN_ICONS => {
                let mut args = FluentArgs::new();
                args.set("arg1", name.clone());
                tr_with("getting-started-icons-1009279c", &args, cx)
            }
            _ => tr("getting-started-hikarisub-icons", cx),
        });
        let layout = if GETTING_STARTED_LAYOUTS[self.layout] == "fullScreen" {
            tr("getting-started-full-screen-once-a-video", cx)
        } else {
            tr(LAYOUT_TEXT[self.layout].0, cx)
        };
        let ai = if self.flag("ai.off") != Some(false) {
            tr("getting-started-off", cx)
        } else if self.turns_ai_on() {
            tr("getting-started-on-downloads-after-finish", cx)
        } else {
            tr("getting-started-on", cx)
        };
        let stable = self.flag("updater.checkForStable") != Some(false);
        let auto = self.flag("updater.autoCheck") == Some(true);
        let updates = tr(
            match (stable, auto) {
                (true, true) => "getting-started-stable-only-automatically",
                (true, false) => "getting-started-stable-only-not-automatically",
                (false, true) => "getting-started-pre-releases-automatically",
                (false, false) => "getting-started-pre-releases-not-automatically",
            },
            cx,
        );
        let folder = self.user_folder.to_string_lossy().into_owned();
        let folder_path = self.user_folder.clone();
        let files_row = div()
            .id("summary-files")
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(12.0))
            .h(px(30.0))
            .map(|d| padding_start(d, 8.0, cx))
            .tooltip(text_tooltip(tr(
                "getting-started-everything-of-yours-is-in",
                cx,
            )))
            .children(icon(
                "folder-open",
                16.0,
                roles.muted(),
                roles.accent(),
                window,
                cx,
            ))
            .child(
                div()
                    .w(px(LABEL_COLUMN))
                    .flex_none()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr("getting-started-your-files", cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .mono_font(cx)
                    .child(folder.clone()),
            )
            .child(
                Button::new("open-folder", tr("getting-started-open-folder", cx))
                    .flat()
                    .on_click(move |_, _, cx| cx.open_with_system(&folder_path)),
            );
        vec![
            div()
                .flex()
                .flex_col()
                .child(self.summary_row(
                    Page::Language,
                    "language",
                    tr("getting-started-language", cx),
                    language,
                    window,
                    cx,
                ))
                .child(self.summary_row(
                    Page::Look,
                    "appearance",
                    tr("getting-started-look", cx),
                    look.join(" · "),
                    window,
                    cx,
                ))
                .child(self.summary_row(
                    Page::Layout,
                    "layout",
                    tr("getting-started-layout", cx),
                    layout,
                    window,
                    cx,
                ))
                .child(self.summary_row(
                    Page::Ai,
                    "ai-assistant",
                    tr("getting-started-ai", cx),
                    ai,
                    window,
                    cx,
                ))
                .child(self.summary_row(
                    Page::Updates,
                    "check-updates",
                    tr("getting-started-updates", cx),
                    updates,
                    window,
                    cx,
                ))
                .child(files_row)
                .into_any_element(),
            muted_text(tr("getting-started-good-to-know", cx), 11.5, cx)
                .font_weight(FontWeight::SEMIBOLD)
                .mt(px(8.0))
                .into_any_element(),
            know_row(
                "search",
                tr("getting-started-open-anything-or-run-any", cx),
                self.open_anything_keys.clone(),
                window,
                cx,
            ),
            know_row(
                "plugins",
                tr("getting-started-formats-presets-and-themes-from", cx),
                tr("getting-started-automation-plugins", cx),
                window,
                cx,
            ),
        ]
    }

    fn page_heading(&self, cx: &App) -> (String, Option<String>) {
        let (title, explanation) = match self.page_id() {
            Page::Language => (
                "getting-started-welcome-to-hikarisub",
                Some("getting-started-let-s-get-started-by"),
            ),
            Page::Import if self.importing => (
                "getting-started-choose-what-to-bring-over",
                Some("getting-started-the-next-pages-start-from"),
            ),
            Page::Import => ("getting-started-bring-over-your-old-settings", Some("")),
            Page::Look => ("getting-started-look", None),
            Page::Layout => (
                "getting-started-how-do-you-mostly-work",
                Some("getting-started-this-sets-the-layout-your"),
            ),
            Page::Media => ("getting-started-video-and-audio", None),
            Page::Editing => ("getting-started-editing", None),
            Page::Ai => (
                "getting-started-ai",
                Some("getting-started-hikarisub-can-help-with-translation"),
            ),
            Page::Updates => ("getting-started-updates-and-privacy", None),
            Page::Ready => (
                "getting-started-you-re-set",
                Some("getting-started-finish-saves-these-choices-everything"),
            ),
        };
        let explanation = explanation.map(|id| {
            if id.is_empty() {
                self.found_text(cx)
            } else {
                tr(id, cx)
            }
        });
        (tr(title, cx), explanation)
    }

    fn found_text(&self, cx: &App) -> String {
        let names = self
            .imported
            .as_ref()
            .map(|i| i.names.clone())
            .unwrap_or_default();
        let mut args = FluentArgs::new();
        for (index, name) in names.iter().take(3).enumerate() {
            args.set(format!("arg{}", index + 1), name.clone());
        }
        let id = match names.len() {
            1 => "getting-started-s-settings-were-found-on",
            2 => "getting-started-settings-from-and-were-found-395aacaf",
            _ => "getting-started-settings-from-and-were-found-7b5c553d",
        };
        tr_with(id, &args, cx)
    }
}

impl DialogContent for GettingStartedView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.page == 0 {
            return Vec::new();
        }
        vec![
            Button::new("back", tr("getting-started-back", cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx)))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let next_label = if self.last_page() {
            "getting-started-finish"
        } else {
            "getting-started-next"
        };
        footer_order(&[FooterRole::Accept, FooterRole::Reject])
            .into_iter()
            .map(|index| {
                if index == 0 {
                    Button::new("next", tr(next_label, cx))
                        .primary()
                        .track_focus(&self.next_focus)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.next(cx)))
                        .into_any_element()
                } else {
                    Button::new("skip", tr("getting-started-skip-setup", cx))
                        .flat()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.skip(cx)))
                        .into_any_element()
                }
            })
            .collect()
    }
}

enum FormLabel {
    None,
    Text(String),
    Small(String),
}

impl FormLabel {
    fn text(&self) -> (&str, f32) {
        match self {
            Self::None => ("", BODY_TEXT),
            Self::Text(text) => (text, BODY_TEXT),
            Self::Small(text) => (text, 12.0),
        }
    }

    fn width(&self, window: &Window, cx: &App) -> f32 {
        let (text, size) = self.text();
        let run = TextRun {
            len: text.len(),
            font: window.text_style().font(),
            ..TextRun::default()
        };
        let line = SharedString::from(text.to_owned());
        let shaped =
            window
                .text_system()
                .shape_line(line, dialog_text_size(size, cx), &[run], None);
        f32::from(shaped.width).ceil()
    }

    fn element(self, cx: &App) -> gpui::Div {
        match self {
            Self::Small(text) => muted_text(text, 12.0, cx),
            Self::Text(text) => div().child(text),
            Self::None => div(),
        }
    }
}

fn form_grid(rows: Vec<(FormLabel, AnyElement)>, window: &Window, cx: &App) -> AnyElement {
    let label_width = rows
        .iter()
        .map(|(label, _)| label.width(window, cx))
        .fold(0.0, f32::max);
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .children(rows.into_iter().map(|(label, control)| {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(12.0))
                .child(label.element(cx).flex_none().w(px(label_width)))
                .child(div().flex_1().min_w_0().flex().flex_col().child(control))
        }))
        .into_any_element()
}

fn know_row(
    role: &'static str,
    sentence: String,
    keys: String,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    div()
        .id(role)
        .role(Role::Label)
        .aria_label(format!("{sentence}, {keys}"))
        .flex()
        .flex_row_for(direction(cx))
        .items_center()
        .gap(px(12.0))
        .h(px(38.0))
        .px(px(12.0))
        .rounded(px(ThemeMetrics::POPUP_RADIUS))
        .bg(colour_to_rgba(roles.raised()))
        .children(icon(role, 16.0, roles.text(), roles.accent(), window, cx))
        .child(div().flex_1().min_w_0().truncate().child(sentence))
        .child(keycap(keys, cx))
        .into_any_element()
}

fn keycap(text: String, cx: &App) -> AnyElement {
    let roles = active_theme(cx).roles;
    let ui = UiFont::current(cx);
    div()
        .flex()
        .flex_row_for(direction(cx))
        .flex_none()
        .items_center()
        .px(px(4.0))
        .pt(px(1.0))
        .pb(px(2.0))
        .rounded(px(3.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_b_2()
        .border_color(colour_to_rgba(roles.control()))
        .text_size(ui.role_size(TypeRole::pixel_factor(0.8, FontWeight::BOLD)))
        .font_weight(FontWeight::BOLD)
        .child(text)
        .into_any_element()
}

fn block(label: String, kind: u8, grow: f32, cx: &App) -> gpui::Div {
    let roles = active_theme(cx).roles;
    let (fill, ink) = match kind {
        1 => (VIDEO_BLOCK, VIDEO_INK),
        2 => (
            colour_to_rgba(roles.field()),
            colour_to_rgba(roles.accent()),
        ),
        _ => (colour_to_rgba(roles.panel()), colour_to_rgba(roles.muted())),
    };
    div()
        .flex()
        .flex_row_for(direction(cx))
        .items_center()
        .justify_center()
        .flex_grow(grow)
        .flex_basis(px(0.0))
        .min_w_0()
        .min_h_0()
        .bg(fill)
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .text_size(dialog_text_size(9.0, cx))
        .text_color(ink)
        .overflow_hidden()
        .child(div().truncate().child(label))
}

fn layout_thumb(preset: &str, cx: &App) -> AnyElement {
    let video = || block(tr("getting-started-video", cx), 1, 1.0, cx);
    let audio = || block(tr("getting-started-audio", cx), 2, 1.0, cx);
    let editor = || block(tr("getting-started-line-editor", cx), 0, 1.0, cx);
    let grid = || block(tr("getting-started-grid", cx), 0, 1.0, cx);
    let row = |left: gpui::Div, left_grow: f32, right: gpui::Div, right_grow: f32| {
        let mut l = left;
        l.style().flex_grow = Some(left_grow);
        let mut r = right;
        r.style().flex_grow = Some(right_grow);
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_grow(1.0)
            .flex_basis(px(0.0))
            .gap(px(2.0))
            .child(l)
            .child(r)
    };
    let column =
        |a: gpui::Div, b: gpui::Div| div().flex().flex_col().gap(px(2.0)).child(a).child(b);
    let body = match preset {
        "" => vec![row(video(), 44.0, column(audio(), editor()), 56.0), grid()],
        "Translation" => vec![
            row(
                video(),
                44.0,
                column(
                    block(tr("getting-started-original-text", cx), 0, 1.0, cx),
                    editor(),
                ),
                56.0,
            ),
            grid(),
        ],
        "Timing" => vec![audio(), editor()],
        "Typesetting" => vec![
            row(
                video(),
                74.0,
                block(tr("getting-started-style", cx), 0, 1.0, cx),
                26.0,
            ),
            grid(),
        ],
        "Karaoke" => vec![
            row(
                video(),
                44.0,
                block(tr("getting-started-template-editor", cx), 0, 1.0, cx),
                56.0,
            ),
            audio(),
            grid(),
        ],
        _ => vec![
            block(tr("getting-started-video", cx), 1, 3.0, cx),
            block(tr("getting-started-line-editor", cx), 0, 1.0, cx),
        ],
    };
    let roles = active_theme(cx).roles;
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(2.0))
        .w_full()
        .h(px(58.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.background()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .children(body)
        .into_any_element()
}

impl Render for GettingStartedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.page_id() == Page::Media {
            self.load_output_devices(window, cx);
        }
        let roles = active_theme(cx).roles;
        let (title, explanation) = self.page_heading(cx);
        let body = match self.page_id() {
            Page::Language => self.render_language_page(cx),
            Page::Import => self.render_import_page(window, cx),
            Page::Look => self.render_look_page(window, cx),
            Page::Layout => self.render_layout_page(window, cx),
            Page::Media => self.render_media_page(window, cx),
            Page::Editing => self.render_editing_page(window, cx),
            Page::Ai => self.render_ai_page(window, cx),
            Page::Updates => self.render_updates_page(window, cx),
            Page::Ready => self.render_ready_page(window, cx),
        };
        let later = self.page_id().later().map(|(text, setting)| match setting {
            Some(setting) => self.render_link(
                "later",
                "settings",
                tr(text, cx),
                move |this, _, cx| this.finish(Some(setting.to_owned()), cx),
                cx,
            ),
            None => muted_text(tr(text, cx), 12.0, cx).into_any_element(),
        });
        let ui = UiFont::current(cx);
        let scroll = self.page_scrolls.entry(self.pages[self.page]).or_default();
        let scroll_bar = ScrollBar::vertical("getting-started-scroll", &*scroll).always_on();
        let page = div()
            .id("getting-started-page")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(FOCUS_ROOM))
            .gap(px(14.0))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .children(body);
        div()
            .id("getting-started")
            .w(px(BODY_WIDTH))
            .min_w_full()
            .max_w_full()
            .h(px(BODY_HEIGHT))
            .flex_grow_1()
            .min_h_0()
            .flex()
            .flex_row_for(direction(cx))
            .text_size(dialog_text_size(13.0, cx))
            .text_align_for(direction(cx))
            .line_height(gpui::relative(ui.line_height / ui.size))
            .child(self.render_steps(window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pl(px(26.0))
                    .pr(px(26.0))
                    .pt(px(22.0))
                    .pb(px(14.0))
                    .child(
                        div()
                            .id("getting-started-heading")
                            .role(Role::Heading)
                            .aria_label(title.clone())
                            .text_size(dialog_text_size(19.0, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(explanation.is_none(), |d| d.mb(px(16.0)))
                            .child(title),
                    )
                    .when_some(explanation, |d, explanation| {
                        d.child(
                            div()
                                .mt(px(4.0))
                                .mb(px(16.0))
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(explanation),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .m(px(-FOCUS_ROOM))
                            .child(page)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .end_for(direction(cx), px(-SCROLL_BAR_ROOM))
                                    .child(scroll_bar),
                            ),
                    )
                    .children(later.map(|l| {
                        div()
                            .mt(px(8.0))
                            .flex()
                            .flex_row_for(direction(cx))
                            .child(l)
                    })),
            )
    }
}

fn normalize_locale_key(tag: &str) -> String {
    tag.trim().replace('-', "_").to_ascii_lowercase()
}

fn primary_language_subtag(normalized: &str) -> &str {
    normalized.split('_').next().unwrap_or("")
}

fn preferred_regional_dictionaries(normalized_tag: &str) -> &'static [&'static str] {
    match normalized_tag {
        "en" => &["en_us"],
        "pt" => &["pt_br", "pt_pt"],
        "ta" => &["ta_in"],
        "ru" => &["ru_ru"],
        "id" => &["id_id"],
        "vi" => &["vi_vn"],
        _ => &[],
    }
}

fn best_matching_dictionary(tag: &str, dictionary_symbols: &[String]) -> Option<usize> {
    let trimmed = tag.trim();
    let key = if trimmed.is_empty() {
        "en".to_owned()
    } else {
        normalize_locale_key(trimmed)
    };
    let normalized: Vec<String> = dictionary_symbols
        .iter()
        .map(|symbol| normalize_locale_key(symbol))
        .collect();

    if let Some(index) = normalized.iter().position(|symbol| symbol == &key) {
        return Some(index);
    }
    for &preferred in preferred_regional_dictionaries(&key) {
        if let Some(index) = normalized.iter().position(|symbol| symbol == preferred) {
            return Some(index);
        }
    }
    let primary = primary_language_subtag(&key);
    if primary.is_empty() {
        return None;
    }
    normalized
        .iter()
        .position(|symbol| primary_language_subtag(symbol) == primary)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use gpui::TestAppContext;
    use hikari_i18n::I18n;
    use hikari_settings::{Defaults, WindowId};
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    fn symbols(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn test_dictionaries() -> Vec<(String, String)> {
        [
            ("en_GB", "English (United Kingdom)"),
            ("en_US", "English (United States)"),
            ("ko_KR", "Korean (South Korea)"),
            ("pl", "Polish"),
            ("ta_IN", "Tamil (India)"),
            ("th_TH", "Thai (Thailand)"),
        ]
        .into_iter()
        .map(|(sym, name)| (sym.to_owned(), name.to_owned()))
        .collect()
    }

    fn create_view(
        cx: &mut TestAppContext,
        spelling_calls: Arc<Mutex<Vec<(String, String)>>>,
    ) -> (Entity<GettingStartedView>, Entity<SettingsEntity>) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));
            let calls = spelling_calls;
            let setup = GettingStartedSetup {
                due: true,
                desktop: Desktop::Unsupported,
                output_devices: Vec::new(),
                dictionaries: test_dictionaries(),
                renderers: vec!["libass".to_owned()],
                renderer_labels: vec!["libass".to_owned()],
                macro_problem: Arc::new(|_| None),
                open_anything_keys: "Ctrl+K".to_owned(),
                sample_frames: Vec::new(),
                sample_spelling: Box::new(move |text, symbol| {
                    calls
                        .lock()
                        .unwrap()
                        .push((symbol.to_owned(), text.to_owned()));
                    Vec::new()
                }),
            };
            let view = cx.new(|cx| {
                let mut view = GettingStartedView::new(setup, cx);
                view.importing = false;
                view.imported = None;
                view
            });
            (view, settings)
        })
    }

    fn language_index(view: &GettingStartedView, tag: &str) -> usize {
        view.lists
            .language_tags
            .iter()
            .position(|candidate| candidate == tag)
            .unwrap_or_else(|| panic!("missing language tag {tag:?}"))
    }

    fn dictionary_index(view: &GettingStartedView, symbol: &str) -> usize {
        view.lists
            .dictionary_symbols
            .iter()
            .position(|candidate| candidate == symbol)
            .unwrap_or_else(|| panic!("missing dictionary symbol {symbol:?}"))
    }

    #[test]
    fn best_matching_dictionary_resolves_bundled_locales_and_fallbacks() {
        let bundled = symbols(&[
            "en_GB", "en_US", "id_ID", "ko_KR", "pl", "pt_PT", "pt_BR", "ru_RU", "ta_IN", "th_TH",
            "vi_VN",
        ]);
        let expected = [
            ("", Some("en_US")),
            ("en", Some("en_US")),
            ("en-GB", Some("en_GB")),
            ("pl", Some("pl")),
            ("ko-KR", Some("ko_KR")),
            ("ta", Some("ta_IN")),
            ("th-TH", Some("th_TH")),
            ("ru", Some("ru_RU")),
            ("id", Some("id_ID")),
            ("vi", Some("vi_VN")),
            ("pt", Some("pt_BR")),
            ("pt-PT", Some("pt_PT")),
            ("ja", None),
            ("zh-Hans", None),
            ("zh-Hant", None),
        ];
        for (tag, want) in expected {
            let got = best_matching_dictionary(tag, &bundled).map(|i| bundled[i].as_str());
            assert_eq!(got, want, "locale tag {tag:?}");
        }

        let pt_without_br = symbols(&["en_US", "pt_AO", "pt_PT"]);
        assert_eq!(best_matching_dictionary("pt", &pt_without_br), Some(2));
        let pt_only_ao = symbols(&["en_US", "pt_AO"]);
        assert_eq!(best_matching_dictionary("pt", &pt_only_ao), Some(1));
        let en_without_us = symbols(&["en_GB", "pl"]);
        assert_eq!(best_matching_dictionary("", &en_without_us), Some(0));
        let pl_regional = symbols(&["en_US", "pl_PL"]);
        assert_eq!(best_matching_dictionary("pl", &pl_regional), Some(1));
        let non_matching_prefix = symbols(&["eo", "eng", "ido"]);
        assert_eq!(best_matching_dictionary("en", &non_matching_prefix), None);
        assert_eq!(best_matching_dictionary("id", &non_matching_prefix), None);
        assert_eq!(best_matching_dictionary("en", &[]), None);
    }

    #[gpui::test]
    fn choosing_language_syncs_dictionary_and_commits_on_finish(cx: &mut TestAppContext) {
        let spelling_calls = Arc::new(Mutex::new(Vec::new()));
        let (view, settings) = create_view(cx, spelling_calls.clone());

        view.update(cx, |view, cx| {
            let en_us = dictionary_index(view, "en_US") as i64;
            assert_eq!(view.int("editor.dictionaryLanguage"), en_us);

            let pl_lang = language_index(view, "pl");
            let pl_dict = dictionary_index(view, "pl") as i64;
            view.choose_language(pl_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), pl_dict);
            let pl_sample = tr("getting-started-she-has-seen-teh-last", cx);
            let _ = view.marked_spelling_sample(true, cx);
            assert_eq!(
                spelling_calls.lock().unwrap().last().cloned(),
                Some(("pl".to_owned(), pl_sample))
            );

            let ko_lang = language_index(view, "ko-KR");
            let ko_dict = dictionary_index(view, "ko_KR") as i64;
            view.choose_language(ko_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), ko_dict);
            let ko_sample = tr("getting-started-she-has-seen-teh-last", cx);
            let _ = view.marked_spelling_sample(true, cx);
            assert_eq!(
                spelling_calls.lock().unwrap().last().cloned(),
                Some(("ko_KR".to_owned(), ko_sample))
            );

            view.finish(None, cx);
            let outcome = view.outcome(cx);
            assert_eq!(
                outcome,
                GettingStartedOutcome::Finished {
                    layout: "",
                    ai_on: false,
                    setting_shown: None,
                    pages_changed: BTreeSet::from(["editing", "language"]),
                }
            );
        });

        cx.read(|cx| {
            let live = settings.read(cx);
            assert_eq!(live.text("program.language", WindowId::YOURS), "ko-KR");
            assert_eq!(
                live.text("editor.dictionaryLanguage", WindowId::YOURS),
                "ko_KR"
            );
        });
    }

    #[gpui::test]
    fn manual_dictionary_override_unmatched_locale_and_skip_preserve_state(
        cx: &mut TestAppContext,
    ) {
        let spelling_calls = Arc::new(Mutex::new(Vec::new()));
        let (view, settings) = create_view(cx, spelling_calls);

        view.update(cx, |view, cx| {
            view.lists.language_tags.push("zh-Hans".to_owned());
            view.lists.language_names.push("简体中文".to_owned());

            let en_us = dictionary_index(view, "en_US") as i64;
            let en_gb = dictionary_index(view, "en_GB");
            let pl_dict = dictionary_index(view, "pl") as i64;
            let zh_lang = language_index(view, "zh-Hans");
            let pl_lang = language_index(view, "pl");
            let ta_lang = language_index(view, "ta");

            view.choose_language(zh_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), en_us);

            view.choose_language(pl_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), pl_dict);

            view.choose_language(zh_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), pl_dict);

            view.choose("editor.dictionaryLanguage", en_gb, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), en_gb as i64);

            view.choose_language(ta_lang, cx);
            assert_eq!(view.int("editor.dictionaryLanguage"), en_gb as i64);

            assert_eq!(
                view.outcome(cx),
                GettingStartedOutcome::Skipped { due: true }
            );
        });

        cx.read(|cx| {
            let live = settings.read(cx);
            assert_eq!(live.text("program.language", WindowId::YOURS), "");
            assert_eq!(
                live.text("editor.dictionaryLanguage", WindowId::YOURS),
                "en_US"
            );
            assert_eq!(cx.global::<I18nHandle>().0.read(cx).language(), "");
        });
    }

    #[gpui::test]
    fn high_contrast_shows_and_undoes_while_following_the_system(cx: &mut TestAppContext) {
        let (view, _) = create_view(cx, Arc::default());
        view.update(cx, |view, cx| {
            assert_eq!(view.flag("appearance.followSystem"), Some(true));
            view.toggle_high_contrast(cx);
            assert_eq!(view.staged_theme(cx).id, "highContrastBlack");
            view.toggle_high_contrast(cx);
            assert_eq!(view.staged_theme(cx).id, "dark");
        });
    }

    #[gpui::test]
    fn a_picked_sound_device_keeps_its_row_when_the_list_changes(cx: &mut TestAppContext) {
        const SETTING: &str = "audio.outputDevice";
        let devices = |ids: &[&str]| -> Vec<OutputDeviceChoice> {
            ids.iter()
                .map(|id| OutputDeviceChoice {
                    kind: if id.is_empty() {
                        OutputDeviceKind::SystemDefault
                    } else {
                        OutputDeviceKind::Device
                    },
                    id: (*id).to_owned(),
                    name: (*id).to_owned(),
                })
                .collect()
        };
        let (view, _) = create_view(cx, Arc::default());
        view.update(cx, |view, cx| {
            view.replace_output_devices(devices(&["", "a", "b"]), 0);
            view.choose(SETTING, 2, cx);
            view.replace_output_devices(devices(&["", "b"]), 0);
            assert_eq!(view.int(SETTING), 1);
            view.replace_output_devices(devices(&["", "a"]), 0);
            assert_eq!(view.int(SETTING), 0);
        });
    }
}
