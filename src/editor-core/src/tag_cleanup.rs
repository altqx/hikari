use std::collections::{BTreeMap, BTreeSet};

use crate::lua_pattern;

pub const TAG_FAMILY_COUNT: usize = 22;

/// Semantic family of an ASS override tag for targeted removal and redundancy checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TagFamily {
    Colour = 0,
    Alpha = 1,
    Border = 2,
    Shadow = 3,
    Blur = 4,
    Font = 5,
    Scale = 6,
    Spacing = 7,
    Rotation = 8,
    Shear = 9,
    FontStyle = 10,
    Position = 11,
    Origin = 12,
    Alignment = 13,
    Clip = 14,
    Fade = 15,
    Transform = 16,
    Karaoke = 17,
    Reset = 18,
    WrapStyle = 19,
    Drawing = 20,
    Other = 21,
}

/// Bitset of [`TagFamily`] values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TagFamilies(u32);

impl TagFamilies {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self((1u32 << TAG_FAMILY_COUNT) - 1);

    pub fn from_iter_families(iter: impl IntoIterator<Item = TagFamily>) -> Self {
        let mut set = Self::EMPTY;
        for f in iter {
            set.insert(f);
        }
        set
    }

    pub fn insert(&mut self, family: TagFamily) {
        self.0 |= 1u32 << (family as u8);
    }

    pub const fn contains(self, family: TagFamily) -> bool {
        (self.0 & (1u32 << (family as u8))) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Which `{...}` override blocks [`remove_tags`] targets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BlockScope {
    Start,
    Inline,
    #[default]
    All,
}

/// Cleanup passes run after tag removal in field order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupOptions {
    pub remove_comments: bool,
    pub merge_blocks: bool,
    pub drop_redundant: bool,
    pub clean_tags: bool,
    pub delete_empty_lines: bool,
}

/// Full configuration for [`apply`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TagCleanupOptions {
    pub families: TagFamilies,
    pub scope: BlockScope,
    pub cleanup: CleanupOptions,
}

const KNOWN_TAG_NAMES: [&str; 53] = [
    "iclip", "alpha", "xbord", "ybord", "xshad", "yshad", "clip", "bord", "shad", "blur", "fscx",
    "fscy", "fade", "move", "fsp", "frx", "fry", "frz", "fax", "fay", "fad", "pos", "org", "pbo",
    "fs", "fr", "fn", "fe", "an", "be", "kf", "ko", "kt", "1c", "2c", "3c", "4c", "1a", "2a", "3a",
    "4a", "b", "i", "u", "s", "a", "q", "p", "r", "t", "k", "K", "c",
];

#[derive(Debug, Clone)]
struct Tag {
    name: String,
    value: String,
}

#[derive(Debug, Clone)]
struct Item {
    tag: Option<Tag>,
    raw: String,
}

#[derive(Debug, Clone)]
struct Piece {
    block: bool,
    text: String,
    items: Vec<Item>,
    had_tags: bool,
}

/// Maps an ASS override tag name (without leading `\`) to its [`TagFamily`].
pub fn family_of(name: &str) -> TagFamily {
    match name {
        "c" | "1c" | "2c" | "3c" | "4c" => TagFamily::Colour,
        "alpha" | "1a" | "2a" | "3a" | "4a" => TagFamily::Alpha,
        "bord" | "xbord" | "ybord" => TagFamily::Border,
        "shad" | "xshad" | "yshad" => TagFamily::Shadow,
        "blur" | "be" => TagFamily::Blur,
        "fn" | "fs" | "fe" => TagFamily::Font,
        "fscx" | "fscy" => TagFamily::Scale,
        "fsp" => TagFamily::Spacing,
        "frz" | "fr" | "frx" | "fry" => TagFamily::Rotation,
        "fax" | "fay" => TagFamily::Shear,
        "b" | "i" | "u" | "s" => TagFamily::FontStyle,
        "pos" | "move" => TagFamily::Position,
        "org" => TagFamily::Origin,
        "an" | "a" => TagFamily::Alignment,
        "clip" | "iclip" => TagFamily::Clip,
        "fad" | "fade" => TagFamily::Fade,
        "t" => TagFamily::Transform,
        "k" | "K" | "kf" | "ko" | "kt" => TagFamily::Karaoke,
        "r" => TagFamily::Reset,
        "q" => TagFamily::WrapStyle,
        "p" | "pbo" => TagFamily::Drawing,
        _ => TagFamily::Other,
    }
}

fn parse_tags(content: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let Some(mut i) = content.find('\\') else {
        if !content.is_empty() {
            items.push(Item {
                tag: None,
                raw: content.to_owned(),
            });
        }
        return items;
    };
    if i != 0 {
        items.push(Item {
            tag: None,
            raw: content[..i].to_owned(),
        });
    }
    let bytes = content.as_bytes();
    while i < bytes.len() {
        let rest = &content[i + 1..];
        let name = KNOWN_TAG_NAMES
            .iter()
            .copied()
            .find(|known| rest.starts_with(known))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let n = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
                rest[..n].to_owned()
            });
        let mut end = i + 1 + name.len();
        let mut depth = 0usize;
        while end < bytes.len() {
            match bytes[end] {
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b'\\' if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        let value = content[i + 1 + name.len()..end].to_owned();
        items.push(Item {
            tag: Some(Tag { name, value }),
            raw: String::new(),
        });
        i = end;
    }
    items
}

fn parse_pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let Some(rel_open) = text[i..].find('{') else {
            pieces.push(Piece {
                block: false,
                text: text[i..].to_owned(),
                items: Vec::new(),
                had_tags: false,
            });
            break;
        };
        let open = i + rel_open;
        let Some(rel_close) = text[open..].find('}') else {
            pieces.push(Piece {
                block: false,
                text: text[i..].to_owned(),
                items: Vec::new(),
                had_tags: false,
            });
            break;
        };
        let close = open + rel_close;
        if open > i {
            pieces.push(Piece {
                block: false,
                text: text[i..open].to_owned(),
                items: Vec::new(),
                had_tags: false,
            });
        }
        let items = parse_tags(&text[open + 1..close]);
        let had_tags = items.iter().any(|item| item.tag.is_some());
        pieces.push(Piece {
            block: true,
            text: String::new(),
            items,
            had_tags,
        });
        i = close + 1;
    }
    pieces
}

fn serialize_items(items: &[Item]) -> String {
    let mut out = String::new();
    for item in items {
        if let Some(tag) = &item.tag {
            out.push('\\');
            out.push_str(&tag.name);
            out.push_str(&tag.value);
        } else {
            out.push_str(&item.raw);
        }
    }
    out
}

fn serialize_pieces(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for p in pieces {
        if !p.block {
            out.push_str(&p.text);
            continue;
        }
        let has_tags = p.items.iter().any(|item| item.tag.is_some());
        let has_comment = p
            .items
            .iter()
            .any(|item| item.tag.is_none() && !item.raw.is_empty());
        if p.had_tags && !has_tags && !has_comment {
            continue;
        }
        out.push('{');
        out.push_str(&serialize_items(&p.items));
        out.push('}');
    }
    out
}

fn canonical(name: &str) -> &str {
    match name {
        "c" => "1c",
        "fr" => "frz",
        other => other,
    }
}

fn filter_transform(t: &mut Tag, keep: &impl Fn(&Tag) -> bool) -> bool {
    if !t.value.starts_with('(') {
        return false;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (idx, b) in t.value.bytes().enumerate() {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                close = Some(idx);
                break;
            }
        }
    }
    let Some(close) = close else {
        return false;
    };
    let inner = &t.value[1..close];
    let Some(first) = inner.find('\\') else {
        return false;
    };
    let mut items = parse_tags(&inner[first..]);
    items.retain(|item| item.tag.as_ref().is_none_or(keep));
    let emptied = items.is_empty();
    t.value = format!(
        "({}{}{}",
        &inner[..first],
        serialize_items(&items),
        &t.value[close..]
    );
    emptied
}

fn last_wins(family: TagFamily) -> bool {
    !matches!(
        family,
        TagFamily::Position
            | TagFamily::Origin
            | TagFamily::Alignment
            | TagFamily::Clip
            | TagFamily::Fade
            | TagFamily::Transform
            | TagFamily::Karaoke
            | TagFamily::Reset
            | TagFamily::WrapStyle
            | TagFamily::Drawing
            | TagFamily::Other
    )
}

fn is_relative(tag: &Tag) -> bool {
    tag.name == "fs" && (tag.value.starts_with('+') || tag.value.starts_with('-'))
}

fn line_wide_key(name: &str) -> Option<&'static str> {
    match family_of(name) {
        TagFamily::Position => Some("pos"),
        TagFamily::Origin => Some("org"),
        TagFamily::Alignment => Some("an"),
        TagFamily::Fade => Some("fad"),
        _ => None,
    }
}

/// Removes tags belonging to `families` in `scope`, including inside `\t(...)`, dropping emptied blocks.
pub fn remove_tags(text: &str, families: TagFamilies, scope: BlockScope) -> String {
    if families.is_empty() {
        return text.to_owned();
    }
    let mut pieces = parse_pieces(text);
    let keep = |t: &Tag| !families.contains(family_of(&t.name));
    for (idx, piece) in pieces.iter_mut().enumerate() {
        let is_start = idx == 0;
        if !piece.block
            || (scope == BlockScope::Start && !is_start)
            || (scope == BlockScope::Inline && is_start)
        {
            continue;
        }
        piece.items.retain_mut(|item| {
            let Some(tag) = item.tag.as_mut() else {
                return true;
            };
            if !keep(tag) {
                return false;
            }
            if tag.name == "t" {
                return !filter_transform(tag, &keep);
            }
            true
        });
    }
    serialize_pieces(&pieces)
}

/// Removes `{...}` blocks containing only comments (or `\N`).
pub fn remove_comments(text: &str) -> String {
    let mut pieces = parse_pieces(text);
    pieces.retain(|p| {
        !(p.block
            && p.items
                .iter()
                .all(|item| item.tag.as_ref().is_none_or(|t| t.name == "N")))
    });
    serialize_pieces(&pieces)
}

/// Merges adjacent `{...}{...}` tag blocks into a single block.
pub fn merge_blocks(text: &str) -> String {
    let mut out = text.to_owned();
    loop {
        let r = lua_pattern::gsub(&out, r"({\[^}]-)}{(\[^}]-})", "%1%2")
            .expect("static Lua pattern is valid");
        out = r.text;
        if r.count == 0 {
            return out;
        }
    }
}

/// Drops tags overridden by a later tag in the same block and duplicate line-wide tags.
pub fn drop_redundant(text: &str) -> String {
    let mut pieces = parse_pieces(text);
    let mut seen_line_wide: BTreeSet<&'static str> = BTreeSet::new();
    for piece in &mut pieces {
        if !piece.block {
            continue;
        }
        let mut drop = vec![false; piece.items.len()];
        let mut pending: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, item) in piece.items.iter().enumerate() {
            let Some(tag) = &item.tag else {
                continue;
            };
            if tag.name == "r" {
                pending.clear();
                continue;
            }
            if let Some(key) = line_wide_key(&tag.name) {
                drop[i] = !seen_line_wide.insert(key);
                continue;
            }
            if !last_wins(family_of(&tag.name)) {
                continue;
            }
            let earlier = pending.entry(canonical(&tag.name).to_owned()).or_default();
            if !is_relative(tag) {
                for &e in earlier.iter() {
                    drop[e] = true;
                }
                earlier.clear();
            }
            earlier.push(i);
        }
        let mut kept = Vec::with_capacity(piece.items.len());
        for (i, item) in piece.items.drain(..).enumerate() {
            if !drop[i] {
                kept.push(item);
            }
        }
        piece.items = kept;
    }
    serialize_pieces(&pieces)
}

/// Byte-for-byte port of `cleantags()` from `cleantags.lua 1.301`.
pub fn clean_tags(input: &str) -> String {
    const KTAG: &str = r"\[kK][fo]?%d+";
    let mut text = input.to_owned();
    let has = |s: &str, pat: &str| {
        lua_pattern::find(s, pat, 0)
            .expect("static Lua pattern is valid")
            .is_some()
    };

    loop {
        let r = lua_pattern::gsub_fn(&text, "{(.-)}{(.-)}", |c| {
            if has(&c[0], KTAG) && has(&c[1], KTAG) {
                Some(format!("{{{}}}\x01{{{}}}", c[0], c[1]))
            } else {
                Some(format!("{{{}{}}}", c[0], c[1]))
            }
        })
        .expect("static Lua pattern is valid");
        text = r.text;
        if r.count == 0 {
            break;
        }
    }
    text.retain(|c| c != '\x01');

    let ktag_front = format!("{{([^{{}}]-)({KTAG})(.-)}}");
    text = lua_pattern::gsub(&text, &ktag_front, "{%2%1%3}")
        .expect("static Lua pattern is valid")
        .text;

    let ktag_group = format!("{{([^{{}}]-)({KTAG})(\\[^kK][^}}]-)({KTAG})(.-)}}");
    loop {
        let r = lua_pattern::gsub(&text, &ktag_group, "{%1%2%4%3%5}")
            .expect("static Lua pattern is valid");
        text = r.text;
        if r.count == 0 {
            break;
        }
    }

    let mut linetags = String::new();
    let take_first = |text: &mut String, linetags: &mut String, pat: &str| {
        if let Some(m) = lua_pattern::find(text, pat, 0).expect("static Lua pattern is valid") {
            *text = lua_pattern::gsub(text, pat, "")
                .expect("static Lua pattern is valid")
                .text;
            linetags.push_str(&m.captures[0]);
        }
    };
    let take_first_of_two = |text: &mut String, linetags: &mut String, pat1: &str, pat2: &str| {
        let m1 = lua_pattern::find(text, pat1, 0).expect("static Lua pattern is valid");
        let m2 = lua_pattern::find(text, pat2, 0).expect("static Lua pattern is valid");
        *text = lua_pattern::gsub(text, pat1, "")
            .expect("static Lua pattern is valid")
            .text;
        *text = lua_pattern::gsub(text, pat2, "")
            .expect("static Lua pattern is valid")
            .text;
        if let Some(ref a) = m1
            && m2.as_ref().is_none_or(|b| a.start < b.start)
        {
            linetags.push_str(&a.captures[0]);
        } else if let Some(b) = m2 {
            linetags.push_str(&b.captures[0]);
        }
    };

    take_first(&mut text, &mut linetags, r"(\an?%d+)");
    take_first(&mut text, &mut linetags, r"(\org%([^,%)]*,[^,%)]*%))");
    take_first_of_two(
        &mut text,
        &mut linetags,
        r"(\move%([^,%)]*,[^,%)]*,[^,%)]*,[^,%)]*%))",
        r"(\pos%([^,%)]*,[^,%)]*%))",
    );
    take_first_of_two(
        &mut text,
        &mut linetags,
        r"(\fade%([^,%)]*,[^,%)]*,[^,%)]*,[^,%)]*,[^,%)]*,[^,%)]*,[^,%)]*%))",
        r"(\fad%([^,%)]*,[^,%)]*%))",
    );
    if !linetags.is_empty() {
        if let Some(rest) = text.strip_prefix('{') {
            text = format!("{{{linetags}{rest}");
        } else {
            text = format!("{{{linetags}}}{text}");
        }
    }

    loop {
        let r = lua_pattern::gsub_fn(
            &text,
            r"({[^}\\]*)([^}%s]*(\\[^%(}\\%s]*))%s*(%([^%s%)}]*)%s+([^}]*)",
            |c| {
                let (a, b, tag, d, e) = (&c[0], &c[1], &c[2], &c[3], &c[4]);
                let d_ends_punct = d
                    .bytes()
                    .last()
                    .is_some_and(|ch| matches!(ch, b',' | b'(' | b'{'));
                let e_starts_punct = e
                    .bytes()
                    .next()
                    .is_some_and(|ch| matches!(ch, b',' | b')' | b'}'));
                if (tag != "\\clip" && tag != "\\iclip") || d_ends_punct || e_starts_punct {
                    Some(format!("{a}{b}{d}{e}"))
                } else {
                    Some(format!("{a}{b}{d}\x02{e}"))
                }
            },
        )
        .expect("static Lua pattern is valid");
        text = r.text;
        if r.count == 0 {
            break;
        }
    }
    text = text.replace('\x02', " ");

    lua_pattern::gsub(&text, "{%s*}", "")
        .expect("static Lua pattern is valid")
        .text
}

/// Runs tag removal followed by enabled cleanup passes in [`CleanupOptions`] field order.
pub fn apply(text: &str, options: TagCleanupOptions) -> String {
    let mut out = remove_tags(text, options.families, options.scope);
    let c = options.cleanup;
    if c.remove_comments {
        out = remove_comments(&out);
    }
    if c.merge_blocks {
        out = merge_blocks(&out);
    }
    if c.drop_redundant {
        out = drop_redundant(&out);
    }
    if c.clean_tags {
        out = clean_tags(&out);
    }
    out
}
