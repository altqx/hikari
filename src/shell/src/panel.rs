use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyView, App, Global, Pixels, Size, Window, px, size};

/// Stable identifier for a dockable or floating workspace panel.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PanelId(pub Cow<'static, str>);

impl PanelId {
    pub const fn static_id(id: &'static str) -> Self {
        Self(Cow::Borrowed(id))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl From<&'static str> for PanelId {
    fn from(value: &'static str) -> Self {
        Self::static_id(value)
    }
}

impl From<String> for PanelId {
    fn from(value: String) -> Self {
        Self(Cow::Owned(value))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PanelPlacement {
    #[default]
    Center,
    Left,
    Right,
    Top,
    Bottom,
    Floating,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelMeta {
    pub id: PanelId,
    pub title_ftl: Cow<'static, str>,
    pub icon: Option<Cow<'static, str>>,
    pub default_placement: PanelPlacement,
    pub minimum_body_hint: Size<Pixels>,
    pub closable: bool,
    pub singleton: bool,
    pub show_in_view_menu: bool,
    pub toggle_command: Option<Cow<'static, str>>,
}

impl PanelMeta {
    pub fn new(id: impl Into<PanelId>, title_ftl: impl Into<Cow<'static, str>>) -> Self {
        Self {
            id: id.into(),
            title_ftl: title_ftl.into(),
            icon: None,
            default_placement: PanelPlacement::Center,
            minimum_body_hint: size(px(200.0), px(120.0)),
            closable: true,
            singleton: true,
            show_in_view_menu: true,
            toggle_command: None,
        }
    }
}

/// Registration contract implemented by every L3 panel crate and consumed by `hikari-dock` and `hikari-app`.
pub trait PanelRegistration: Send + Sync + 'static {
    fn meta(&self) -> PanelMeta;

    /// Constructs the panel body lazily on its first open.
    fn build(&self, window: &mut Window, cx: &mut App) -> AnyView;

    /// Minimum body size hint used by layout before the body view has been built.
    fn minimum_body_hint(&self) -> Size<Pixels> {
        self.meta().minimum_body_hint
    }
}

/// Registry of available panels, supporting lazy construction and retention after close.
#[derive(Default)]
pub struct PanelRegistry {
    entries: HashMap<String, Arc<dyn PanelRegistration>>,
    order: Vec<String>,
}

impl Global for PanelRegistry {}

impl PanelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<P: PanelRegistration>(&mut self, panel: P) {
        self.register_arc(Arc::new(panel));
    }

    pub fn register_arc(&mut self, panel: Arc<dyn PanelRegistration>) {
        let key = panel.meta().id.as_str().to_owned();
        if !self.entries.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.entries.insert(key, panel);
    }

    pub fn unregister(&mut self, id: &str) -> bool {
        if self.entries.remove(id).is_some() {
            self.order.retain(|k| k != id);
            true
        } else {
            false
        }
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn PanelRegistration>> {
        self.entries.get(id)
    }

    pub fn meta(&self, id: &str) -> Option<PanelMeta> {
        self.entries.get(id).map(|p| p.meta())
    }

    pub fn minimum_body_hint(&self, id: &str) -> Option<Size<Pixels>> {
        self.entries.get(id).map(|p| p.minimum_body_hint())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn list(&self) -> Vec<PanelMeta> {
        self.order
            .iter()
            .filter_map(|id| self.entries.get(id).map(|p| p.meta()))
            .collect()
    }

    pub fn build(&self, id: &str, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        self.entries.get(id).map(|p| p.build(window, cx))
    }
}

/// Per-window lazy cache of built panel bodies (built on first open, kept after close).
#[derive(Default)]
pub struct LazyPanelBodies {
    built: HashMap<String, AnyView>,
}

impl LazyPanelBodies {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_built(&self, id: &str) -> bool {
        self.built.contains_key(id)
    }

    pub fn get(&self, id: &str) -> Option<&AnyView> {
        self.built.get(id)
    }

    pub fn ensure_built(
        &mut self,
        registry: &PanelRegistry,
        id: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        if let Some(existing) = self.built.get(id) {
            return Some(existing.clone());
        }
        let view = registry.build(id, window, cx)?;
        self.built.insert(id.to_owned(), view.clone());
        Some(view)
    }

    pub fn drop_body(&mut self, id: &str) -> bool {
        self.built.remove(id).is_some()
    }

    pub fn built_count(&self) -> usize {
        self.built.len()
    }
}
