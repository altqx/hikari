use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{Context, Entity, EventEmitter, Subscription};
use hikari_settings::{WindowId as SettingsWindowId, ids};
use hikari_theme::{BuiltinTheme, ThemeType};

use crate::adapters::{SettingsChanged, SettingsEntity};

/// Window classification used to decide whether a window receives a themed native title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TitleBarWindowKind {
    Normal,
    Dialog,
    Tool,
    Popup,
    ToolTip,
    SplashScreen,
    Foreign,
}

/// Metadata describing a window registered with [`TitleBarThemeCoordinator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TitleBarWindowSpec {
    pub id: u64,
    pub kind: TitleBarWindowKind,
    pub is_top_level: bool,
    pub frameless: bool,
}

impl TitleBarWindowSpec {
    pub const fn new(
        id: u64,
        kind: TitleBarWindowKind,
        is_top_level: bool,
        frameless: bool,
    ) -> Self {
        Self {
            id,
            kind,
            is_top_level,
            frameless,
        }
    }
}

/// Returns whether a window described by `spec` should receive a themed native title bar.
pub const fn is_themed_title_bar(spec: &TitleBarWindowSpec) -> bool {
    if !spec.is_top_level || spec.frameless {
        return false;
    }
    !matches!(
        spec.kind,
        TitleBarWindowKind::Popup
            | TitleBarWindowKind::ToolTip
            | TitleBarWindowKind::SplashScreen
            | TitleBarWindowKind::Foreign
    )
}

/// OS colour-scheme preference used when `appearance.followSystem` is enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SystemColorScheme {
    #[default]
    Unknown,
    Light,
    Dark,
}

/// Platform backend hook that applies and reads native title-bar dark mode per window.
pub trait TitleBarDarkModeBackend: Send + Sync {
    fn set_dark(&self, window_id: u64, dark: bool);
    fn is_dark(&self, window_id: u64) -> Option<bool>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ThemePreview {
    theme_id: String,
    follow_system: bool,
}

/// Events emitted when [`TitleBarThemeCoordinator`] updates framed windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarThemeEvent {
    Updated { dark: bool },
}

/// Synchronizes native title-bar dark mode across all framed top-level windows
/// whenever theme settings, theme previews, system colour scheme, or palette change.
pub struct TitleBarThemeCoordinator {
    settings: Entity<SettingsEntity>,
    backend: Arc<dyn TitleBarDarkModeBackend>,
    windows: BTreeMap<u64, TitleBarWindowSpec>,
    system_scheme: SystemColorScheme,
    preview: Option<ThemePreview>,
    _settings_sub: Subscription,
}

impl EventEmitter<TitleBarThemeEvent> for TitleBarThemeCoordinator {}

impl TitleBarThemeCoordinator {
    pub fn new(
        settings: Entity<SettingsEntity>,
        backend: Arc<dyn TitleBarDarkModeBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(
            &settings,
            |this, _settings, _event: &SettingsChanged, cx| {
                this.apply_all(cx);
            },
        );
        Self {
            settings,
            backend,
            windows: BTreeMap::new(),
            system_scheme: SystemColorScheme::Unknown,
            preview: None,
            _settings_sub: sub,
        }
    }

    pub fn resolved_theme_id(&self, cx: &gpui::App) -> String {
        let store = self.settings.read(cx);
        let (theme_id, follow_system) = match &self.preview {
            Some(preview) => (preview.theme_id.clone(), preview.follow_system),
            None => (
                store.text(ids::APPEARANCE_THEME, SettingsWindowId(0)),
                store.boolean(ids::APPEARANCE_FOLLOW_SYSTEM, SettingsWindowId(0)),
            ),
        };
        let system_dark = match self.system_scheme {
            SystemColorScheme::Light => Some(false),
            SystemColorScheme::Dark => Some(true),
            SystemColorScheme::Unknown => None,
        };
        BuiltinTheme::effective(&theme_id, follow_system, system_dark, |side| {
            store.text(theme_pair_setting(side), SettingsWindowId(0))
        })
        .id()
        .to_owned()
    }

    pub fn current_theme_type(&self, cx: &gpui::App) -> ThemeType {
        let id = self.resolved_theme_id(cx);
        BuiltinTheme::from_id(&id)
            .map(BuiltinTheme::theme_type)
            .unwrap_or(ThemeType::Dark)
    }

    pub fn is_current_dark(&self, cx: &gpui::App) -> bool {
        self.current_theme_type(cx).is_dark()
    }

    pub fn register_window(&mut self, spec: TitleBarWindowSpec, cx: &mut Context<Self>) {
        self.windows.insert(spec.id, spec);
        if is_themed_title_bar(&spec) {
            let dark = self.is_current_dark(cx);
            self.backend.set_dark(spec.id, dark);
        }
    }

    pub fn unregister_window(&mut self, window_id: u64) {
        self.windows.remove(&window_id);
    }

    pub fn set_system_scheme(&mut self, scheme: SystemColorScheme, cx: &mut Context<Self>) {
        if self.system_scheme == scheme {
            return;
        }
        self.system_scheme = scheme;
        self.apply_all(cx);
    }

    pub fn begin_preview(
        &mut self,
        theme_id: impl Into<String>,
        follow_system: bool,
        cx: &mut Context<Self>,
    ) {
        self.preview = Some(ThemePreview {
            theme_id: theme_id.into(),
            follow_system,
        });
        self.apply_all(cx);
    }

    pub fn end_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.take().is_some() {
            self.apply_all(cx);
        }
    }

    /// Re-applies dark mode to every framed window after a platform palette refresh.
    pub fn on_palette_changed(&mut self, cx: &mut Context<Self>) {
        self.apply_all(cx);
    }

    pub fn backend_is_dark(&self, window_id: u64) -> Option<bool> {
        self.backend.is_dark(window_id)
    }

    fn apply_all(&mut self, cx: &mut Context<Self>) {
        let dark = self.is_current_dark(cx);
        for spec in self.windows.values() {
            if is_themed_title_bar(spec) {
                self.backend.set_dark(spec.id, dark);
            }
        }
        cx.emit(TitleBarThemeEvent::Updated { dark });
        cx.notify();
    }
}

pub const fn theme_pair_setting(side: ThemeType) -> &'static str {
    match side {
        ThemeType::Light => ids::APPEARANCE_LIGHT_THEME,
        ThemeType::Dark => ids::APPEARANCE_DARK_THEME,
        ThemeType::HighContrastLight => ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
        ThemeType::HighContrastDark => ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME,
    }
}
