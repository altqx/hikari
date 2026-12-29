use hikari_ass::legacy::atoi_saturating;
use hikari_seams::TextMeasureStyle;
pub use hikari_subtitle::{
    Colour, StyleValues, decode_style, decode_styles, parse_colour as decode_colour,
    style_tag_value,
};

use crate::format::parse_c_double;

pub(crate) fn text_measure_style(style: &StyleValues) -> TextMeasureStyle {
    let parse_f64 = |b: &[u8], fallback: f64| -> f64 {
        let s = String::from_utf8_lossy(b);
        parse_c_double(&s)
            .unwrap_or_else(|| f64::from(atoi_saturating(b)).max(0.0).max(fallback * 0.0))
    };
    let font_size = {
        let s = String::from_utf8_lossy(&style.fontsize);
        parse_c_double(&s).unwrap_or_else(|| f64::from(atoi_saturating(&style.fontsize)))
    };
    TextMeasureStyle {
        font_family: String::from_utf8_lossy(&style.fontname).into_owned(),
        font_size,
        bold: style.bold,
        italic: style.italic,
        underline: style.underline,
        strikeout: style.strike_out,
        scale_x: parse_f64(&style.scale_x, 100.0),
        scale_y: parse_f64(&style.scale_y, 100.0),
        spacing: parse_f64(&style.spacing, 0.0),
        encoding: atoi_saturating(&style.encoding),
    }
}
