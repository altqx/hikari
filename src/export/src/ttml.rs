use std::collections::{BTreeMap, BTreeSet};

use hikari_subtitle::{Colour, StyleValues};

use crate::export::{ExportLoss, ExportOptions, TtmlProfile};
use crate::flat::{
    Flat, Look, PlayRes, clock, decimal, hex, identifier_for, joined_rows, leading_double, look_of,
    rgb_of,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Band {
    Top = 0,
    Middle = 1,
    Bottom = 2,
}

const REGION_IDS: [&[u8]; 3] = [b"top", b"middle", b"bottom"];
const VERTICAL_REGION_IDS: [&[u8]; 3] = [b"top_vertical", b"middle_vertical", b"bottom_vertical"];

fn region_id(band: Band, vertical: bool) -> &'static [u8] {
    let ids = if vertical {
        VERTICAL_REGION_IDS
    } else {
        REGION_IDS
    };
    ids[band as usize]
}
const DISPLAY_ALIGN: [&[u8]; 3] = [b"before", b"center", b"after"];
const TEXT_ALIGN: [&[u8]; 3] = [b"left", b"center", b"right"];

fn escaped(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in String::from_utf8_lossy(text).chars() {
        match c {
            '&' => out.extend_from_slice(b"&amp;"),
            '<' => out.extend_from_slice(b"&lt;"),
            '>' => out.extend_from_slice(b"&gt;"),
            '"' => out.extend_from_slice(b"&quot;"),
            '\u{b}' | '\u{c}' => out.push(b' '),
            _ if is_xml_char(c) => {
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            _ => {}
        }
    }
    out
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{fffd}' | '\u{10000}'..)
}

fn push_attribute(out: &mut Vec<u8>, name: &[u8], value: &[u8]) {
    out.push(b' ');
    out.extend_from_slice(name);
    out.extend_from_slice(b"=\"");
    out.extend_from_slice(&escaped(value));
    out.push(b'"');
}

fn attribute(name: &[u8], value: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    push_attribute(&mut out, name, value);
    out
}

fn rgba(c: Colour) -> Vec<u8> {
    let alpha = hex((255 - (c.a & 0xFF)) as u32, true);
    let mut out = Vec::with_capacity(9);
    out.push(b'#');
    out.extend_from_slice(&hex(rgb_of(c), true));
    out.extend_from_slice(&alpha[alpha.len() - 2..]);
    out
}

fn floored_percent(v: f64) -> Vec<u8> {
    let mut out = decimal((v.clamp(0.0, 100.0) * 100.0).floor() / 100.0);
    out.push(b'%');
    out
}

fn unquoted_family(name: &[u8]) -> bool {
    const GENERIC: [&[u8]; 9] = [
        b"default",
        b"monospace",
        b"sansSerif",
        b"serif",
        b"monospaceSansSerif",
        b"monospaceSerif",
        b"proportionalSansSerif",
        b"proportionalSerif",
        b"inherit",
    ];
    if name.is_empty() || name[0].is_ascii_digit() || name[0] == b'-' || GENERIC.contains(&name) {
        return false;
    }
    name.iter()
        .all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn font_family(name: &[u8]) -> Vec<u8> {
    if unquoted_family(name) {
        let mut out = name.to_vec();
        out.extend_from_slice(b",proportionalSansSerif");
        return out;
    }
    let mut out = vec![b'"'];
    for &c in name {
        if c == b'"' || c == b'\\' {
            out.push(b'\\');
        }
        out.push(c);
    }
    out.extend_from_slice(b"\",proportionalSansSerif");
    out
}

struct Rate {
    frame_rate: i64,
    numerator: i64,
    denominator: i64,
}

impl Rate {
    fn frames(&self) -> f64 {
        (self.frame_rate * self.numerator) as f64 / self.denominator as f64
    }
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

fn rate_of(mut fps: f64) -> Rate {
    if !fps.is_finite() || fps < 1.0 {
        fps = 24_000.0 / 1_001.0;
    }
    let ntsc = (fps * 1.001).round() as i64;
    if (fps - ntsc as f64 * 1000.0 / 1001.0).abs() < 0.0005 {
        return Rate {
            frame_rate: ntsc,
            numerator: 1000,
            denominator: 1001,
        };
    }
    let whole = (fps.round() as i64).max(1);
    let numerator = (fps * 1000.0).round() as i64;
    let denominator = whole * 1000;
    let g = gcd(numerator, denominator);
    Rate {
        frame_rate: whole,
        numerator: numerator / g,
        denominator: denominator / g,
    }
}

fn time_of(us: i64, rate: Option<&Rate>) -> Vec<u8> {
    if let Some(rate) = rate {
        let mut out = ((us as f64 * rate.frames() / 1e6).round() as i64)
            .to_string()
            .into_bytes();
        out.push(b'f');
        return out;
    }
    clock(us, 2, b'.')
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Margins {
    left: i32,
    right: i32,
    vertical: i32,
}

fn common_margins(cues: &[Flat<'_>], res: PlayRes) -> Margins {
    let mut counts: BTreeMap<Margins, (usize, usize)> = BTreeMap::new();
    for (i, cue) in cues.iter().enumerate() {
        let m = Margins {
            left: cue.margin_l,
            right: cue.margin_r,
            vertical: cue.margin_v,
        };
        let entry = counts.entry(m).or_insert((0, i));
        entry.0 += 1;
    }
    let mut best = Margins::default();
    let mut best_count = (0usize, 0usize);
    for (m, count) in counts {
        if count.0 > best_count.0 || (count.0 == best_count.0 && count.1 < best_count.1) {
            best = m;
            best_count = count;
        }
    }
    if best.left < 0 || best.right < 0 || f64::from(best.left + best.right) >= res.x {
        best.left = 0;
        best.right = 0;
    }
    if best.vertical < 0 || f64::from(best.vertical * 2) >= res.y {
        best.vertical = 0;
    }
    best
}

struct Placement {
    band: Band,
    horizontal: usize,
    approximated: bool,
}

fn placement(f: &Flat<'_>, margins: Margins, res: PlayRes, netflix: bool) -> Placement {
    let horizontal = ((f.alignment - 1) % 3) as usize;
    let vertical = (f.alignment - 1) / 3;
    let mut band = match vertical {
        2 => Band::Top,
        1 => Band::Middle,
        _ => Band::Bottom,
    };
    if netflix {
        if let Some((_, y)) = f.pos {
            band = if y < res.y / 2.0 {
                Band::Top
            } else {
                Band::Bottom
            };
        }
        let approximated = f.pos.is_some() || band == Band::Middle || horizontal != 1;
        if band == Band::Middle {
            band = Band::Bottom;
        }
        return Placement {
            band,
            horizontal: 1,
            approximated,
        };
    }
    if let Some((_, y)) = f.pos {
        band = if y < res.y / 3.0 {
            Band::Top
        } else if y < res.y * 2.0 / 3.0 {
            Band::Middle
        } else {
            Band::Bottom
        };
        return Placement {
            band,
            horizontal,
            approximated: true,
        };
    }
    let approximated = f.margin_l != margins.left
        || f.margin_r != margins.right
        || (band != Band::Middle && f.margin_v != margins.vertical);
    Placement {
        band,
        horizontal,
        approximated,
    }
}

fn region(band: Band, vertical: bool, m: Margins, res: PlayRes, netflix: bool) -> Vec<u8> {
    let (origin, extent) = if netflix {
        let origin = if band == Band::Top {
            b"10% 10%".to_vec()
        } else {
            b"10% 50%".to_vec()
        };
        (origin, b"80% 40%".to_vec())
    } else {
        let x = f64::from(m.left) * 100.0 / res.x;
        let width = (res.x - f64::from(m.left) - f64::from(m.right)) * 100.0 / res.x;
        let y = f64::from(m.vertical) * 100.0 / res.y;
        let third = (res.y - 2.0 * f64::from(m.vertical)) * 100.0 / res.y / 3.0;
        let mut origin = floored_percent(x);
        origin.push(b' ');
        origin.extend_from_slice(&floored_percent(y + third * (band as usize) as f64));
        let mut extent = floored_percent(width);
        extent.push(b' ');
        extent.extend_from_slice(&floored_percent(third));
        (origin, extent)
    };
    let mut out = b"      <region".to_vec();
    push_attribute(&mut out, b"xml:id", region_id(band, vertical));
    push_attribute(&mut out, b"tts:origin", &origin);
    push_attribute(&mut out, b"tts:extent", &extent);
    push_attribute(&mut out, b"tts:displayAlign", DISPLAY_ALIGN[band as usize]);
    if vertical {
        push_attribute(&mut out, b"tts:writingMode", b"tbrl");
    }
    out.extend_from_slice(b"/>\n");
    out
}

fn decorations(underline: bool, strike: bool) -> &'static [u8] {
    match (underline, strike) {
        (true, true) => b"underline lineThrough",
        (true, false) => b"underline",
        _ => b"lineThrough",
    }
}

fn style_attributes(s: &StyleValues, res: PlayRes, netflix: bool) -> Vec<u8> {
    if netflix {
        return if s.italic {
            attribute(b"tts:fontStyle", b"italic")
        } else {
            Vec::new()
        };
    }
    let mut a = Vec::new();
    if !s.fontname.is_empty() {
        push_attribute(&mut a, b"tts:fontFamily", &font_family(&s.fontname));
    }
    let size = leading_double(&s.fontsize);
    if size > 0.0 {
        let mut pct = decimal(size * 1500.0 / res.y);
        pct.push(b'%');
        push_attribute(&mut a, b"tts:fontSize", &pct);
    }
    push_attribute(&mut a, b"tts:color", &rgba(s.primary));
    if s.bold {
        push_attribute(&mut a, b"tts:fontWeight", b"bold");
    }
    if s.italic {
        push_attribute(&mut a, b"tts:fontStyle", b"italic");
    }
    if s.underline || s.strike_out {
        push_attribute(
            &mut a,
            b"tts:textDecoration",
            decorations(s.underline, s.strike_out),
        );
    }
    let outline =
        ((leading_double(&s.outline_width) / size.max(1.0)).min(0.1) * 100.0).round() / 100.0;
    if s.border_style != 3 && s.border_style != 4 && size > 0.0 && outline > 0.0 {
        let mut val = rgba(s.outline);
        val.push(b' ');
        val.extend_from_slice(&decimal(outline));
        val.extend_from_slice(b"em");
        push_attribute(&mut a, b"tts:textOutline", &val);
    }
    a
}

fn boxed(s: Option<&StyleValues>, netflix: bool) -> bool {
    !netflix && s.is_some_and(|st| st.border_style == 3 || st.border_style == 4)
}

fn span_attributes(look: Look, base: Look, netflix: bool) -> Vec<u8> {
    let mut a = Vec::new();
    if look.italic != base.italic {
        push_attribute(
            &mut a,
            b"tts:fontStyle",
            if look.italic { b"italic" } else { b"normal" },
        );
    }
    if netflix {
        return a;
    }
    if look.bold != base.bold {
        push_attribute(
            &mut a,
            b"tts:fontWeight",
            if look.bold { b"bold" } else { b"normal" },
        );
    }
    if look.underline != base.underline || look.strike != base.strike {
        let mut dec = Vec::from(if look.underline {
            &b"underline"[..]
        } else {
            &b"noUnderline"[..]
        });
        dec.extend_from_slice(if look.strike {
            b" lineThrough"
        } else {
            b" noLineThrough"
        });
        push_attribute(&mut a, b"tts:textDecoration", &dec);
    }
    if look.colour != base.colour {
        let mut c = vec![b'#'];
        c.extend_from_slice(&hex(look.colour, true));
        push_attribute(&mut a, b"tts:color", &c);
    }
    a
}

struct Ids {
    taken: BTreeSet<Vec<u8>>,
}

impl Ids {
    fn new() -> Self {
        Self {
            taken: REGION_IDS
                .iter()
                .chain(&VERTICAL_REGION_IDS)
                .map(|r| r.to_vec())
                .collect(),
        }
    }

    fn unique(&mut self, base: &[u8]) -> Vec<u8> {
        let mut id = base.to_vec();
        let mut n = 2usize;
        while self.taken.contains(&id) {
            id = base.to_vec();
            id.push(b'_');
            id.extend_from_slice(n.to_string().as_bytes());
            n += 1;
        }
        self.taken.insert(id.clone());
        id
    }
}

pub fn ttml_losses(o: &ExportOptions, f: &Flat<'_>) -> u32 {
    let mut l = f.dropped;
    if f.karaoke {
        l |= ExportLoss::Karaoke.bit();
    }
    if o.ttml_profile == TtmlProfile::Netflix {
        if f.colour_tag {
            l |= ExportLoss::Colour.bit();
        }
        if f.formatting_tag
            && f.rows.iter().any(|r| {
                r.iter()
                    .any(|p| p.look.bold || p.look.underline || p.look.strike)
            })
        {
            l |= ExportLoss::Formatting.bit();
        }
    }
    l
}

pub fn write_ttml(
    out: &mut Vec<u8>,
    cues: &[Flat<'_>],
    o: &ExportOptions,
    res: PlayRes,
    imsc: bool,
    losses: &mut BTreeMap<u64, u32>,
) {
    let netflix = o.ttml_profile == TtmlProfile::Netflix;
    let margins = common_margins(cues, res);
    let rate = rate_of(o.fps);
    let frames = (netflix || o.ttml_frames).then_some(&rate);

    let mut ids = Ids::new();
    let mut style_ids: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut box_ids: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut styling = Vec::new();
    let mut bands = [[false; 2]; 3];
    let mut body = Vec::new();

    for cue in cues {
        let style_key = cue.style.map(|s| s as *const StyleValues as usize);
        if let (Some(style), Some(key)) = (cue.style, style_key)
            && !style_ids.contains_key(&key)
        {
            let attributes = style_attributes(style, res, netflix);
            let id = if attributes.is_empty() {
                Vec::new()
            } else {
                ids.unique(&identifier_for(&style.name))
            };
            if !id.is_empty() {
                styling.extend_from_slice(b"      <style");
                push_attribute(&mut styling, b"xml:id", &id);
                styling.extend_from_slice(&attributes);
                styling.extend_from_slice(b"/>\n");
            }
            if boxed(Some(style), netflix) {
                let mut box_base = id.clone();
                box_base.extend_from_slice(b"_box");
                let box_id = ids.unique(&box_base);
                styling.extend_from_slice(b"      <style");
                push_attribute(&mut styling, b"xml:id", &box_id);
                push_attribute(&mut styling, b"tts:backgroundColor", &rgba(style.outline));
                styling.extend_from_slice(b"/>\n");
                box_ids.insert(key, box_id);
            }
            style_ids.insert(key, id);
        }

        let place = placement(cue, margins, res, netflix);
        if place.approximated {
            *losses.entry(cue.line.id.0).or_default() |= ExportLoss::Position.bit();
        }
        let layout = o.layout_of(cue);
        bands[place.band as usize][usize::from(layout.vertical)] = true;

        body.extend_from_slice(b"      <p");
        push_attribute(&mut body, b"begin", &time_of(cue.start_us, frames));
        push_attribute(&mut body, b"end", &time_of(cue.end_us, frames));
        push_attribute(&mut body, b"region", region_id(place.band, layout.vertical));
        if let Some(key) = style_key
            && let Some(id) = style_ids.get(&key)
            && !id.is_empty()
        {
            push_attribute(&mut body, b"style", id);
        }
        push_attribute(&mut body, b"tts:textAlign", TEXT_ALIGN[place.horizontal]);
        if let Some(right_to_left) = layout.right_to_left {
            let direction: &[u8] = if right_to_left { b"rtl" } else { b"ltr" };
            push_attribute(&mut body, b"tts:direction", direction);
        }
        body.push(b'>');

        let box_id = style_key.and_then(|key| box_ids.get(&key));
        if let Some(id) = box_id {
            body.extend_from_slice(b"<span");
            push_attribute(&mut body, b"style", id);
            body.push(b'>');
        }
        let base = look_of(cue.style);
        body.extend_from_slice(&joined_rows(cue, b"<br/>", |row| {
            let mut text = Vec::new();
            for piece in row {
                let span = span_attributes(piece.look, base, netflix);
                if span.is_empty() {
                    text.extend_from_slice(&escaped(&piece.text));
                } else {
                    text.extend_from_slice(b"<span");
                    text.extend_from_slice(&span);
                    text.push(b'>');
                    text.extend_from_slice(&escaped(&piece.text));
                    text.extend_from_slice(b"</span>");
                }
            }
            text
        }));
        if box_id.is_some() {
            body.extend_from_slice(b"</span>");
        }
        body.extend_from_slice(b"</p>\n");
    }

    out.extend_from_slice(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tt xmlns=\"http://www.w3.org/ns/ttml\" \
          xmlns:ttp=\"http://www.w3.org/ns/ttml#parameter\" xmlns:tts=\"http://www.w3.org/ns/ttml#styling\"",
    );
    push_attribute(out, b"xml:lang", &o.language);
    if imsc {
        push_attribute(
            out,
            b"ttp:profile",
            b"http://www.w3.org/ns/ttml/profile/imsc1/text",
        );
    }
    if let Some(rate) = frames {
        push_attribute(
            out,
            b"ttp:frameRate",
            rate.frame_rate.to_string().as_bytes(),
        );
        if rate.numerator != rate.denominator {
            let mult = format!("{} {}", rate.numerator, rate.denominator);
            push_attribute(out, b"ttp:frameRateMultiplier", mult.as_bytes());
        }
    }
    out.extend_from_slice(b">\n");

    let any_band = bands.iter().flatten().any(|&b| b);
    if !styling.is_empty() || any_band {
        out.extend_from_slice(b"  <head>\n");
        if !styling.is_empty() {
            out.extend_from_slice(b"    <styling>\n");
            out.extend_from_slice(&styling);
            out.extend_from_slice(b"    </styling>\n");
        }
        if any_band {
            out.extend_from_slice(b"    <layout>\n");
            for band in [Band::Top, Band::Middle, Band::Bottom] {
                for vertical in [false, true] {
                    if bands[band as usize][usize::from(vertical)] {
                        out.extend_from_slice(&region(band, vertical, margins, res, netflix));
                    }
                }
            }
            out.extend_from_slice(b"    </layout>\n");
        }
        out.extend_from_slice(b"  </head>\n");
    }
    out.extend_from_slice(b"  <body>\n    <div>\n");
    out.extend_from_slice(&body);
    out.extend_from_slice(b"    </div>\n  </body>\n</tt>\n");
}
