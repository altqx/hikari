use std::rc::Rc;

use gpui::{AnyView, App, Context, Entity, EventEmitter, Global, Window};
use hikari_settings::WindowId;

/// The families a font catalogue bar lists, and the family its Add and Manage buttons act on.
#[derive(Default)]
pub struct FontCatalogBarFonts {
    fonts: Vec<String>,
    font_name: String,
    project_window: Option<WindowId>,
}

/// Emitted when [`FontCatalogBarFonts::fonts`] changes.
#[derive(Clone, Copy, Debug)]
pub struct FontCatalogBarFontsChanged;

impl EventEmitter<FontCatalogBarFontsChanged> for FontCatalogBarFonts {}

impl FontCatalogBarFonts {
    /// Families listed for the bar's catalogue and character filter.
    pub fn fonts(&self) -> &[String] {
        &self.fonts
    }

    /// Replaces the listed families; the bar calls this when its catalogue, its filter or the catalogues change.
    pub fn set_fonts(&mut self, fonts: Vec<String>, cx: &mut Context<Self>) {
        if fonts != self.fonts {
            self.fonts = fonts;
            cx.emit(FontCatalogBarFontsChanged);
            cx.notify();
        }
    }

    /// The family the bar adds to catalogues and opens the catalogue window for.
    pub fn font_name(&self) -> &str {
        &self.font_name
    }

    /// Set by the host from its font field.
    pub fn set_font_name(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.font_name = name.into();
        cx.notify();
    }

    /// The shell window whose Project's font folders the bar lists too; `None` lists none.
    pub fn project_window(&self) -> Option<WindowId> {
        self.project_window
    }

    /// Set by the host to the shell window it edits for, which a separate dialog window can't infer.
    pub fn set_project_window(&mut self, window: Option<WindowId>, cx: &mut Context<Self>) {
        if window != self.project_window {
            self.project_window = window;
            cx.notify();
        }
    }
}

/// A font catalogue bar: its view and the shared [`FontCatalogBarFonts`] it fills.
#[derive(Clone)]
pub struct FontCatalogBarHandle {
    pub view: AnyView,
    pub fonts: Entity<FontCatalogBarFonts>,
}

/// Builds font catalogue bars for crates that can't depend on the fonts UI.
pub trait FontCatalogBarProvider: 'static {
    fn build(&self, window: &mut Window, cx: &mut App) -> FontCatalogBarHandle;
}

/// The registered [`FontCatalogBarProvider`].
#[derive(Clone)]
pub struct FontCatalogBarRegistry(pub Rc<dyn FontCatalogBarProvider>);

impl Global for FontCatalogBarRegistry {}

pub fn register_font_catalog_bar_provider(provider: impl FontCatalogBarProvider, cx: &mut App) {
    cx.set_global(FontCatalogBarRegistry(Rc::new(provider)));
}

/// Builds a font catalogue bar, or `None` when no provider is registered.
pub fn build_font_catalog_bar(window: &mut Window, cx: &mut App) -> Option<FontCatalogBarHandle> {
    let provider = cx.try_global::<FontCatalogBarRegistry>()?.0.clone();
    Some(provider.build(window, cx))
}
