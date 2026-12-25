use gpui::{
    AnyView, App, AppContext as _, Context, Entity, Font, FontFallbacks, FontWeight, Global,
    IntoElement, ParentElement as _, Pixels, Render, Result, SharedString, Styled, Task, Window,
    WindowHandle, WindowOptions, div, font, px,
};

pub const DEFAULT_UI_FONT_FAMILY: &str = "Noto Sans";
pub const DEFAULT_MONO_FONT_FAMILY: &str = "Noto Sans Mono";
pub const DEFAULT_UI_FONT_FALLBACKS: &[&str] = &["Noto Sans Thai Looped", "Noto Sans"];
pub const DEFAULT_UI_FONT_POINTS: f32 = 10.0;
const MONOSPACE_FAMILY: &str = DEFAULT_MONO_FONT_FAMILY;
const BODY_REFERENCE: f32 = 13.0;
const MIN_ROLE_POINTS: f32 = 8.0;

/// How a [`TypeRole`] derives its pixel size from the program font, one variant per qt-final idiom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoleScale {
    /// `TypeRoles.sized(font, reference)`: program points × reference / 13, at least 8 pt, which Qt
    /// rounds to half points before the whole pixel.
    Reference(f32),
    /// `DialogWindow.fontAt(reference)`: as [`RoleScale::Reference`], without the least size.
    Unbounded(f32),
    /// `Math.round(Qt.application.font.pixelSize * factor)`.
    PixelFactor(f32),
    /// `Math.max(min, Qt.application.font.pixelSize - by)`.
    PixelsLess { by: f32, min: f32 },
}

/// A typography role: a size rule relative to the program font and a weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeRole {
    pub scale: RoleScale,
    pub weight: FontWeight,
}

impl TypeRole {
    /// `DialogWindow.fontAt(14, Font.DemiBold)`: the text a dialog asks or states first.
    pub const DIALOG_TITLE: Self = Self::dialog(14.0, FontWeight::SEMIBOLD);
    pub const BODY: Self = Self::new(13.0, FontWeight::NORMAL);
    pub const BODY_STRONG: Self = Self::new(13.0, FontWeight::SEMIBOLD);
    pub const SMALL: Self = Self::new(12.0, FontWeight::NORMAL);
    pub const SMALL_STRONG: Self = Self::new(12.0, FontWeight::SEMIBOLD);
    pub const CAPTION: Self = Self::new(11.0, FontWeight::NORMAL);
    pub const CAPTION_MEDIUM: Self = Self::new(11.0, FontWeight::MEDIUM);
    pub const TINY: Self = Self::new(10.0, FontWeight::NORMAL);
    pub const NOTE: Self = Self::pixel_factor(0.85, FontWeight::NORMAL);
    /// qt-final `MenuHeading`.
    pub const NOTE_BOLD: Self = Self::pixel_factor(0.85, FontWeight::BOLD);

    pub const fn new(reference: f32, weight: FontWeight) -> Self {
        Self {
            scale: RoleScale::Reference(reference),
            weight,
        }
    }

    /// A text of a qt-final `DialogWindow`, sized by its `fontAt`.
    pub const fn dialog(reference: f32, weight: FontWeight) -> Self {
        Self {
            scale: RoleScale::Unbounded(reference),
            weight,
        }
    }

    pub const fn pixel_factor(factor: f32, weight: FontWeight) -> Self {
        Self {
            scale: RoleScale::PixelFactor(factor),
            weight,
        }
    }

    pub const fn pixels_less(by: f32, min: f32, weight: FontWeight) -> Self {
        Self {
            scale: RoleScale::PixelsLess { by, min },
            weight,
        }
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
    /// The platform's `monospace` family, as qt-final's `font.family: "monospace"`.
    pub mono_family: SharedString,
    pub mono_line_height: Pixels,
}

impl Global for UiFont {}

/// Maps a configured family, or the generic `monospace`, to the family the platform font provider draws.
#[derive(Clone, Copy)]
pub struct UiFontResolver(pub fn(&str) -> String);

impl Global for UiFontResolver {}

impl UiFont {
    pub fn new(family: SharedString, points: f32, cx: &App) -> Self {
        let family = Self::resolve_family(family, cx);
        let mono_family = Self::resolve_family(SharedString::new_static(MONOSPACE_FAMILY), cx);
        let size = px(points_to_px(points));
        Self {
            line_height: Self::font_height(&family, size, cx),
            mono_line_height: Self::font_height(&mono_family, size, cx),
            family,
            mono_family,
            points,
            size,
        }
    }

    /// The line height of `size` monospace text.
    pub fn mono_text_line_height(&self, size: Pixels, cx: &App) -> Pixels {
        Self::font_height(&self.mono_family, size, cx)
    }

    pub fn text_line_height(&self, size: Pixels, cx: &App) -> Pixels {
        Self::font_height(&self.family, size, cx)
    }

    pub fn default_fallbacks() -> FontFallbacks {
        FontFallbacks::from_fonts(
            DEFAULT_UI_FONT_FALLBACKS
                .iter()
                .map(|&family| family.to_owned())
                .collect(),
        )
    }

    pub fn font(&self) -> Font {
        Font {
            fallbacks: Some(Self::default_fallbacks()),
            ..font(self.family.clone())
        }
    }

    pub fn mono_font(&self) -> Font {
        Font {
            fallbacks: Some(Self::default_fallbacks()),
            ..font(self.mono_family.clone())
        }
    }

    fn font_height(family: &SharedString, size: Pixels, cx: &App) -> Pixels {
        let text = cx.text_system();
        let id = text.resolve_font(&Font {
            fallbacks: Some(Self::default_fallbacks()),
            ..font(family.clone())
        });
        let ascent = f32::from(text.ascent(id, size));
        // GPUI's platform backends report descent below the baseline as a negative value.
        let descent = f32::from(text.descent(id, size)).abs();
        // Qt adds the two in 1/64 px and rounds a text line's height up.
        let sixty_fourths = ((ascent + descent) * 64.0).round();
        px((sixty_fourths / 64.0).ceil())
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

    pub fn mono_family(cx: &App) -> SharedString {
        Self::current(cx).mono_family
    }

    /// Height of one line of body text in the program font, as Qt's `QFontMetrics::height()`.
    pub fn label_height(cx: &App) -> Pixels {
        Self::current(cx).line_height
    }

    fn scaled_size(&self, reference: f32) -> f32 {
        let points = self.points * reference / BODY_REFERENCE;
        points_to_px((points * 2.0).round() / 2.0)
    }

    pub fn role_size(&self, role: TypeRole) -> Pixels {
        let body = f32::from(self.size);
        px(match role.scale {
            RoleScale::Reference(reference) => self
                .scaled_size(reference)
                .max(points_to_px(MIN_ROLE_POINTS)),
            RoleScale::Unbounded(reference) => self.scaled_size(reference),
            RoleScale::PixelFactor(factor) => (body * factor).round(),
            RoleScale::PixelsLess { by, min } => (body - by).max(min),
        })
    }

    pub fn role_line_height(&self, role: TypeRole) -> Pixels {
        px(
            (f32::from(self.line_height) * f32::from(self.role_size(role)) / f32::from(self.size))
                .round(),
        )
    }

    pub fn mono_role_line_height(&self, role: TypeRole, cx: &App) -> Pixels {
        self.mono_text_line_height(self.role_size(role), cx)
    }

    /// Height of one line inside a text field, as Qt's `TextInput.contentHeight`.
    pub fn field_text_height(&self, role: TypeRole, cx: &App) -> Pixels {
        Self::font_height(&self.family, self.role_size(role), cx)
    }

    pub fn install(family: SharedString, points: f32, cx: &mut App) {
        let next = Self::new(family, points, cx);
        cx.set_global(next);
    }
}

pub trait UiFontStyled: Styled + Sized {
    fn ui_font(mut self, cx: &App) -> Self {
        let f = UiFont::current(cx);
        self.text_style().font_fallbacks = Some(UiFont::default_fallbacks());
        self.font_family(f.family)
            .text_size(f.size)
            .line_height(f.line_height)
    }

    fn type_role(self, role: TypeRole, cx: &App) -> Self {
        let f = UiFont::current(cx);
        self.text_size(f.role_size(role))
            .line_height(f.role_line_height(role))
            .font_weight(role.weight)
    }

    /// Like [`Self::type_role`], in the monospace font.
    fn mono_role(mut self, role: TypeRole, cx: &App) -> Self {
        let f = UiFont::current(cx);
        self.text_style().font_fallbacks = Some(UiFont::default_fallbacks());
        self.text_size(f.role_size(role))
            .line_height(f.mono_role_line_height(role, cx))
            .font_family(f.mono_family)
            .font_weight(role.weight)
    }

    fn mono_font(mut self, cx: &App) -> Self {
        let f = UiFont::current(cx);
        self.text_style().font_fallbacks = Some(UiFont::default_fallbacks());
        self.font_family(f.mono_family)
            .text_size(f.size)
            .line_height(f.mono_line_height)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn at(points: f32) -> UiFont {
        UiFont {
            family: SharedString::new_static("Noto Sans"),
            points,
            size: px(points_to_px(points)),
            line_height: px(18.0),
            mono_family: SharedString::new_static(DEFAULT_MONO_FONT_FAMILY),
            mono_line_height: px(16.0),
        }
    }

    #[test]
    fn role_sizes_follow_each_qt_final_rule_across_program_sizes() {
        let menu_less = TypeRole::pixels_less(1.0, 10.0, FontWeight::NORMAL);
        let bold = |reference| TypeRole::new(reference, FontWeight::BOLD);
        let cases = [
            (10.0, TypeRole::BODY, 13.0),
            (10.0, TypeRole::SMALL, 12.0),
            (10.0, TypeRole::TINY, 11.0),
            (10.0, TypeRole::NOTE_BOLD, 11.0),
            (10.0, menu_less, 12.0),
            (10.0, TypeRole::DIALOG_TITLE, 15.0),
            (10.0, bold(18.0), 19.0),
            (10.0, bold(20.0), 21.0),
            (16.0, bold(18.0), 29.0),
            (17.0, bold(13.5), 23.0),
            (14.0, TypeRole::SMALL, 17.0),
            (14.0, TypeRole::NOTE, 16.0),
            (14.0, menu_less, 18.0),
            (8.0, TypeRole::TINY, 11.0),
            (8.0, TypeRole::NOTE, 9.0),
            (8.0, TypeRole::dialog(12.0, FontWeight::NORMAL), 10.0),
            (8.0, menu_less, 10.0),
        ];
        for (points, role, want) in cases {
            assert_eq!(at(points).role_size(role), px(want), "{points} pt {role:?}");
        }
    }
}
