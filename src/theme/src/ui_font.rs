use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FontWeight, Global, IntoElement,
    ParentElement as _, Pixels, Render, Result, SharedString, Styled, Task, Window, WindowHandle,
    WindowOptions, div, font, px,
};

pub const DEFAULT_UI_FONT_FAMILY: &str = "Tahoma";
pub const DEFAULT_UI_FONT_POINTS: f32 = 10.0;
const BODY_REFERENCE: f32 = 13.0;
const MIN_ROLE_POINTS: f32 = 8.0;

/// A typography role: a size on HikariSub's 13-unit reference scale and a weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeRole {
    pub reference: f32,
    pub weight: FontWeight,
}

impl TypeRole {
    pub const BODY: Self = Self::new(13.0, FontWeight::NORMAL);
    pub const BODY_STRONG: Self = Self::new(13.0, FontWeight::SEMIBOLD);
    pub const SMALL: Self = Self::new(12.0, FontWeight::NORMAL);
    pub const SMALL_STRONG: Self = Self::new(12.0, FontWeight::SEMIBOLD);
    pub const CAPTION: Self = Self::new(11.0, FontWeight::NORMAL);
    pub const CAPTION_MEDIUM: Self = Self::new(11.0, FontWeight::MEDIUM);
    pub const TINY: Self = Self::new(10.0, FontWeight::NORMAL);

    pub const fn new(reference: f32, weight: FontWeight) -> Self {
        Self { reference, weight }
    }
}

/// Qt's point-to-pixel rule: 96 logical DPI, rounded to a whole pixel size before layout.
pub fn points_to_px(points: f32) -> f32 {
    (points * 96.0 / 72.0).round()
}

/// The program font (`program.font`, `program.fontSize`) every window's text starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct UiFont {
    pub family: SharedString,
    pub points: f32,
    pub size: Pixels,
    pub line_height: Pixels,
}

impl Global for UiFont {}

/// Maps a configured family, or the generic `monospace`, to the family the platform font provider draws.
#[derive(Clone, Copy)]
pub struct UiFontResolver(pub fn(&str) -> String);

impl Global for UiFontResolver {}

impl UiFont {
    pub fn new(family: SharedString, points: f32, cx: &App) -> Self {
        let family = Self::resolve_family(family, cx);
        let size = px(points_to_px(points));
        let text = cx.text_system();
        let id = text.resolve_font(&font(family.clone()));
        let ascent = f32::from(text.ascent(id, size));
        // GPUI's platform backends report descent below the baseline as a negative value.
        let descent = f32::from(text.descent(id, size)).abs();
        let line_height = px((ascent + descent).max(f32::from(size) * 1.2).round());
        Self {
            family,
            points,
            size,
            line_height,
        }
    }

    pub fn resolve_family(family: SharedString, cx: &App) -> SharedString {
        match cx.try_global::<UiFontResolver>() {
            Some(resolver) => SharedString::from((resolver.0)(&family)),
            None => family,
        }
    }

    pub fn current(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_else(|| {
            Self::new(
                SharedString::new_static(DEFAULT_UI_FONT_FAMILY),
                DEFAULT_UI_FONT_POINTS,
                cx,
            )
        })
    }

    /// Height of one line of body text in the program font, as Qt's `QFontMetrics::height()`.
    pub fn label_height(cx: &App) -> Pixels {
        Self::current(cx).line_height
    }

    pub fn role_size(&self, role: TypeRole) -> Pixels {
        let points = (self.points * role.reference / BODY_REFERENCE).max(MIN_ROLE_POINTS);
        px(points_to_px(points))
    }

    pub fn role_line_height(&self, role: TypeRole) -> Pixels {
        px(
            (f32::from(self.line_height) * f32::from(self.role_size(role)) / f32::from(self.size))
                .round(),
        )
    }

    pub fn install(family: SharedString, points: f32, cx: &mut App) {
        let next = Self::new(family, points, cx);
        cx.set_global(next);
    }
}

pub trait UiFontStyled: Styled + Sized {
    fn ui_font(self, cx: &App) -> Self {
        let f = UiFont::current(cx);
        self.font_family(f.family)
            .text_size(f.size)
            .line_height(f.line_height)
    }
}

impl<T: Styled> UiFontStyled for T {}

/// Window root that draws its view in the program font, as every qt-final window did.
pub struct UiFontRoot {
    view: AnyView,
}

impl Render for UiFontRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().ui_font(cx).child(self.view.clone())
    }
}

/// Opens a HikariSub window: `App::open_window` with the root wrapped in [`UiFontRoot`].
pub fn open_hikari_window<V: Render>(
    cx: &mut App,
    options: WindowOptions,
    build_root_view: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<Result<WindowHandle<UiFontRoot>>> {
    cx.open_window(options, move |window, cx| {
        let view = build_root_view(window, cx);
        cx.new(|_| UiFontRoot { view: view.into() })
    })
}
