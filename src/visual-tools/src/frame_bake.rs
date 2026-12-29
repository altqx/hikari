use hikari_cmath_sys::ExactMaths;
use std::collections::BTreeMap;

use crate::override_blocks::{
    Item, Kind, Piece, Tag, Values, arguments, canonical, fixed, format_values, hex_value, kind_of,
    number, parse, parse_tags, parse_value, serialize,
};
use crate::style::StyleValues;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BakeFrame {
    pub now: f64,
    pub duration: f64,
    pub play_res_x: i32,
    pub play_res_y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RetimeWindow {
    pub offset: f64,
    pub duration: f64,
    pub line_duration: f64,
}

type State = BTreeMap<Vec<u8>, Values>;

fn style_state(s: &StyleValues) -> State {
    let mut st = State::new();
    st.insert(b"fs".to_vec(), vec![number(&s.fontsize)]);
    st.insert(b"fsp".to_vec(), vec![number(&s.spacing)]);
    st.insert(b"fscx".to_vec(), vec![number(&s.scale_x)]);
    st.insert(b"fscy".to_vec(), vec![number(&s.scale_y)]);
    st.insert(b"frz".to_vec(), vec![number(&s.angle)]);
    for zero in [&b"frx"[..], b"fry", b"fax", b"fay", b"blur", b"be"] {
        st.insert(zero.to_vec(), vec![0.0]);
    }
    let outline = number(&s.outline_width);
    for name in [&b"bord"[..], b"xbord", b"ybord"] {
        st.insert(name.to_vec(), vec![outline]);
    }
    let shadow = number(&s.shadow);
    for name in [&b"shad"[..], b"xshad", b"yshad"] {
        st.insert(name.to_vec(), vec![shadow]);
    }
    let colours = [&s.primary, &s.secondary, &s.outline, &s.back];
    for (n, c) in colours.iter().enumerate() {
        let digit = b'1' + (n as u8);
        st.insert(vec![digit, b'c'], vec![c.r as f64, c.g as f64, c.b as f64]);
        st.insert(vec![digit, b'a'], vec![c.a as f64]);
    }
    st.insert(b"alpha".to_vec(), vec![s.primary.a as f64]);
    st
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

fn apply_tag(state: &mut State, tag: &Tag, style: &StyleValues, styles: &[StyleValues]) {
    if tag.name == b"r" {
        *state = style_state(style_named(&tag.value, style, styles));
        return;
    }
    let name = canonical(&tag.name);
    let kind = kind_of(name);
    let Some(value) = parse_value(kind, &tag.value) else {
        return;
    };
    state.insert(name.to_vec(), value.clone());
    if name == b"alpha" {
        for n in [&b"1a"[..], b"2a", b"3a", b"4a"] {
            state.insert(n.to_vec(), value.clone());
        }
    }
}

fn last_since_reset<'a>(block: &'a mut Piece, canonical_name: &[u8]) -> Option<&'a mut Item> {
    for item in block.items.iter_mut().rev() {
        if let Some(tag) = &item.tag {
            if tag.name == b"r" {
                break;
            }
            if canonical(&tag.name) == canonical_name {
                return Some(item);
            }
        }
    }
    None
}

fn set_tag(block: &mut Piece, tag: Tag) {
    let cname = canonical(&tag.name).to_vec();
    if let Some(existing) = last_since_reset(block, &cname) {
        if let Some(t) = existing.tag.as_mut() {
            t.value = tag.value;
        }
    } else {
        block.items.push(Item::from_tag(tag));
    }
}

fn progress(now: f64, t1: f64, t2: f64, accel: f64) -> f64 {
    if now < t1 {
        return 0.0;
    }
    if now >= t2 {
        return 1.0;
    }
    ((now - t1) / (t2 - t1)).exact_powf(accel)
}

fn bake_move(pieces: &mut [Piece], frame: BakeFrame) {
    let mut move_pos = None;
    'outer: for (pi, p) in pieces.iter().enumerate() {
        for (ii, item) in p.items.iter().enumerate() {
            if item.tag.as_ref().is_some_and(|t| t.name == b"move") {
                move_pos = Some((pi, ii));
                break 'outer;
            }
        }
    }
    let Some((pi, ii)) = move_pos else {
        return;
    };
    let args = {
        let Some(tag) = pieces[pi].items[ii].tag.as_ref() else {
            return;
        };
        arguments(&tag.value)
    };
    if args.len() < 4 {
        return;
    }
    let (x1, y1, x2, y2) = (
        number(&args[0]),
        number(&args[1]),
        number(&args[2]),
        number(&args[3]),
    );
    if x1 == x2 && y1 == y2 {
        return;
    }
    let (mut t1, mut t2) = if args.len() >= 6 {
        (number(&args[4]), number(&args[5]))
    } else {
        (0.0, 0.0)
    };
    if t1 > t2 {
        std::mem::swap(&mut t1, &mut t2);
    }
    if t1 <= 0.0 && t2 <= 0.0 {
        t1 = 0.0;
        t2 = frame.duration;
    }
    let k = if frame.now <= t1 {
        0.0
    } else if frame.now >= t2 {
        1.0
    } else {
        (frame.now - t1) / (t2 - t1)
    };
    pieces[pi].items[ii].tag = Some(Tag {
        name: b"pos".to_vec(),
        value: format!(
            "({},{})",
            fixed(x1 + (x2 - x1) * k),
            fixed(y1 + (y2 - y1) * k)
        )
        .into_bytes(),
    });
    for p in pieces.iter_mut() {
        p.items
            .retain(|i| !i.tag.as_ref().is_some_and(|t| t.name == b"move"));
    }
}

fn bake_transforms(
    pieces: &mut [Piece],
    style: &StyleValues,
    styles: &[StyleValues],
    frame: BakeFrame,
) {
    let mut state = style_state(style);
    for block in pieces.iter_mut() {
        if !block.block {
            continue;
        }
        for item in &block.items {
            if let Some(tag) = &item.tag
                && tag.name != b"t"
            {
                apply_tag(&mut state, tag, style, styles);
            }
        }
        let transforms: Vec<Tag> = block
            .items
            .iter()
            .filter_map(|item| item.tag.as_ref().filter(|t| t.name == b"t").cloned())
            .collect();
        if transforms.is_empty() {
            continue;
        }
        block
            .items
            .retain(|i| !i.tag.as_ref().is_some_and(|t| t.name == b"t"));
        let mut current: State = State::new();
        for t in &transforms {
            let Some(open) = t.value.iter().position(|&b| b == b'(') else {
                continue;
            };
            let close = t.value.iter().rposition(|&b| b == b')');
            let inside = match close {
                Some(c) if c > open => &t.value[open + 1..c],
                _ => &t.value[open + 1..],
            };
            let tags_at = inside.iter().position(|&b| b == b'\\');
            let prefix = match tags_at {
                Some(pos) => &inside[..pos],
                None => inside,
            };
            let mut paren = Vec::with_capacity(prefix.len() + 2);
            paren.push(b'(');
            paren.extend_from_slice(prefix);
            paren.push(b')');
            let mut numbers = Vec::new();
            for a in arguments(&paren) {
                if a.iter().any(|&b| b != b' ') {
                    numbers.push(number(&a));
                }
            }
            let (mut t1, mut t2, mut accel) = (0.0, 0.0, 1.0);
            if numbers.len() == 1 {
                accel = numbers[0];
            } else if numbers.len() >= 2 {
                t1 = numbers[0];
                t2 = numbers[1];
                if numbers.len() >= 3 {
                    accel = numbers[2];
                }
            }
            if t2 == 0.0 {
                t2 = frame.duration;
            }
            let k = progress(frame.now, t1, t2, accel);
            let Some(tags_at) = tags_at else {
                continue;
            };
            for inner in parse_tags(&inside[tags_at..]) {
                let Some(inner_tag) = inner.tag else {
                    continue;
                };
                let name = canonical(&inner_tag.name).to_vec();
                let kind = kind_of(&name);
                let Some(target) = parse_value(kind, &inner_tag.value) else {
                    if k >= 1.0 {
                        set_tag(block, inner_tag);
                    }
                    continue;
                };
                let from = current
                    .get(&name)
                    .or_else(|| state.get(&name))
                    .cloned()
                    .unwrap_or_else(|| {
                        vec![
                            0.0,
                            0.0,
                            f64::from(frame.play_res_x),
                            f64::from(frame.play_res_y),
                        ]
                    });
                let mut reached = target.clone();
                for c in 0..reached.len().min(from.len()) {
                    reached[c] = from[c] + (target[c] - from[c]) * k;
                }
                set_tag(
                    block,
                    Tag {
                        name: inner_tag.name,
                        value: format_values(kind, &reached),
                    },
                );
                current.insert(name, reached);
            }
        }
        for (name, reached) in current {
            state.insert(name, reached);
        }
        if block.items.is_empty() {
            block.emptied = true;
        }
    }
}

fn fade_level(fade: &Tag, frame: BakeFrame) -> f64 {
    let args = arguments(&fade.value);
    let (a1, a2, a3, mut t1, t2, mut t3, mut t4);
    if fade.name == b"fad" {
        if args.len() < 2 {
            return 0.0;
        }
        a1 = 255.0;
        a2 = 0.0;
        a3 = 255.0;
        t1 = -1.0;
        t4 = -1.0;
        t2 = number(&args[0]);
        t3 = number(&args[1]);
    } else {
        if args.len() < 7 {
            return 0.0;
        }
        a1 = number(&args[0]);
        a2 = number(&args[1]);
        a3 = number(&args[2]);
        t1 = number(&args[3]);
        t2 = number(&args[4]);
        t3 = number(&args[5]);
        t4 = number(&args[6]);
    }
    if t1 == -1.0 && t4 == -1.0 {
        t1 = 0.0;
        t4 = frame.duration;
        t3 = t4 - t3;
    }
    let now = frame.now;
    if now < t1 {
        return a1;
    }
    if now < t2 {
        return a1 * (1.0 - (now - t1) / (t2 - t1)) + a2 * ((now - t1) / (t2 - t1));
    }
    if now < t3 {
        return a2;
    }
    if now < t4 {
        return a2 * (1.0 - (now - t3) / (t4 - t3)) + a3 * ((now - t3) / (t4 - t3));
    }
    a3
}

fn style_alphas(style: &StyleValues, faded: impl Fn(f64) -> f64) -> Vec<Item> {
    let alphas = [
        style.primary.a,
        style.secondary.a,
        style.outline.a,
        style.back.a,
    ];
    let item = |name: Vec<u8>, a: i64| {
        Item::from_tag(Tag {
            name,
            value: format_values(Kind::Alpha, &[faded(a as f64)]),
        })
    };
    if alphas.iter().all(|&a| a == alphas[0]) {
        return vec![item(b"alpha".to_vec(), alphas[0])];
    }
    (b'1'..)
        .zip(alphas)
        .map(|(digit, a)| item(vec![digit, b'a'], a))
        .collect()
}

fn bake_fade(
    pieces: &mut Vec<Piece>,
    style: &StyleValues,
    styles: &[StyleValues],
    frame: BakeFrame,
) {
    let mut fade: Option<Tag> = None;
    for name in [&b"fad"[..], b"fade"] {
        if fade.is_some() {
            break;
        }
        for p in pieces.iter() {
            for item in &p.items {
                if fade.is_none()
                    && let Some(t) = &item.tag
                    && t.name == name
                {
                    fade = Some(t.clone());
                }
            }
        }
    }
    let Some(fade) = fade else {
        return;
    };
    for p in pieces.iter_mut() {
        let had = !p.items.is_empty();
        p.items.retain(|i| {
            !i.tag
                .as_ref()
                .is_some_and(|t| t.name == b"fad" || t.name == b"fade")
        });
        if had && p.items.is_empty() {
            p.emptied = true;
        }
    }
    let level = fade_level(&fade, frame);
    if level <= 0.0 {
        return;
    }
    let faded = |a: f64| -> f64 { (a - (a * level - 127.0) / 255.0 + level).clamp(0.0, 255.0) };
    for p in pieces.iter_mut() {
        for mut item in std::mem::take(&mut p.items) {
            let mut reset_alphas = Vec::new();
            if let Some(tag) = item.tag.as_mut() {
                if tag.name == b"r" {
                    reset_alphas = style_alphas(style_named(&tag.value, style, styles), faded);
                } else if kind_of(canonical(&tag.name)) == Kind::Alpha {
                    let cur = f64::from(hex_value(&tag.value) & 0xFF);
                    tag.value = format_values(Kind::Alpha, &[faded(cur)]);
                }
            }
            p.items.push(item);
            p.items.append(&mut reset_alphas);
        }
    }
    if pieces.is_empty() || !pieces[0].block {
        pieces.insert(
            0,
            Piece {
                block: true,
                emptied: false,
                text: Vec::new(),
                items: Vec::new(),
            },
        );
    }
    pieces[0].items.splice(0..0, style_alphas(style, faded));
    pieces[0].emptied = false;
}

fn animates(pieces: &[Piece]) -> bool {
    pieces.iter().any(|p| {
        p.items.iter().any(|item| {
            item.tag
                .as_ref()
                .is_some_and(|t| matches!(t.name.as_slice(), b"t" | b"fad" | b"fade" | b"move"))
        })
    })
}

pub fn bake_animations(
    text: &[u8],
    style: &StyleValues,
    styles: &[StyleValues],
    frame: BakeFrame,
) -> Vec<u8> {
    let mut pieces = parse(text);
    if !animates(&pieces) {
        return text.to_vec();
    }
    bake_move(&mut pieces, frame);
    bake_transforms(&mut pieces, style, styles, frame);
    bake_fade(&mut pieces, style, styles, frame);
    serialize(&pieces)
}

fn whole(v: f64) -> Vec<u8> {
    (v.round() as i64).to_string().into_bytes()
}

fn joined(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![b'('];
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(part);
    }
    out.push(b')');
    out
}

fn retime_move(mov: &Tag, w: RetimeWindow) -> Vec<Item> {
    let args = arguments(&mov.value);
    if args.len() < 4 {
        return vec![Item::from_tag(mov.clone())];
    }
    let (mut t1, mut t2) = if args.len() >= 6 {
        (number(&args[4]), number(&args[5]))
    } else {
        (0.0, 0.0)
    };
    if t1 > t2 {
        std::mem::swap(&mut t1, &mut t2);
    }
    if t1 <= 0.0 && t2 <= 0.0 {
        t1 = 0.0;
        t2 = w.line_duration;
    }
    t1 -= w.offset;
    t2 -= w.offset;
    if t2 <= 0.0 {
        return vec![Item::from_tag(Tag {
            name: b"pos".to_vec(),
            value: joined(&[args[2].clone(), args[3].clone()]),
        })];
    }
    if t1 >= w.duration {
        return vec![Item::from_tag(Tag {
            name: b"pos".to_vec(),
            value: joined(&[args[0].clone(), args[1].clone()]),
        })];
    }
    vec![Item::from_tag(Tag {
        name: b"move".to_vec(),
        value: joined(&[
            args[0].clone(),
            args[1].clone(),
            args[2].clone(),
            args[3].clone(),
            whole(t1),
            whole(t2),
        ]),
    })]
}

fn retime_transform(transform: &Tag, w: RetimeWindow) -> Vec<Item> {
    let Some(open) = transform.value.iter().position(|&b| b == b'(') else {
        return vec![Item::from_tag(transform.clone())];
    };
    let close = transform.value.iter().rposition(|&b| b == b')');
    let inside = match close {
        Some(c) if c > open => &transform.value[open + 1..c],
        _ => &transform.value[open + 1..],
    };
    let Some(tags_at) = inside.iter().position(|&b| b == b'\\') else {
        return vec![Item::from_tag(transform.clone())];
    };
    let mut paren = Vec::with_capacity(tags_at + 2);
    paren.push(b'(');
    paren.extend_from_slice(&inside[..tags_at]);
    paren.push(b')');
    let mut numbers = Vec::new();
    for a in arguments(&paren) {
        if a.iter().any(|&b| b != b' ') {
            numbers.push(a);
        }
    }
    let (mut t1, mut t2) = (0.0, 0.0);
    let mut accel = None;
    if numbers.len() == 1 {
        accel = Some(numbers[0].clone());
    } else if numbers.len() >= 2 {
        t1 = number(&numbers[0]);
        t2 = number(&numbers[1]);
        if numbers.len() >= 3 {
            accel = Some(numbers[2].clone());
        }
    }
    if t2 == 0.0 {
        t2 = w.line_duration;
    }
    t1 -= w.offset;
    t2 -= w.offset;
    let tags = &inside[tags_at..];
    if t2 <= 0.0 {
        return parse_tags(tags)
            .into_iter()
            .filter(|i| i.tag.is_some())
            .collect();
    }
    if t1 >= w.duration {
        return Vec::new();
    }
    let mut parts = vec![whole(t1), whole(t2)];
    if let Some(a) = accel {
        parts.push(a);
    }
    parts.push(tags.to_vec());
    vec![Item::from_tag(Tag {
        name: b"t".to_vec(),
        value: joined(&parts),
    })]
}

fn retime_fade(fade: &Tag, w: RetimeWindow) -> Vec<Item> {
    let args = arguments(&fade.value);
    let alphas: Vec<Vec<u8>>;
    let mut t = [0.0f64; 4];
    if fade.name == b"fad" {
        if args.len() < 2 {
            return vec![Item::from_tag(fade.clone())];
        }
        alphas = vec![b"255".to_vec(), b"0".to_vec(), b"255".to_vec()];
        t[0] = 0.0;
        t[1] = number(&args[0]);
        t[2] = w.line_duration - number(&args[1]);
        t[3] = w.line_duration;
    } else {
        if args.len() < 7 {
            return vec![Item::from_tag(fade.clone())];
        }
        alphas = vec![args[0].clone(), args[1].clone(), args[2].clone()];
        for i in 0..4 {
            t[i] = number(&args[3 + i]);
        }
    }
    for v in &mut t {
        *v -= w.offset;
    }
    if t[1] <= 0.0 && t[2] >= w.duration && number(&alphas[1]) == 0.0 {
        return Vec::new();
    }
    vec![Item::from_tag(Tag {
        name: b"fade".to_vec(),
        value: joined(&[
            alphas[0].clone(),
            alphas[1].clone(),
            alphas[2].clone(),
            whole(t[0]),
            whole(t[1]),
            whole(t[2]),
            whole(t[3]),
        ]),
    })]
}

pub fn retime_animations(text: &[u8], window: RetimeWindow) -> Vec<u8> {
    let mut pieces = parse(text);
    if !animates(&pieces) {
        return text.to_vec();
    }
    for p in &mut pieces {
        if !p.block {
            continue;
        }
        let had = !p.items.is_empty();
        let mut items = Vec::new();
        for item in std::mem::take(&mut p.items) {
            let Some(tag) = &item.tag else {
                items.push(item);
                continue;
            };
            let now = match tag.name.as_slice() {
                b"move" => retime_move(tag, window),
                b"t" => retime_transform(tag, window),
                b"fad" | b"fade" => retime_fade(tag, window),
                _ => vec![item],
            };
            items.extend(now);
        }
        if had && items.is_empty() {
            p.emptied = true;
        }
        p.items = items;
    }
    serialize(&pieces)
}
