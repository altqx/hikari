use hikari_document::SubtitleDocument;
use hikari_subtitle::{Colour, SharedLine, decode_styles, style_raw_fields};

#[derive(Debug, Clone, Copy)]
struct MatrixHeader {
    k: [f64; 3],
    full_range: bool,
}

fn header(name: &str) -> Option<MatrixHeader> {
    const MATRICES: [(&str, [f64; 3]); 4] = [
        ("601", [0.299, 0.587, 0.114]),
        ("709", [0.2126, 0.7152, 0.0722]),
        ("FCC", [0.3, 0.59, 0.11]),
        ("240M", [0.212, 0.701, 0.087]),
    ];
    let (full_range, suffix) = if let Some(s) = name.strip_prefix("TV.") {
        (false, s)
    } else {
        (true, name.strip_prefix("PC.")?)
    };
    MATRICES
        .iter()
        .find(|(m, _)| *m == suffix)
        .map(|(_, k)| MatrixHeader { k: *k, full_range })
}

fn product(m: &[f64; 9], v: [f64; 3]) -> [f64; 3] {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
        m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
    ]
}

fn channel(value: f64) -> i64 {
    let truncated = (value + 0.5) as i64;
    truncated.clamp(0, 255)
}

fn bgr_hex(c: Colour) -> [u8; 6] {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    [
        DIGITS[((c.b >> 4) & 0xF) as usize],
        DIGITS[(c.b & 0xF) as usize],
        DIGITS[((c.g >> 4) & 0xF) as usize],
        DIGITS[(c.g & 0xF) as usize],
        DIGITS[((c.r >> 4) & 0xF) as usize],
        DIGITS[(c.r & 0xF) as usize],
    ]
}

fn convert_tags(text: &mut Vec<u8>, conversion: &MatrixConversion) -> bool {
    let mut changed = false;
    let mut block = false;
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'{' || text[i] == b'}' {
            block = text[i] == b'{';
            i += 1;
            continue;
        }
        if !block || text[i] != b'\\' {
            i += 1;
            continue;
        }
        let mut p = i + 1;
        if p < text.len() && (b'1'..=b'4').contains(&text[p]) {
            p += 1;
        }
        if p >= text.len() || text[p] != b'c' {
            i += 1;
            continue;
        }
        p += 1;
        while p < text.len() && (text[p] == b'&' || text[p] == b'H') {
            p += 1;
        }
        let start = p;
        while p < text.len() && text[p].is_ascii_hexdigit() {
            p += 1;
        }
        let digits = p - start;
        if digits == 0 || digits > 8 {
            i += 1;
            continue;
        }
        let mut value: u64 = 0;
        for &b in &text[start..p] {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u64,
                b'A'..=b'F' => (b - b'A' + 10) as u64,
                b'a'..=b'f' => (b - b'a' + 10) as u64,
                _ => 0,
            };
            value = (value << 4) | d;
        }
        let colour = Colour {
            r: (value & 0xFF) as i64,
            g: ((value >> 8) & 0xFF) as i64,
            b: ((value >> 16) & 0xFF) as i64,
            a: 0,
        };
        let kept = digits.saturating_sub(6);
        let replacement = bgr_hex(conversion.convert(colour));
        text.splice((start + kept)..p, replacement);
        changed = true;
        i = start + kept + 6;
    }
    changed
}

/// Converts RGB colours between two YCbCr matrices, matching Aegisub's `ycbcr_converter`.
#[derive(Debug, Clone, Copy)]
pub struct MatrixConversion {
    to_ycbcr: [f64; 9],
    from_ycbcr: [f64; 9],
    shift_to: [f64; 3],
    shift_from: [f64; 3],
}

/// True when `name` is `"TV."` or `"PC."` followed by `601`, `709`, `FCC`, or `240M`.
pub fn names_convertible_matrix(name: &str) -> bool {
    header(name).is_some()
}

impl MatrixConversion {
    /// Builds a conversion when both matrix names are convertible and distinct.
    pub fn between(from: &str, to: &str) -> Option<Self> {
        let source = header(from)?;
        let target = header(to)?;
        if from == to {
            return None;
        }
        let [kr, kg, kb] = source.k;
        let rows = if source.full_range {
            [1.0, 0.5, 0.5]
        } else {
            [219.0 / 255.0, 112.0 / 255.0, 112.0 / 255.0]
        };
        let to_ycbcr = [
            kr * rows[0],
            kg * rows[0],
            kb * rows[0],
            -kr / (1.0 - kb) * rows[1],
            -kg / (1.0 - kb) * rows[1],
            rows[1],
            rows[2],
            -kg / (1.0 - kr) * rows[2],
            -kb / (1.0 - kr) * rows[2],
        ];
        let shift_to = if source.full_range {
            [0.0, 128.0, 128.0]
        } else {
            [16.0, 128.0, 128.0]
        };

        let [kr, kg, kb] = target.k;
        let columns = if target.full_range {
            [1.0, 2.0, 2.0]
        } else {
            [255.0 / 219.0, 255.0 / 112.0, 255.0 / 112.0]
        };
        let from_ycbcr = [
            columns[0],
            0.0,
            (1.0 - kr) * columns[2],
            columns[0],
            -(1.0 - kb) * kb / kg * columns[1],
            -(1.0 - kr) * kr / kg * columns[2],
            columns[0],
            (1.0 - kb) * columns[1],
            0.0,
        ];
        let shift_from = if target.full_range {
            [0.0, -128.0, -128.0]
        } else {
            [-16.0, -128.0, -128.0]
        };

        Some(Self {
            to_ycbcr,
            from_ycbcr,
            shift_to,
            shift_from,
        })
    }

    /// Converts RGB channels while keeping alpha unchanged.
    pub fn convert(&self, colour: Colour) -> Colour {
        let mut ycbcr = product(
            &self.to_ycbcr,
            [colour.r as f64, colour.g as f64, colour.b as f64],
        );
        for i in 0..3 {
            ycbcr[i] += self.shift_to[i] + self.shift_from[i];
        }
        let rgb = product(&self.from_ycbcr, ycbcr);
        Colour {
            r: channel(rgb[0]),
            g: channel(rgb[1]),
            b: channel(rgb[2]),
            a: colour.a,
        }
    }
}

/// Converts every Style colour and every `\c`/`\1c`-`\4c` tag in dialogue lines, skipping karaoke template/code comments.
pub fn convert_colours(
    document: &mut SubtitleDocument,
    conversion: &MatrixConversion,
    change_version: u64,
) {
    let styles = decode_styles(document);
    for (i, original) in styles.iter().enumerate() {
        let mut s = original.clone();
        s.primary = conversion.convert(s.primary);
        s.secondary = conversion.convert(s.secondary);
        s.outline = conversion.convert(s.outline);
        s.back = conversion.convert(s.back);
        if s.primary != original.primary
            || s.secondary != original.secondary
            || s.outline != original.outline
            || s.back != original.back
        {
            document.edit_style(i, style_raw_fields(&s));
        }
    }
    document.update_lines(|line| {
        if line.unparsed
            || (line.comment
                && (line.effect.starts_with(b"template") || line.effect.starts_with(b"code")))
        {
            return None;
        }
        let mut text = line.text.clone();
        let mut translation = line.translation().to_vec();
        let changed_text = convert_tags(&mut text, conversion);
        let changed_tl = convert_tags(&mut translation, conversion);
        if !changed_text && !changed_tl {
            return None;
        }
        let mut next = (**line).clone();
        next.text = text;
        next.set_translation(translation);
        next.edited = true;
        if change_version != 0 {
            next.change_version = change_version;
        } else {
            next.change_version = next.change_version.wrapping_add(1).max(1);
        }
        Some(SharedLine::new(next))
    });
}
