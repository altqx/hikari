use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use crate::colour::Colour;
use crate::parse::{builtin_file, default_accent, picks_from_settings, resolve};
use crate::system_scheme::{
    PortalColourScheme, SchemeChangeCallback, SystemColorScheme, read_cached_scheme,
    write_cached_scheme,
};
use crate::tokens::{BuiltinTheme, ResolvedTheme, ThemeFile, ThemePicks, ThemeType};

/// Settings key for the selected theme ID.
pub const THEME_SETTING: &str = "appearance.theme";

/// Settings key controlling whether light/dark follows the OS colour scheme.
pub const FOLLOW_SYSTEM_SETTING: &str = "appearance.followSystem";

/// Settings keys for the light (`[0]`) and dark (`[1]`) pair followed with the system scheme.
pub const PAIR_SETTINGS: [&str; 2] = ["appearance.themeLight", "appearance.themeDark"];

/// Settings key storing per-theme accent choices (`"<theme>=<accent>"`).
pub const ACCENTS_SETTING: &str = "appearance.accents";

/// Settings key storing per-theme high-contrast colour picks (`"<theme>/<role>=#RRGGBB"`).
pub const COLOURS_SETTING: &str = "appearance.colours";

/// Default accent ID used for light and dark built-in themes.
pub const DEFAULT_ACCENT: &str = "green";

/// Typed value stored in a theme settings map or backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeSettingValue {
    Bool(bool),
    Text(String),
    List(Vec<String>),
}

/// A plugin-installed theme entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginTheme {
    pub id: String,
    pub title: String,
    pub plugin: String,
    pub file: ThemeFile,
}

/// Summary row exposed in the theme picker list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeListEntry {
    pub id: String,
    pub title: String,
    pub plugin: String,
    pub theme_type: ThemeType,
}

/// Parsed appearance choice extracted from settings and optional preview overrides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeChoice {
    pub theme: String,
    pub follow_system: bool,
    pub pair: [String; 2],
    pub accents: Vec<String>,
    pub colours: Vec<String>,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            theme: BuiltinTheme::Dark.id().to_owned(),
            follow_system: true,
            pair: [
                BuiltinTheme::Light.id().to_owned(),
                BuiltinTheme::Dark.id().to_owned(),
            ],
            accents: Vec::new(),
            colours: Vec::new(),
        }
    }
}

/// Resolved application palette roles mirrored from the active theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThemePalette {
    pub window: Colour,
    pub window_text: Colour,
    pub base: Colour,
    pub highlight: Colour,
    pub highlighted_text: Colour,
    pub accent: Colour,
    pub disabled_window_text: Colour,
}

impl ThemePalette {
    pub const fn from_theme(resolved: &ResolvedTheme) -> Self {
        Self {
            window: resolved.roles.panel(),
            window_text: resolved.roles.text(),
            base: resolved.roles.field(),
            highlight: resolved.roles.accent(),
            highlighted_text: resolved.roles.on_accent(),
            accent: resolved.roles.accent(),
            disabled_window_text: resolved.roles.disabled(),
        }
    }
}

/// Active theme snapshot combining theme ID, resolved tokens, and palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeState {
    pub id: String,
    pub resolved: ResolvedTheme,
    pub palette: ThemePalette,
}

/// Factory creating an owned [`PortalColourScheme`] seeded with the cached initial scheme.
pub type PortalFactory =
    Arc<dyn Fn(SystemColorScheme, SchemeChangeCallback) -> Arc<PortalColourScheme> + Send + Sync>;

/// Returns the built-in fallback theme matching `theme_type`.
pub const fn fallback_builtin(theme_type: ThemeType) -> BuiltinTheme {
    match theme_type {
        ThemeType::Light => BuiltinTheme::Light,
        ThemeType::Dark => BuiltinTheme::Dark,
        ThemeType::HighContrastLight => BuiltinTheme::HighContrastWhite,
        ThemeType::HighContrastDark => BuiltinTheme::HighContrastBlack,
    }
}

fn builtin_title(builtin: BuiltinTheme) -> &'static str {
    match builtin {
        BuiltinTheme::Light => "Light",
        BuiltinTheme::Dark => "Dark",
        BuiltinTheme::HighContrastWhite => "High Contrast White",
        BuiltinTheme::HighContrastBlack => "High Contrast Black",
    }
}

fn find_file_in(id: &str, plugins: &[PluginTheme]) -> Option<ThemeFile> {
    if let Some(builtin) = BuiltinTheme::from_id(id) {
        return Some(builtin_file(builtin));
    }
    plugins.iter().find(|p| p.id == id).map(|p| p.file.clone())
}

fn find_type_in(id: &str, plugins: &[PluginTheme]) -> Option<ThemeType> {
    if let Some(builtin) = BuiltinTheme::from_id(id) {
        return Some(builtin.theme_type());
    }
    plugins
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.file.theme_type)
}

/// Builds a validated [`ThemeChoice`] from a settings lookup closure and installed plugins.
pub fn choice_from(
    get: impl Fn(&str) -> Option<ThemeSettingValue>,
    plugins: &[PluginTheme],
) -> ThemeChoice {
    let mut choice = ThemeChoice::default();
    if let Some(ThemeSettingValue::Text(id)) = get(THEME_SETTING)
        && find_type_in(&id, plugins).is_some()
    {
        choice.theme = id;
    }
    if let Some(ThemeSettingValue::Bool(follow)) = get(FOLLOW_SYSTEM_SETTING) {
        choice.follow_system = follow;
    }
    if let Some(ThemeSettingValue::Text(id)) = get(PAIR_SETTINGS[0])
        && let Some(t) = find_type_in(&id, plugins)
        && !t.is_dark()
        && !t.is_high_contrast()
    {
        choice.pair[0] = id;
    }
    if let Some(ThemeSettingValue::Text(id)) = get(PAIR_SETTINGS[1])
        && let Some(t) = find_type_in(&id, plugins)
        && t.is_dark()
        && !t.is_high_contrast()
    {
        choice.pair[1] = id;
    }
    if let Some(ThemeSettingValue::List(accents)) = get(ACCENTS_SETTING) {
        choice.accents = accents;
    }
    if let Some(ThemeSettingValue::List(colours)) = get(COLOURS_SETTING) {
        choice.colours = colours;
    }
    choice
}

/// Resolves the effective accent ID for `theme_id` given `accents`, falling back to the theme default.
pub fn accent_choice_for(accents: &[String], theme_id: &str, file: &ThemeFile) -> String {
    let prefix = format!("{theme_id}=");
    for entry in accents {
        if let Some(id) = entry.strip_prefix(&prefix)
            && file.accents.iter().any(|choice| choice.id == id)
        {
            return id.to_owned();
        }
    }
    default_accent(file)
        .map(|choice| choice.id.clone())
        .unwrap_or_else(|| DEFAULT_ACCENT.to_owned())
}

/// Computes the effective theme ID from `choice` and `scheme` (switching light/dark only when following).
pub fn effective_theme_id(
    choice: &ThemeChoice,
    scheme: SystemColorScheme,
    plugins: &[PluginTheme],
) -> String {
    if !choice.follow_system || scheme == SystemColorScheme::Unknown {
        return choice.theme.clone();
    }
    let chosen_type = find_type_in(&choice.theme, plugins).unwrap_or(ThemeType::Dark);
    if chosen_type.is_high_contrast() {
        return match scheme {
            SystemColorScheme::Light => BuiltinTheme::HighContrastWhite.id().to_owned(),
            SystemColorScheme::Dark => BuiltinTheme::HighContrastBlack.id().to_owned(),
            SystemColorScheme::Unknown => choice.theme.clone(),
        };
    }
    match scheme {
        SystemColorScheme::Light => choice.pair[0].clone(),
        SystemColorScheme::Dark => choice.pair[1].clone(),
        SystemColorScheme::Unknown => choice.theme.clone(),
    }
}

fn is_appearance_setting(key: &str) -> bool {
    matches!(
        key,
        THEME_SETTING | FOLLOW_SYSTEM_SETTING | ACCENTS_SETTING | COLOURS_SETTING
    ) || key == PAIR_SETTINGS[0]
        || key == PAIR_SETTINGS[1]
}

struct ThemeManagerInner {
    plugins: Vec<PluginTheme>,
    settings: Option<BTreeMap<String, ThemeSettingValue>>,
    preview: Option<BTreeMap<String, ThemeSettingValue>>,
    forced_system_scheme: Option<SystemColorScheme>,
    forced_platform_scheme: Option<SystemColorScheme>,
    external_portal: Option<Arc<PortalColourScheme>>,
    owned_portal: Option<Arc<PortalColourScheme>>,
    portal_factory: Option<PortalFactory>,
    scheme_cache: Option<PathBuf>,
    current: ThemeState,
    changed_count: usize,
    palette_change_count: usize,
}

impl ThemeManagerInner {
    fn lookup_setting(&self, key: &str) -> Option<ThemeSettingValue> {
        if let Some(preview) = &self.preview
            && let Some(value) = preview.get(key)
        {
            return Some(value.clone());
        }
        self.settings.as_ref().and_then(|map| map.get(key)).cloned()
    }

    fn current_choice(&self) -> ThemeChoice {
        choice_from(|k| self.lookup_setting(k), &self.plugins)
    }

    fn active_portal(&self) -> Option<&Arc<PortalColourScheme>> {
        self.external_portal.as_ref().or(self.owned_portal.as_ref())
    }

    fn system_scheme(&self) -> SystemColorScheme {
        if let Some(forced) = self.forced_system_scheme {
            return forced;
        }
        if let Some(platform) = self.forced_platform_scheme
            && platform != SystemColorScheme::Unknown
        {
            return platform;
        }
        if let Some(portal) = self.active_portal() {
            return portal.scheme();
        }
        SystemColorScheme::Unknown
    }

    fn compute_state(&self) -> ThemeState {
        let choice = self.current_choice();
        let scheme = self.system_scheme();
        let id = effective_theme_id(&choice, scheme, &self.plugins);
        let file =
            find_file_in(&id, &self.plugins).unwrap_or_else(|| builtin_file(BuiltinTheme::Dark));
        let picks: ThemePicks = picks_from_settings(&id, &choice.accents, &choice.colours);
        let resolved = resolve(&file, &picks);
        let palette = ThemePalette::from_theme(&resolved);
        ThemeState {
            id,
            resolved,
            palette,
        }
    }

    fn apply_refresh(&mut self) {
        let next = self.compute_state();
        if next != self.current {
            let palette_changed = next.palette != self.current.palette;
            self.current = next;
            self.changed_count += 1;
            if palette_changed {
                self.palette_change_count += 1;
            }
        }
    }
}

/// Manages active built-in and plugin themes, preview overrides, palette state, and OS scheme following.
pub struct ThemeManager {
    inner: Arc<Mutex<ThemeManagerInner>>,
}

impl Default for ThemeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ThemeManager {
    pub fn new() -> Self {
        let file = builtin_file(BuiltinTheme::Dark);
        let resolved = resolve(&file, &ThemePicks::default());
        let current = ThemeState {
            id: BuiltinTheme::Dark.id().to_owned(),
            resolved,
            palette: ThemePalette::from_theme(&resolved),
        };
        Self {
            inner: Arc::new(Mutex::new(ThemeManagerInner {
                plugins: Vec::new(),
                settings: None,
                preview: None,
                forced_system_scheme: None,
                forced_platform_scheme: None,
                external_portal: None,
                owned_portal: None,
                portal_factory: None,
                scheme_cache: None,
                current,
                changed_count: 0,
                palette_change_count: 0,
            })),
        }
    }

    /// Attaches a settings map (or `None` to revert to defaults) and reconciles the active theme.
    pub fn use_settings(&self, settings: Option<BTreeMap<String, ThemeSettingValue>>) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.settings = settings;
        }
        self.reconcile_portal();
    }

    /// Updates a single setting in the attached settings map, ignoring non-appearance keys for theme changes.
    pub fn set_setting(&self, key: &str, value: ThemeSettingValue) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let map = inner.settings.get_or_insert_with(BTreeMap::new);
            map.insert(key.to_owned(), value);
            if !is_appearance_setting(key) {
                return;
            }
        }
        self.reconcile_portal();
    }

    /// Reads a setting from the attached settings map (ignoring transient preview overrides).
    pub fn setting(&self, key: &str) -> Option<ThemeSettingValue> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.settings.as_ref().and_then(|m| m.get(key)).cloned()
    }

    /// Installs or updates a plugin theme; reinstalling an identical theme emits no change events.
    pub fn install(&self, theme: PluginTheme) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = inner.plugins.iter_mut().find(|p| p.id == theme.id) {
            if *existing == theme {
                return;
            }
            *existing = theme;
        } else {
            inner.plugins.push(theme);
        }
        inner.apply_refresh();
    }

    /// Removes a plugin theme by `id` and falls back any settings referencing it.
    pub fn uninstall(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pos) = inner.plugins.iter().position(|p| p.id == id) else {
            return;
        };
        let removed = inner.plugins.remove(pos);
        Self::fall_back_locked(&mut inner, id, removed.file.theme_type);
        inner.apply_refresh();
    }

    /// Replaces any setting pointing at `id` with the built-in theme for `theme_type`.
    pub fn fall_back_from(&self, id: &str, theme_type: ThemeType) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Self::fall_back_locked(&mut inner, id, theme_type);
        inner.apply_refresh();
    }

    fn fall_back_locked(inner: &mut ThemeManagerInner, id: &str, theme_type: ThemeType) {
        let fallback = fallback_builtin(theme_type).id().to_owned();
        if let Some(settings) = &mut inner.settings {
            for key in [THEME_SETTING, PAIR_SETTINGS[0], PAIR_SETTINGS[1]] {
                if matches!(settings.get(key), Some(ThemeSettingValue::Text(v)) if v == id) {
                    settings.insert(key.to_owned(), ThemeSettingValue::Text(fallback.clone()));
                }
            }
        }
    }

    /// Finds a built-in or installed plugin theme by `id`.
    pub fn find(&self, id: &str) -> Option<ThemeFile> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        find_file_in(id, &inner.plugins)
    }

    /// Lists all built-in themes followed by installed plugin themes.
    pub fn theme_list(&self) -> Vec<ThemeListEntry> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(BuiltinTheme::ALL.len() + inner.plugins.len());
        for builtin in BuiltinTheme::ALL {
            out.push(ThemeListEntry {
                id: builtin.id().to_owned(),
                title: builtin_title(builtin).to_owned(),
                plugin: String::new(),
                theme_type: builtin.theme_type(),
            });
        }
        for plugin in &inner.plugins {
            out.push(ThemeListEntry {
                id: plugin.id.clone(),
                title: plugin.title.clone(),
                plugin: plugin.plugin.clone(),
                theme_type: plugin.file.theme_type,
            });
        }
        out
    }

    /// Applies transient preview overrides without modifying the underlying settings map.
    pub fn preview(&self, overrides: BTreeMap<String, ThemeSettingValue>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.preview = Some(overrides);
        inner.apply_refresh();
    }

    /// Clears transient preview overrides and restores the persisted settings state.
    pub fn end_preview(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.preview = None;
        inner.apply_refresh();
    }

    /// Forces the effective system colour scheme directly (`None` clears the override).
    pub fn force_system_scheme(&self, scheme: Option<SystemColorScheme>) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.forced_system_scheme = scheme;
        }
        self.reconcile_portal();
    }

    /// Forces the platform-reported colour scheme (`None` or `Unknown` falls through to portal).
    pub fn force_platform_scheme(&self, scheme: Option<SystemColorScheme>) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.forced_platform_scheme = scheme;
        }
        self.reconcile_portal();
    }

    /// Attaches or detaches an external [`PortalColourScheme`] watcher.
    pub fn follow_portal(&self, portal: Option<Arc<PortalColourScheme>>) {
        let prev = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let prev = inner.external_portal.take();
            if let Some(p) = &portal {
                inner.external_portal = Some(Arc::clone(p));
            }
            prev
        };
        if let Some(prev) = prev {
            prev.set_on_change(None);
        }
        if let Some(p) = portal {
            p.set_on_change(Some(self.make_portal_callback()));
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.apply_refresh();
    }

    /// Configures the cache file used to seed and persist portal colour-scheme readings.
    pub fn use_scheme_cache(&self, path: Option<PathBuf>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.scheme_cache = path;
    }

    /// Sets the factory invoked lazily when `followSystem` requires a portal watcher.
    pub fn set_portal_factory(&self, factory: Option<PortalFactory>) {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.portal_factory = factory;
        }
        self.reconcile_portal();
    }

    /// Returns the currently effective system colour scheme.
    pub fn system_scheme(&self) -> SystemColorScheme {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.system_scheme()
    }

    /// Returns the currently resolved theme state and palette.
    pub fn current(&self) -> ThemeState {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.current.clone()
    }

    /// Returns the number of theme change notifications emitted so far.
    pub fn changed_count(&self) -> usize {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.changed_count
    }

    /// Returns the number of palette change notifications emitted so far.
    pub fn palette_change_count(&self) -> usize {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.palette_change_count
    }

    /// Resets change and palette counters to zero.
    pub fn reset_counters(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.changed_count = 0;
        inner.palette_change_count = 0;
    }

    fn make_portal_callback(&self) -> SchemeChangeCallback {
        let weak: Weak<Mutex<ThemeManagerInner>> = Arc::downgrade(&self.inner);
        Arc::new(move |scheme| {
            let cache_path = {
                let Some(arc) = weak.upgrade() else {
                    return;
                };
                let mut inner = arc.lock().unwrap_or_else(|e| e.into_inner());
                inner.apply_refresh();
                inner.scheme_cache.clone()
            };
            if let Some(path) = cache_path {
                let _ = write_cached_scheme(&path, scheme);
            }
        })
    }

    fn reconcile_portal(&self) {
        let action: Option<(PortalFactory, Option<PathBuf>)>;
        let mut dropped = None;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let choice = inner.current_choice();
            let platform_known = inner
                .forced_platform_scheme
                .is_some_and(|s| s != SystemColorScheme::Unknown);
            let need_owned = inner.settings.is_some()
                && choice.follow_system
                && inner.forced_system_scheme.is_none()
                && !platform_known
                && inner.external_portal.is_none()
                && inner.portal_factory.is_some();

            if need_owned && inner.owned_portal.is_none() {
                action = inner
                    .portal_factory
                    .clone()
                    .map(|factory| (factory, inner.scheme_cache.clone()));
            } else {
                action = None;
                if !need_owned && inner.owned_portal.is_some() {
                    dropped = inner.owned_portal.take();
                }
                inner.apply_refresh();
            }
        }
        if let Some(p) = dropped {
            p.set_on_change(None);
            drop(p);
        }
        if let Some((factory, cache_path)) = action {
            let initial = cache_path
                .as_deref()
                .map(read_cached_scheme)
                .unwrap_or(SystemColorScheme::Unknown);
            let portal = factory(initial, self.make_portal_callback());
            let observed = portal.scheme();
            let mut extra_drop = None;
            {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if inner.owned_portal.is_none() {
                    inner.owned_portal = Some(portal);
                } else {
                    extra_drop = Some(portal);
                }
                inner.apply_refresh();
            }
            if let Some(p) = extra_drop {
                p.set_on_change(None);
                drop(p);
            } else if observed != initial
                && let Some(path) = cache_path
            {
                let _ = write_cached_scheme(&path, observed);
            }
        }
    }
}

impl Drop for ThemeManager {
    fn drop(&mut self) {
        let (ext, owned) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (inner.external_portal.take(), inner.owned_portal.take())
        };
        if let Some(p) = ext {
            p.set_on_change(None);
        }
        if let Some(p) = owned {
            p.set_on_change(None);
            drop(p);
        }
    }
}
