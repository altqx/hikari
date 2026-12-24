use std::collections::{BTreeMap, BTreeSet};

use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_settings::{SetError, Settings, SettingsStorage, ids};
use hikari_subtitle::{Document, GroupMarker, IntField, Line, LineId, SharedLine};
use serde_json::{Map, Value, json};

use crate::override_blocks::{
    Item, Kind, Piece, Tag, arguments, canonical, fixed, format_values, hex_value, number, parse,
    parse_tags, serialize,
};
use crate::style::{Colour, StyleValues, decode_colour, decode_styles};

pub const MAX_GLOWS: usize = 8;
pub const MAX_SHADOW_STEPS: i32 = 64;
pub const MAX_BUILT_LINES: usize = 20000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlowLayer {
    pub blur: f64,
    pub border: f64,
    pub colour: Option<Colour>,
    pub alpha: i32,
}

impl Default for GlowLayer {
    fn default() -> Self {
        Self {
            blur: 3.0,
            border: 0.0,
            colour: None,
            alpha: 0x80,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnderBorder {
    #[default]
    BorderColour,
    Transparent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerOptions {
    pub glow: bool,
    pub glows: Vec<GlowLayer>,
    pub border: bool,
    pub under: UnderBorder,
    pub border_blur: Option<f64>,
    pub fade_fix: bool,
    pub fade_ms: i32,
    pub second_border: bool,
    pub second_width: f64,
    pub second_colour: Option<Colour>,
    pub shadow: bool,
    pub steps: Option<i32>,
    pub near_colour: Option<Colour>,
    pub far_colour: Option<Colour>,
    pub near_alpha: i32,
    pub far_alpha: i32,
    pub default_blur: f64,
}

impl Default for LayerOptions {
    fn default() -> Self {
        Self {
            glow: true,
            glows: vec![GlowLayer::default()],
            border: true,
            under: UnderBorder::BorderColour,
            border_blur: None,
            fade_fix: true,
            fade_ms: 45,
            second_border: false,
            second_width: 2.0,
            second_colour: None,
            shadow: false,
            steps: None,
            near_colour: None,
            far_colour: None,
            near_alpha: 0x00,
            far_alpha: 0xA0,
            default_blur: 0.6,
        }
    }
}

/// What a Line under the text is for. Glows count in the order of their settings, shadow steps from the text down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerPart {
    Glow(usize),
    Shadow(usize),
    SecondBorder,
    Border,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuiltLayers {
    pub below: Vec<Vec<u8>>,
    /// What each of `below` is.
    pub parts: Vec<LayerPart>,
    pub top: Vec<u8>,
    pub skipped_border: bool,
    pub skipped_shadow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerProblem {
    NothingOn,
    NoLines,
    TooManyGlows,
    TooManySteps,
    TooManyLines,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerSource {
    pub id: LineId,
    pub row: i32,
    pub layer: i64,
    pub new_layer: i64,
    pub layers: BuiltLayers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoveredLine {
    pub row: i32,
    pub layer: i64,
    pub source_row: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerPlan {
    pub sources: Vec<LayerSource>,
    pub built: usize,
    pub skipped_border: usize,
    pub skipped_shadow: usize,
    pub covered: Vec<CoveredLine>,
}

type Text = Vec<Piece>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Where {
    Outside,
    Inside,
    Everywhere,
}

fn reaches(w: Where, in_transform: bool) -> bool {
    w == Where::Everywhere || (w == Where::Inside) == in_transform
}

struct Transform {
    head: Vec<u8>,
    inner: Vec<Item>,
    tail: Vec<u8>,
}

fn split_transform(value: &[u8]) -> Option<Transform> {
    let tags = value.iter().position(|&b| b == b'\\')?;
    let close = match value.iter().rposition(|&b| b == b')') {
        Some(c) if c >= tags => c,
        _ => value.len(),
    };
    Some(Transform {
        head: value[..tags].to_vec(),
        inner: parse_tags(&value[tags..close]),
        tail: value[close..].to_vec(),
    })
}

fn join_transform(t: &Transform) -> Vec<u8> {
    let mut out = t.head.clone();
    for item in &t.inner {
        if let Some(tag) = &item.tag {
            out.push(b'\\');
            out.extend_from_slice(&tag.name);
            out.extend_from_slice(&tag.value);
        } else {
            out.extend_from_slice(&item.raw);
        }
    }
    out.extend_from_slice(&t.tail);
    out
}

fn has_tags(items: &[Item]) -> bool {
    items.iter().any(|i| i.tag.is_some())
}

fn each_list<F: FnMut(&mut Vec<Item>, bool)>(text: &mut Text, mut edit: F) {
    for piece in text.iter_mut() {
        if !piece.block {
            continue;
        }
        let had = !piece.items.is_empty();
        edit(&mut piece.items, false);
        piece.items.retain_mut(|item| {
            let Some(tag) = item.tag.as_mut() else {
                return true;
            };
            if tag.name != b"t" {
                return true;
            }
            let Some(mut t) = split_transform(&tag.value) else {
                return true;
            };
            edit(&mut t.inner, true);
            if !has_tags(&t.inner) {
                return false;
            }
            tag.value = join_transform(&t);
            true
        });
        if had && piece.items.is_empty() {
            piece.emptied = true;
        }
    }
}

fn named(item: &Item, names: &[&[u8]]) -> bool {
    let Some(tag) = &item.tag else {
        return false;
    };
    let name = canonical(&tag.name);
    names.contains(&name)
}

fn drop_tags(text: &mut Text, names: &[&[u8]], w: Where) {
    each_list(text, |items, in_t| {
        if reaches(w, in_t) {
            items.retain(|i| !named(i, names));
        }
    });
}

fn map_values<F: FnMut(&[u8]) -> Vec<u8>>(text: &mut Text, names: &[&[u8]], mut to: F, w: Where) {
    each_list(text, |items, in_t| {
        if !reaches(w, in_t) {
            return;
        }
        for item in items.iter_mut() {
            if named(item, names)
                && let Some(tag) = item.tag.as_mut()
            {
                tag.value = to(&tag.value);
            }
        }
    });
}

fn follow<F: FnMut(&Tag) -> Tag>(text: &mut Text, names: &[&[u8]], mut make: F, w: Where) {
    each_list(text, |items, in_t| {
        if !reaches(w, in_t) {
            return;
        }
        let mut i = 0usize;
        while i < items.len() {
            if named(&items[i], names)
                && let Some(tag) = &items[i].tag
            {
                let made = Item::from_tag(make(tag));
                i += 1;
                items.insert(i, made);
            }
            i += 1;
        }
    });
}

#[derive(Clone, Copy, Default)]
struct Facts {
    bord: f64,
    xbord: f64,
    ybord: f64,
    xshad: f64,
    yshad: f64,
    blur: f64,
    blurred: bool,
    fill: Colour,
    outline: Colour,
    back: Colour,
}

impl Facts {
    fn has_border(&self) -> bool {
        self.bord.max(self.xbord).max(self.ybord) > 0.0
    }
}

fn style_facts(style: &StyleValues) -> Facts {
    let b = number(&style.outline_width);
    let sh = number(&style.shadow);
    Facts {
        bord: b,
        xbord: b,
        ybord: b,
        xshad: sh,
        yshad: sh,
        blur: 0.0,
        blurred: false,
        fill: style.primary,
        outline: style.outline,
        back: style.back,
    }
}

fn style_named<'a>(
    name: &[u8],
    fallback: &'a StyleValues,
    styles: &'a [StyleValues],
) -> &'a StyleValues {
    if name.is_empty() {
        return fallback;
    }
    styles
        .iter()
        .find(|s| s.name.as_slice() == name)
        .unwrap_or(fallback)
}

fn read_tag(f: &mut Facts, tag: &Tag) {
    let name = canonical(&tag.name);
    let v = number(&tag.value);
    match name {
        b"bord" => {
            f.bord = v;
            f.xbord = v;
            f.ybord = v;
        }
        b"xbord" => f.xbord = v,
        b"ybord" => f.ybord = v,
        b"shad" => {
            f.xshad = v;
            f.yshad = v;
        }
        b"xshad" => f.xshad = v,
        b"yshad" => f.yshad = v,
        b"blur" => {
            f.blur = v;
            f.blurred = true;
        }
        b"be" => f.blurred = true,
        b"1c" | b"3c" | b"4c" => {
            let read = decode_colour(&tag.value);
            let target = match name {
                b"1c" => &mut f.fill,
                b"3c" => &mut f.outline,
                _ => &mut f.back,
            };
            target.r = read.r;
            target.g = read.g;
            target.b = read.b;
        }
        b"1a" | b"3a" | b"4a" | b"alpha" => {
            let a = i64::from(hex_value(&tag.value) & 0xFF);
            if name == b"1a" || name == b"alpha" {
                f.fill.a = a;
            }
            if name == b"3a" || name == b"alpha" {
                f.outline.a = a;
            }
            if name == b"4a" || name == b"alpha" {
                f.back.a = a;
            }
        }
        _ => {}
    }
}

fn line_facts(text: &Text, style: &StyleValues, styles: &[StyleValues]) -> Facts {
    let mut f = style_facts(style);
    if text.is_empty() || !text[0].block {
        return f;
    }
    for item in &text[0].items {
        let Some(tag) = &item.tag else {
            continue;
        };
        if tag.name == b"t" {
            continue;
        }
        if tag.name == b"r" {
            f = style_facts(style_named(&tag.value, style, styles));
        } else {
            read_tag(&mut f, tag);
        }
    }
    f
}

fn num(v: f64) -> Vec<u8> {
    fixed(v).into_bytes()
}

fn colour(c: Colour) -> Vec<u8> {
    format_values(Kind::Colour, &[c.r as f64, c.g as f64, c.b as f64])
}

fn alpha(a: i32) -> Vec<u8> {
    format_values(Kind::Alpha, &[f64::from(a)])
}

struct Context<'a> {
    style: &'a StyleValues,
    styles: &'a [StyleValues],
    facts: Facts,
}

fn segment_has(items: &[Item], from: usize, name: &[u8]) -> bool {
    let target = canonical(name);
    for item in &items[from..] {
        if let Some(tag) = &item.tag {
            if tag.name == b"r" {
                break;
            }
            if canonical(&tag.name) == target {
                return true;
            }
        }
    }
    false
}

fn insert_missing(items: &mut Vec<Item>, at: usize, tags: Vec<Tag>) {
    let missing: Vec<Item> = tags
        .into_iter()
        .filter(|tag| !segment_has(items, at, &tag.name))
        .map(Item::from_tag)
        .collect();
    items.splice(at..at, missing);
}

fn head<F: Fn(&Facts) -> Vec<Tag>>(text: &mut Text, cx: &Context<'_>, tags: F) {
    if text.is_empty() || !text[0].block {
        text.insert(
            0,
            Piece {
                block: true,
                emptied: false,
                text: Vec::new(),
                items: Vec::new(),
            },
        );
    }
    text[0].emptied = false;
    insert_missing(&mut text[0].items, 0, tags(&cx.facts));
    for piece in text.iter_mut() {
        if !piece.block {
            continue;
        }
        let mut i = 0usize;
        while i < piece.items.len() {
            if let Some(tag) = &piece.items[i].tag
                && tag.name == b"r"
            {
                let reset_facts = style_facts(style_named(&tag.value, cx.style, cx.styles));
                insert_missing(&mut piece.items, i + 1, tags(&reset_facts));
            }
            i += 1;
        }
    }
}

fn head_tag<F: Fn(&Facts) -> Vec<u8>>(text: &mut Text, cx: &Context<'_>, name: &[u8], value: F) {
    head(text, cx, |f| {
        vec![Tag {
            name: name.to_vec(),
            value: value(f),
        }]
    });
}

fn add_default_blur(text: &mut Text, cx: &Context<'_>, blur: f64) {
    let mut blurred = false;
    each_list(text, |items, _| {
        blurred = blurred || items.iter().any(|i| named(i, &[b"blur", b"be"]));
    });
    if !blurred {
        head_tag(text, cx, b"blur", |_| num(blur));
    }
}

fn hide_shadow(text: &mut Text, cx: &Context<'_>) {
    drop_tags(text, &[b"shad", b"xshad", b"yshad"], Where::Everywhere);
    head_tag(text, cx, b"shad", |_| b"0".to_vec());
}

fn widen_border(text: &mut Text, cx: &Context<'_>, delta: f64) {
    map_values(
        text,
        &[b"bord", b"xbord", b"ybord"],
        |v| num(number(v) + delta),
        Where::Outside,
    );
    head_tag(text, cx, b"bord", |f| num(f.bord + delta));
}

fn line_blur(cx: &Context<'_>, o: &LayerOptions) -> f64 {
    if cx.facts.blurred {
        cx.facts.blur
    } else {
        o.default_blur
    }
}

fn glow_layer(mut text: Text, cx: &Context<'_>, g: &GlowLayer, hide_shadows: bool) -> Text {
    map_values(&mut text, &[b"blur"], |_| num(g.blur), Where::Everywhere);
    drop_tags(&mut text, &[b"be"], Where::Everywhere);
    head_tag(&mut text, cx, b"blur", |_| num(g.blur));
    let bordered = cx.facts.has_border();
    if bordered && g.border != 0.0 {
        widen_border(&mut text, cx, g.border);
    }
    let alpha_tag: &[u8] = if bordered { b"3a" } else { b"1a" };
    map_values(
        &mut text,
        &[b"alpha", alpha_tag],
        |v| alpha((hex_value(v) & 0xFF).max(g.alpha)),
        Where::Everywhere,
    );
    if g.alpha != 0 {
        head_tag(&mut text, cx, b"alpha", |_| alpha(g.alpha));
    }
    if let Some(c) = g.colour {
        let drop_name: &[u8] = if bordered { b"3c" } else { b"1c" };
        let head_name: &[u8] = if bordered { b"3c" } else { b"c" };
        drop_tags(&mut text, &[drop_name], Where::Everywhere);
        head_tag(&mut text, cx, head_name, |_| colour(c));
    }
    if hide_shadows {
        hide_shadow(&mut text, cx);
    }
    text
}

fn add_fade_fix(text: &mut Text, cx: &Context<'_>, o: &LayerOptions, duration_ms: i64) {
    let mut fad: Option<Vec<Vec<u8>>> = None;
    'outer: for piece in text.iter() {
        for item in &piece.items {
            if let Some(tag) = &item.tag
                && tag.name == b"fad"
            {
                fad = Some(arguments(&tag.value));
                break 'outer;
            }
        }
    }
    let Some(fad) = fad else {
        return;
    };
    if fad.len() != 2 {
        return;
    }
    let fade_in = number(&fad[0]);
    let fade_out_len = number(&fad[1]);
    let shown = alpha(cx.facts.outline.a as i32);
    let first = &mut text[0].items;
    let transform = |t1: f64, t2: f64, a: &[u8]| -> Item {
        let mut val = vec![b'('];
        val.extend_from_slice(&num(t1.max(0.0)));
        val.push(b',');
        val.extend_from_slice(&num(t2.max(0.0)));
        val.extend_from_slice(b",\\1a");
        val.extend_from_slice(a);
        val.push(b')');
        Item::from_tag(Tag {
            name: b"t".to_vec(),
            value: val,
        })
    };
    if fade_in > 0.0 {
        first.retain(|i| !named(i, &[b"1a"]));
        first.push(Item::from_tag(Tag {
            name: b"1a".to_vec(),
            value: alpha(0xFF),
        }));
        first.push(transform(fade_in - f64::from(o.fade_ms), fade_in, &shown));
    }
    if fade_out_len > 0.0 {
        let fade_out = (duration_ms as f64) - fade_out_len;
        first.push(transform(
            fade_out,
            fade_out + f64::from(o.fade_ms),
            &alpha(0xFF),
        ));
    }
}

fn border_layer(mut text: Text, cx: &Context<'_>, o: &LayerOptions, duration_ms: i64) -> Text {
    if o.under == UnderBorder::BorderColour {
        drop_tags(&mut text, &[b"1c", b"1a"], Where::Everywhere);
        follow(
            &mut text,
            &[b"3c"],
            |t| Tag {
                name: b"c".to_vec(),
                value: t.value.clone(),
            },
            Where::Everywhere,
        );
        follow(
            &mut text,
            &[b"3a"],
            |t| Tag {
                name: b"1a".to_vec(),
                value: t.value.clone(),
            },
            Where::Everywhere,
        );
        head(&mut text, cx, |f| {
            vec![
                Tag {
                    name: b"c".to_vec(),
                    value: colour(f.outline),
                },
                Tag {
                    name: b"1a".to_vec(),
                    value: alpha(f.outline.a as i32),
                },
            ]
        });
        if o.fade_fix {
            add_fade_fix(&mut text, cx, o, duration_ms);
        }
    } else {
        widen_border(&mut text, cx, line_blur(cx, o));
        each_list(&mut text, |items, _| {
            for i in items.iter_mut() {
                if let Some(tag) = i.tag.as_mut()
                    && tag.name == b"alpha"
                {
                    tag.name = b"3a".to_vec();
                }
            }
        });
        drop_tags(&mut text, &[b"1a"], Where::Everywhere);
        head_tag(&mut text, cx, b"1a", |_| alpha(0xFF));
    }
    if let Some(bb) = o.border_blur {
        map_values(&mut text, &[b"blur"], |_| num(bb), Where::Everywhere);
        head_tag(&mut text, cx, b"blur", |_| num(bb));
    }
    text
}

fn second_border_layer(mut text: Text, cx: &Context<'_>, o: &LayerOptions) -> Text {
    widen_border(&mut text, cx, o.second_width);
    drop_tags(&mut text, &[b"3c"], Where::Everywhere);
    let ring = |f: &Facts| colour(o.second_colour.unwrap_or(f.fill));
    if o.under == UnderBorder::BorderColour {
        drop_tags(&mut text, &[b"1c"], Where::Everywhere);
        head(&mut text, cx, |f| {
            let r = ring(f);
            vec![
                Tag {
                    name: b"3c".to_vec(),
                    value: r.clone(),
                },
                Tag {
                    name: b"c".to_vec(),
                    value: r,
                },
            ]
        });
    } else {
        head_tag(&mut text, cx, b"3c", ring);
    }
    text
}

fn top_layer(mut text: Text, cx: &Context<'_>, o: &LayerOptions) -> Text {
    drop_tags(
        &mut text,
        &[b"bord", b"xbord", b"ybord", b"shad", b"xshad", b"yshad"],
        Where::Inside,
    );
    drop_tags(
        &mut text,
        &[b"3c", b"3a", b"xbord", b"ybord"],
        Where::Everywhere,
    );
    if o.under == UnderBorder::BorderColour {
        map_values(&mut text, &[b"bord"], |_| b"0".to_vec(), Where::Everywhere);
        head_tag(&mut text, cx, b"bord", |_| b"0".to_vec());
    } else {
        let thin = line_blur(cx, o);
        map_values(&mut text, &[b"bord"], |_| num(thin), Where::Everywhere);
        follow(
            &mut text,
            &[b"1c"],
            |t| Tag {
                name: b"3c".to_vec(),
                value: t.value.clone(),
            },
            Where::Everywhere,
        );
        follow(
            &mut text,
            &[b"1a"],
            |t| Tag {
                name: b"3a".to_vec(),
                value: t.value.clone(),
            },
            Where::Everywhere,
        );
        head(&mut text, cx, |f| {
            vec![
                Tag {
                    name: b"bord".to_vec(),
                    value: num(thin),
                },
                Tag {
                    name: b"3c".to_vec(),
                    value: colour(f.fill),
                },
                Tag {
                    name: b"3a".to_vec(),
                    value: alpha(f.fill.a as i32),
                },
            ]
        });
    }
    text
}

fn cut(v: f64) -> f64 {
    (v * 100.0).trunc() / 100.0
}

fn mix(a: Colour, b: Colour, t: f64) -> Colour {
    let at = |x: i64, y: i64| ((x as f64) + ((y - x) as f64) * t).round() as i64;
    Colour {
        r: at(a.r, b.r),
        g: at(a.g, b.g),
        b: at(a.b, b.b),
        a: 0,
    }
}

fn shadow_copy(mut text: Text, cx: &Context<'_>, o: &LayerOptions, k: i32, steps: i32) -> Text {
    let f = &cx.facts;
    let t = if steps > 1 {
        f64::from(k - 1) / f64::from(steps - 1)
    } else {
        0.0
    };
    let near = o.near_colour.unwrap_or(f.back);
    let far = o.far_colour.unwrap_or(f.back);
    let a = (f64::from(o.near_alpha) + f64::from(o.far_alpha - o.near_alpha) * t).round() as i32;
    drop_tags(
        &mut text,
        &[
            b"shad", b"xshad", b"yshad", b"alpha", b"1a", b"3a", b"4a", b"4c",
        ],
        Where::Everywhere,
    );
    let share = f64::from(k) / f64::from(steps);
    head(&mut text, cx, |_| {
        vec![
            Tag {
                name: b"xshad".to_vec(),
                value: num(cut(f.xshad * share)),
            },
            Tag {
                name: b"yshad".to_vec(),
                value: num(cut(f.yshad * share)),
            },
            Tag {
                name: b"1a".to_vec(),
                value: alpha(0xFE),
            },
            Tag {
                name: b"3a".to_vec(),
                value: alpha(0xFF),
            },
            Tag {
                name: b"4c".to_vec(),
                value: colour(mix(near, far, t)),
            },
            Tag {
                name: b"4a".to_vec(),
                value: alpha(a),
            },
        ]
    });
    text
}

fn shadow_steps(f: &Facts, o: &LayerOptions) -> i32 {
    let offset = f.xshad.abs().max(f.yshad.abs());
    if offset < 1.0 {
        return 0;
    }
    o.steps.unwrap_or_else(|| offset.floor() as i32)
}

fn line_style<'a>(
    line: &Line,
    styles: &'a [StyleValues],
    fallback: &'a StyleValues,
) -> &'a StyleValues {
    if let Some(found) = styles.iter().find(|s| s.name == line.style) {
        return found;
    }
    styles
        .iter()
        .find(|s| s.name == b"Default")
        .unwrap_or(fallback)
}

fn duration_ms(line: &Line) -> i64 {
    (line.end.value.microseconds() - line.start.value.microseconds()) / 1000
}

fn anything_on(o: &LayerOptions) -> bool {
    (o.glow && !o.glows.is_empty()) || o.border || o.shadow
}

pub fn build_layers(
    source: &[u8],
    style: &StyleValues,
    styles: &[StyleValues],
    duration: i64,
    o: &LayerOptions,
) -> BuiltLayers {
    let text = parse(source);
    let cx = Context {
        style,
        styles,
        facts: line_facts(&text, style, styles),
    };
    let mut out = BuiltLayers::default();
    let border = o.border && cx.facts.has_border();
    out.skipped_border = o.border && !border;
    let steps = if o.shadow {
        shadow_steps(&cx.facts, o)
    } else {
        0
    };
    out.skipped_shadow = o.shadow && steps < 1;
    let shadow = steps >= 1;
    let mut base = text.clone();
    add_default_blur(&mut base, &cx, o.default_blur);
    if o.glow {
        for (n, g) in (1..).zip(&o.glows) {
            out.parts.push(LayerPart::Glow(n));
            out.below
                .push(serialize(&glow_layer(base.clone(), &cx, g, shadow)));
        }
    }
    for k in (1..=steps).rev() {
        out.parts.push(LayerPart::Shadow(k as usize));
        out.below
            .push(serialize(&shadow_copy(base.clone(), &cx, o, k, steps)));
    }
    if border {
        let mut ring = border_layer(base.clone(), &cx, o, duration);
        if o.second_border {
            let mut second = second_border_layer(ring.clone(), &cx, o);
            if shadow {
                hide_shadow(&mut second, &cx);
            }
            out.parts.push(LayerPart::SecondBorder);
            out.below.push(serialize(&second));
        }
        if shadow || o.second_border {
            hide_shadow(&mut ring, &cx);
        }
        out.parts.push(LayerPart::Border);
        out.below.push(serialize(&ring));
    }
    if border || shadow {
        let mut top = if border {
            top_layer(base, &cx, o)
        } else {
            text
        };
        hide_shadow(&mut top, &cx);
        out.top = serialize(&top);
    } else {
        out.top = source.to_vec();
    }
    out
}

pub fn plan_layers(
    doc: &Document<SharedLine>,
    selection: &BTreeSet<LineId>,
    o: &LayerOptions,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<LayerPlan, LayerProblem> {
    if !anything_on(o) {
        return Err(LayerProblem::NothingOn);
    }
    if o.glow && o.glows.len() > MAX_GLOWS {
        return Err(LayerProblem::TooManyGlows);
    }
    if let Some(steps) = o.steps
        && !(1..=MAX_SHADOW_STEPS).contains(&steps)
    {
        return Err(LayerProblem::TooManySteps);
    }
    let styles = decode_styles(doc);
    let empty_style = StyleValues::default();
    let lines: Vec<&SharedLine> = doc.lines().collect();
    let mut plan = LayerPlan::default();
    let mut any = false;
    for (i, line_arc) in lines.iter().enumerate() {
        let line: &Line = line_arc;
        if !selection.contains(&line.id)
            || line.comment
            || line.unparsed
            || visible.is_some_and(|v| !v(line.id))
        {
            continue;
        }
        any = true;
        let style = line_style(line, &styles, &empty_style);
        if o.shadow && o.steps.is_none() {
            let text = parse(&line.text);
            if shadow_steps(&line_facts(&text, style, &styles), o) > MAX_SHADOW_STEPS {
                return Err(LayerProblem::TooManySteps);
            }
        }
        let built = build_layers(&line.text, style, &styles, duration_ms(line), o);
        plan.skipped_border += usize::from(built.skipped_border);
        plan.skipped_shadow += usize::from(built.skipped_shadow);
        if built.below.is_empty() {
            continue;
        }
        let k = built.below.len();
        plan.built += k;
        if plan.built > MAX_BUILT_LINES {
            return Err(LayerProblem::TooManyLines);
        }
        plan.sources.push(LayerSource {
            id: line.id,
            row: (i + 1) as i32,
            layer: line.layer.value,
            new_layer: line.layer.value + (k as i64),
            layers: built,
        });
    }
    if !any {
        return Err(LayerProblem::NoLines);
    }
    let source_ids: BTreeSet<LineId> = plan.sources.iter().map(|s| s.id).collect();
    for s in &plan.sources {
        let src: &Line = lines[(s.row - 1) as usize];
        for (i, other_arc) in lines.iter().enumerate() {
            let other: &Line = other_arc;
            let row = (i + 1) as i32;
            if other.comment
                || source_ids.contains(&other.id)
                || visible.is_some_and(|v| !v(other.id))
            {
                continue;
            }
            let shown = other.start.value < src.end.value && src.start.value < other.end.value;
            let above =
                other.layer.value > s.layer || (other.layer.value == s.layer && row > s.row);
            if shown && above && other.layer.value <= s.new_layer {
                plan.covered.push(CoveredLine {
                    row,
                    layer: other.layer.value,
                    source_row: s.row,
                });
            }
        }
    }
    Ok(plan)
}

pub fn apply_layer_plan(doc: &mut Document<SharedLine>, plan: &LayerPlan) -> bool {
    let mut originals: BTreeMap<LineId, Line> = BTreeMap::new();
    for line in doc.lines() {
        originals.insert(line.id, (**line).clone());
    }
    let layer_field = |v: i64| IntField {
        lexeme: v.to_string().into_bytes(),
        value: v,
    };
    for s in &plan.sources {
        let Some(orig) = originals.get(&s.id) else {
            return false;
        };
        for (n, below_text) in s.layers.below.iter().enumerate() {
            let mut copy = orig.clone();
            copy.text = below_text.clone();
            copy.layer = layer_field(s.layer + (n as i64));
            copy.bookmark = false;
            copy.group = GroupMarker::None;
            copy.extra.clear();
            copy.extradata_ids.clear();
            copy.generated_from = LineId::default();
            if doc
                .insert_line_before(s.id, &SharedLine::new(copy))
                .is_none()
            {
                return false;
            }
        }
        let Some(current) = doc.line(s.id) else {
            return false;
        };
        let mut updated = (**current).clone();
        updated.text = s.layers.top.clone();
        updated.layer = layer_field(s.new_layer);
        updated.edited = true;
        if !doc.replace_line(SharedLine::new(updated)) {
            return false;
        }
    }
    true
}

pub fn build_layer_stacks(
    session: &mut DocumentSession,
    options: &LayerOptions,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let plan = plan_layers(
        session.document(),
        &session.selection().selected,
        options,
        visible,
    )
    .map_err(|_| CommandRefusal::Invalid)?;
    if plan.sources.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = plan.sources.iter().map(|s| s.id).collect();
    let selection = session.selection().clone();
    session.run(Command::new(
        b"Blur and glow layers".to_vec(),
        session.revision(),
        touches,
        false,
        move |doc| apply_layer_plan(doc, &plan),
    ))?;
    session.set_selection(selection);
    Ok(())
}

const MAX_LAYER_SETTINGS_JSON_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatLayerError {
    NotConfigured,
    Refused(CommandRefusal),
}

fn json_bool(map: &Map<String, Value>, key: &str, fallback: bool) -> bool {
    match map.get(key) {
        Some(Value::Bool(b)) => *b,
        _ => fallback,
    }
}

fn json_number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn json_colour(value: Option<&Value>) -> Option<Colour> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let mut c = decode_colour(text.as_bytes());
    c.a = 0;
    Some(c)
}

fn json_alpha(value: Option<&Value>, fallback: i32) -> i32 {
    let Some(val) = value else {
        return fallback;
    };
    let parsed = match val {
        Value::String(s) => i32::from_str_radix(s.trim(), 16).ok(),
        Value::Number(n) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        _ => None,
    };
    parsed.map_or(fallback, |a| a.clamp(0, 255))
}

fn format_ass_colour(colour: Option<Colour>) -> String {
    match colour {
        Some(c) => format!(
            "&H{:02X}{:02X}{:02X}&",
            c.b.clamp(0, 255),
            c.g.clamp(0, 255),
            c.r.clamp(0, 255)
        ),
        None => String::new(),
    }
}

fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return String::from("0");
    }
    let rounded = (value * 1000.0).round() / 1000.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

impl LayerOptions {
    /// Parses remembered options from `typesetting.layerOptions` JSON. Returns `None` when the
    /// input is empty, oversized, or not a JSON object.
    pub fn from_settings_json(raw: &str) -> Option<Self> {
        if raw.is_empty() || raw.len() > MAX_LAYER_SETTINGS_JSON_BYTES {
            return None;
        }
        let Value::Object(map) = serde_json::from_str::<Value>(raw).ok()? else {
            return None;
        };
        let mut out = Self::default();
        out.glow = json_bool(&map, "glow", out.glow);
        if let Some(Value::Array(rows)) = map.get("glows") {
            let mut glows = Vec::with_capacity(rows.len().min(MAX_GLOWS));
            for row in rows.iter().take(MAX_GLOWS) {
                if let Value::Object(g) = row {
                    let mut layer = GlowLayer::default();
                    if let Some(blur) = json_number(g.get("blur")) {
                        layer.blur = blur.max(0.0);
                    }
                    if let Some(border) = json_number(g.get("border")) {
                        layer.border = border;
                    }
                    layer.colour = json_colour(g.get("colour"));
                    layer.alpha = json_alpha(g.get("alpha"), layer.alpha);
                    glows.push(layer);
                }
            }
            if !glows.is_empty() {
                out.glows = glows;
            }
        }
        out.border = json_bool(&map, "border", out.border);
        out.under = match map.get("under").and_then(Value::as_str) {
            Some("transparent") => UnderBorder::Transparent,
            _ => UnderBorder::BorderColour,
        };
        out.border_blur = json_number(map.get("borderBlur")).map(|v| v.max(0.0));
        out.fade_fix = json_bool(&map, "fadeFix", out.fade_fix);
        if let Some(ms) = json_number(map.get("fadeMs")) {
            out.fade_ms = (ms.round() as i32).max(0);
        }
        out.second_border = json_bool(&map, "secondBorder", out.second_border);
        if let Some(width) = json_number(map.get("secondWidth")) {
            out.second_width = width.max(0.0);
        }
        out.second_colour = json_colour(map.get("secondColour"));
        out.shadow = json_bool(&map, "shadow", out.shadow);
        out.steps =
            json_number(map.get("steps")).map(|s| (s.round() as i32).clamp(1, MAX_SHADOW_STEPS));
        out.near_colour = json_colour(map.get("nearColour"));
        out.far_colour = json_colour(map.get("farColour"));
        out.near_alpha = json_alpha(map.get("nearAlpha"), out.near_alpha);
        out.far_alpha = json_alpha(map.get("farAlpha"), out.far_alpha);
        if let Some(blur) = json_number(map.get("defaultBlur")) {
            out.default_blur = blur.max(0.0);
        }
        Some(out)
    }

    pub fn to_settings_json(&self) -> String {
        let glows: Vec<Value> = self
            .glows
            .iter()
            .take(MAX_GLOWS)
            .map(|g| {
                let border = if g.border >= 0.0 {
                    format!("+{}", format_number(g.border))
                } else {
                    format_number(g.border)
                };
                json!({
                    "blur": format_number(g.blur),
                    "border": border,
                    "colour": format_ass_colour(g.colour),
                    "alpha": format!("{:02X}", g.alpha.clamp(0, 255)),
                })
            })
            .collect();
        json!({
            "glow": self.glow,
            "glows": glows,
            "border": self.border,
            "under": match self.under {
                UnderBorder::BorderColour => "border",
                UnderBorder::Transparent => "transparent",
            },
            "borderBlur": self.border_blur.map(format_number).unwrap_or_default(),
            "fadeFix": self.fade_fix,
            "fadeMs": self.fade_ms.to_string(),
            "secondBorder": self.second_border,
            "secondWidth": format_number(self.second_width),
            "secondColour": format_ass_colour(self.second_colour),
            "shadow": self.shadow,
            "steps": self.steps.map(|s| s.to_string()).unwrap_or_default(),
            "nearColour": format_ass_colour(self.near_colour),
            "farColour": format_ass_colour(self.far_colour),
            "nearAlpha": format!("{:02X}", self.near_alpha.clamp(0, 255)),
            "farAlpha": format!("{:02X}", self.far_alpha.clamp(0, 255)),
            "defaultBlur": format_number(self.default_blur),
        })
        .to_string()
    }

    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Option<Self> {
        Self::from_settings_json(&settings.text(ids::TYPESETTING_LAYER_OPTIONS))
    }

    pub fn from_settings_or_default<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self::from_settings(settings).unwrap_or_default()
    }

    pub fn save_to_settings<S: SettingsStorage>(
        &self,
        settings: &mut Settings<S>,
    ) -> Result<(), SetError> {
        settings.set(ids::TYPESETTING_LAYER_OPTIONS, self.to_settings_json())
    }
}

/// Re-applies the last saved `typesetting.layerOptions` onto `session`'s selection and returns
/// the number of newly inserted layer lines.
pub fn repeat_layer_builders_from_settings<S: SettingsStorage>(
    settings: &Settings<S>,
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<usize, RepeatLayerError> {
    let options = LayerOptions::from_settings(settings).ok_or(RepeatLayerError::NotConfigured)?;
    let before = session.document().lines().count();
    build_layer_stacks(session, &options, visible).map_err(RepeatLayerError::Refused)?;
    Ok(session.document().lines().count().saturating_sub(before))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_document::Selection;
    use hikari_settings::MemoryStorage;

    #[test]
    fn layer_options_roundtrips_through_settings_and_caps_glows() {
        let mut settings = Settings::new(MemoryStorage::default());
        assert!(LayerOptions::from_settings(&settings).is_none());
        assert_eq!(
            LayerOptions::from_settings_or_default(&settings),
            LayerOptions::default()
        );

        let custom = LayerOptions {
            glow: true,
            glows: vec![
                GlowLayer {
                    blur: 4.5,
                    border: 1.25,
                    colour: Some(Colour {
                        r: 0x12,
                        g: 0x34,
                        b: 0x56,
                        a: 0,
                    }),
                    alpha: 0xA4,
                },
                GlowLayer {
                    blur: 8.0,
                    border: -0.5,
                    colour: None,
                    alpha: 0x40,
                },
            ],
            border: true,
            under: UnderBorder::Transparent,
            border_blur: Some(1.5),
            fade_fix: false,
            fade_ms: 90,
            second_border: true,
            second_width: 3.5,
            second_colour: Some(Colour {
                r: 0xFF,
                g: 0x80,
                b: 0x00,
                a: 0,
            }),
            shadow: true,
            steps: Some(12),
            near_colour: Some(Colour {
                r: 0x10,
                g: 0x20,
                b: 0x30,
                a: 0,
            }),
            far_colour: None,
            near_alpha: 0x10,
            far_alpha: 0xC0,
            default_blur: 1.2,
        };
        custom.save_to_settings(&mut settings).unwrap();
        let loaded = LayerOptions::from_settings(&settings).unwrap();
        assert_eq!(loaded, custom);

        let too_many_glows = format!(
            r#"{{"glows":[{}]}}"#,
            vec![r#"{"blur":"3","border":"+0","colour":"","alpha":"80"}"#; 15].join(",")
        );
        let parsed = LayerOptions::from_settings_json(&too_many_glows).unwrap();
        assert_eq!(parsed.glows.len(), MAX_GLOWS);

        assert!(LayerOptions::from_settings_json("not json").is_none());
        assert!(LayerOptions::from_settings_json("[]").is_none());
        let huge = format!(r#"{{"glow":true,"pad":"{}"}}"#, "x".repeat(70_000));
        assert!(LayerOptions::from_settings_json(&huge).is_none());
    }

    #[test]
    fn repeat_layer_builders_reads_saved_settings_and_builds_layers() {
        let ass = concat!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
            "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello\n"
        );
        let mut session = DocumentSession::from_loaded(load_ass(ass.as_bytes()));
        let first_id = session.document().lines().next().unwrap().id;
        session.set_selection(Selection {
            active: Some(first_id),
            selected: BTreeSet::from([first_id]),
            anchor: Some(first_id),
            extent: None,
        });

        let mut settings = Settings::new(MemoryStorage::default());
        assert_eq!(
            repeat_layer_builders_from_settings(&settings, &mut session, None),
            Err(RepeatLayerError::NotConfigured)
        );

        LayerOptions::default()
            .save_to_settings(&mut settings)
            .unwrap();
        let built = repeat_layer_builders_from_settings(&settings, &mut session, None).unwrap();
        assert!(built >= 2);
        assert_eq!(session.document().lines().count(), 1 + built);
    }
}
