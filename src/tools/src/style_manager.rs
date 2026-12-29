use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument, atomic_write};
use hikari_settings::{project_path_of, resolve_in_project, write_in_project};
use hikari_subtitle::{
    LineId, SectionKind, SharedLine, StyleSlot, StyleValues, SubtitleFormat, decode_style,
    decode_styles, style_raw_fields,
};

use crate::srv3_options::{Srv3StyleOptions, set_srv3_style_options, srv3_style_options};

pub type StyleList = Vec<StyleValues>;

/// Storage tier for shared user/project style catalogues.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tier {
    Project,
    Mine,
}

impl Tier {
    pub const fn other(self) -> Self {
        match self {
            Self::Project => Self::Mine,
            Self::Mine => Self::Project,
        }
    }
}

/// Catalogue row in a tiered list (`hidden` marks a `Mine` item shadowed by a `Project` item of the same name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TieredName {
    pub name: Vec<u8>,
    pub tier: Tier,
    pub hidden: bool,
}

/// How to resolve a style or catalogue name clash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClashAction {
    Replace,
    Rename,
    #[default]
    Skip,
}

/// User choice for a single style or catalogue name clash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClashChoice {
    pub action: ClashAction,
    pub new_name: Vec<u8>,
}

pub mod style_field {
    pub const FONT_NAME: u32 = 1 << 0;
    pub const FONT_SIZE: u32 = 1 << 1;
    pub const BOLD: u32 = 1 << 2;
    pub const ITALIC: u32 = 1 << 3;
    pub const UNDERLINE: u32 = 1 << 4;
    pub const STRIKE_OUT: u32 = 1 << 5;
    pub const PRIMARY: u32 = 1 << 6;
    pub const SECONDARY: u32 = 1 << 7;
    pub const OUTLINE: u32 = 1 << 8;
    pub const SHADOW: u32 = 1 << 9;
    pub const OUTLINE_WIDTH: u32 = 1 << 10;
    pub const SHADOW_WIDTH: u32 = 1 << 11;
    pub const SCALE_X: u32 = 1 << 12;
    pub const SCALE_Y: u32 = 1 << 13;
    pub const ANGLE: u32 = 1 << 14;
    pub const SPACING: u32 = 1 << 15;
    pub const BORDER_STYLE: u32 = 1 << 16;
    pub const ALIGNMENT: u32 = 1 << 17;
    pub const MARGIN_LEFT: u32 = 1 << 18;
    pub const MARGIN_RIGHT: u32 = 1 << 19;
    pub const MARGIN_VERTICAL: u32 = 1 << 20;
    pub const ENCODING: u32 = 1 << 21;
}

/// Interactive replacement prompt response used by [`transfer_styles`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replace {
    Yes,
    YesToAll,
    No,
    Cancel,
}

pub type ClashKey = (Vec<u8>, usize);
pub type ClashChoices = BTreeMap<ClashKey, ClashChoice>;

/// Direction for [`move_styles`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleMove {
    ToStart,
    Up,
    Down,
    ToEnd,
}

/// Committed edit from the Style Editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleEdit {
    pub row: Option<usize>,
    pub style: StyleValues,
    pub old_name: Vec<u8>,
    pub selected: Vec<usize>,
    pub fields: u32,
}

/// Summary of [`clean_document_styles`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanResult {
    pub used: Vec<Vec<u8>>,
    pub deleted: Vec<Vec<u8>>,
}

/// Read-only style catalogue shipped by an enabled plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCatalog {
    pub name: Vec<u8>,
    pub file: PathBuf,
}

/// Maximum number of Cloud styles per HikariSub account.
pub const CLOUD_STYLE_LIMIT: usize = 100;

/// Metadata and style values for one entry in the signed-in account's Cloud tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudStyleSlot {
    pub id: String,
    pub etag: String,
    pub updated_at: u64,
    pub style: StyleValues,
    pub fonts: Vec<String>,
}

fn first_named(styles: &[StyleValues], name: &[u8]) -> Option<usize> {
    styles.iter().position(|s| s.name == name)
}

fn last_named(styles: &[StyleValues], name: &[u8]) -> Option<usize> {
    styles.iter().rposition(|s| s.name == name)
}

fn numbered_name(base: &[u8], n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(base.len() + 8);
    out.extend_from_slice(base);
    out.extend_from_slice(b" (");
    out.extend_from_slice(n.to_string().as_bytes());
    out.push(b')');
    out
}

/// Returns the `style_field` bitmask of every property that differs between `a` and `b`.
pub fn compare_styles(a: &StyleValues, b: &StyleValues) -> u32 {
    let mut r = 0u32;
    let mut bit = |differs: bool, flag: u32| {
        if differs {
            r |= flag;
        }
    };
    bit(a.fontname != b.fontname, style_field::FONT_NAME);
    bit(a.fontsize != b.fontsize, style_field::FONT_SIZE);
    bit(a.bold != b.bold, style_field::BOLD);
    bit(a.italic != b.italic, style_field::ITALIC);
    bit(a.underline != b.underline, style_field::UNDERLINE);
    bit(a.strike_out != b.strike_out, style_field::STRIKE_OUT);
    bit(a.primary != b.primary, style_field::PRIMARY);
    bit(a.secondary != b.secondary, style_field::SECONDARY);
    bit(a.outline != b.outline, style_field::OUTLINE);
    bit(a.back != b.back, style_field::SHADOW);
    bit(
        a.outline_width != b.outline_width,
        style_field::OUTLINE_WIDTH,
    );
    bit(a.shadow != b.shadow, style_field::SHADOW_WIDTH);
    bit(a.scale_x != b.scale_x, style_field::SCALE_X);
    bit(a.scale_y != b.scale_y, style_field::SCALE_Y);
    bit(a.angle != b.angle, style_field::ANGLE);
    bit(a.spacing != b.spacing, style_field::SPACING);
    bit(a.border_style != b.border_style, style_field::BORDER_STYLE);
    bit(a.alignment != b.alignment, style_field::ALIGNMENT);
    bit(a.margin_left != b.margin_left, style_field::MARGIN_LEFT);
    bit(a.margin_right != b.margin_right, style_field::MARGIN_RIGHT);
    bit(
        a.margin_vertical != b.margin_vertical,
        style_field::MARGIN_VERTICAL,
    );
    bit(a.encoding != b.encoding, style_field::ENCODING);
    r
}

/// The [`style_field`] bits in which the styles at `rows` differ from the first of them.
pub fn differing_fields(styles: &[StyleValues], rows: &[usize]) -> u32 {
    let mut chosen = rows.iter().filter_map(|&row| styles.get(row));
    let Some(first) = chosen.next() else {
        return 0;
    };
    chosen.fold(0, |fields, style| fields | compare_styles(first, style))
}

/// Copies the `fields` bitmask properties from `changed` onto `target`.
pub fn copy_style_changes(
    mut target: StyleValues,
    changed: &StyleValues,
    fields: u32,
) -> StyleValues {
    if fields & style_field::FONT_NAME != 0 {
        target.fontname = changed.fontname.clone();
    }
    if fields & style_field::FONT_SIZE != 0 {
        target.fontsize = changed.fontsize.clone();
    }
    if fields & style_field::BOLD != 0 {
        target.bold = changed.bold;
    }
    if fields & style_field::ITALIC != 0 {
        target.italic = changed.italic;
    }
    if fields & style_field::UNDERLINE != 0 {
        target.underline = changed.underline;
    }
    if fields & style_field::STRIKE_OUT != 0 {
        target.strike_out = changed.strike_out;
    }
    if fields & style_field::PRIMARY != 0 {
        target.primary = changed.primary;
    }
    if fields & style_field::SECONDARY != 0 {
        target.secondary = changed.secondary;
    }
    if fields & style_field::OUTLINE != 0 {
        target.outline = changed.outline;
    }
    if fields & style_field::SHADOW != 0 {
        target.back = changed.back;
    }
    if fields & style_field::OUTLINE_WIDTH != 0 {
        target.outline_width = changed.outline_width.clone();
    }
    if fields & style_field::SHADOW_WIDTH != 0 {
        target.shadow = changed.shadow.clone();
    }
    if fields & style_field::SCALE_X != 0 {
        target.scale_x = changed.scale_x.clone();
    }
    if fields & style_field::SCALE_Y != 0 {
        target.scale_y = changed.scale_y.clone();
    }
    if fields & style_field::ANGLE != 0 {
        target.angle = changed.angle.clone();
    }
    if fields & style_field::SPACING != 0 {
        target.spacing = changed.spacing.clone();
    }
    if fields & style_field::BORDER_STYLE != 0 {
        target.border_style = changed.border_style;
    }
    if fields & style_field::ALIGNMENT != 0 {
        target.alignment = changed.alignment.clone();
    }
    if fields & style_field::MARGIN_LEFT != 0 {
        target.margin_left = changed.margin_left.clone();
    }
    if fields & style_field::MARGIN_RIGHT != 0 {
        target.margin_right = changed.margin_right.clone();
    }
    if fields & style_field::MARGIN_VERTICAL != 0 {
        target.margin_vertical = changed.margin_vertical.clone();
    }
    if fields & style_field::ENCODING != 0 {
        target.encoding = changed.encoding.clone();
    }
    target
}

/// Creates HikariSub's default style with the given `name`.
pub fn default_style(name: Vec<u8>) -> StyleValues {
    let mut s = decode_style(
        b"Style: Default,Noto Sans,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1",
        false,
    );
    s.name = name;
    s
}

/// First unused name in `base`, `base1`, `base2`, ...
pub fn new_style_name(styles: &[StyleValues], base: &[u8]) -> Vec<u8> {
    for count in 0usize.. {
        let name = if count == 0 {
            base.to_vec()
        } else {
            let mut out = base.to_vec();
            out.extend_from_slice(count.to_string().as_bytes());
            out
        };
        if first_named(styles, &name).is_none() {
            return name;
        }
    }
    unreachable!()
}

/// Transfers `styles` into `into`, asking `ask` on name clashes; returns rows added or replaced.
pub fn transfer_styles(
    into: &mut StyleList,
    styles: &[StyleValues],
    mut ask: impl FnMut(&[u8]) -> Replace,
    cancel_stops: bool,
) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut prompt: Option<Replace> = None;
    for style in styles {
        let Some(found) = first_named(into, &style.name) else {
            into.push(style.clone());
            rows.push(into.len() - 1);
            continue;
        };
        if prompt != Some(Replace::YesToAll) && (cancel_stops || prompt != Some(Replace::Cancel)) {
            let answer = ask(&style.name);
            prompt = Some(answer);
            if answer == Replace::Cancel && cancel_stops {
                break;
            }
        }
        if matches!(prompt, Some(Replace::Yes | Replace::YesToAll)) {
            into[found] = style.clone();
            rows.push(found);
        }
    }
    rows
}

/// Set of style names in `styles`.
pub fn names_of(styles: &[StyleValues]) -> HashSet<Vec<u8>> {
    let mut out = HashSet::with_capacity(styles.len());
    for s in styles {
        out.insert(s.name.clone());
    }
    out
}

/// First unused `<name> (2)`, `<name> (3)`, ... absent from `names`.
pub fn free_style_name_in(names: &HashSet<Vec<u8>>, name: &[u8]) -> Vec<u8> {
    for count in 2usize.. {
        let candidate = numbered_name(name, count);
        if !names.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// First unused `<name> (2)`, `<name> (3)`, ... absent from `styles`.
pub fn free_style_name(styles: &[StyleValues], name: &[u8]) -> Vec<u8> {
    free_style_name_in(&names_of(styles), name)
}

/// Counts how many brand-new styles [`transfer_styles_with_choices`] will append (excluding replacements and skips).
pub fn count_new_styles_for_transfer(
    into: &[StyleValues],
    styles: &[StyleValues],
    choices: &ClashChoices,
) -> usize {
    let mut present: HashSet<&[u8]> = into.iter().map(|s| s.name.as_slice()).collect();
    let mut seen: HashMap<&[u8], usize> = HashMap::new();
    let mut added = 0usize;
    for style in styles {
        let entry = seen.entry(style.name.as_slice()).or_insert(0);
        let occurrence = *entry;
        *entry += 1;
        if !present.contains(style.name.as_slice()) {
            present.insert(style.name.as_slice());
            added += 1;
            continue;
        }
        if matches!(
            choices
                .get(&(style.name.clone(), occurrence))
                .map(|c| c.action),
            Some(ClashAction::Rename)
        ) {
            added += 1;
        }
    }
    added
}

/// Transfers `styles` into `into` following explicit per-occurrence `choices`; returns rows added or replaced.
pub fn transfer_styles_with_choices(
    into: &mut StyleList,
    styles: &[StyleValues],
    choices: &ClashChoices,
) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut first: HashMap<Vec<u8>, usize> = HashMap::with_capacity(into.len());
    for i in (0..into.len()).rev() {
        first.insert(into[i].name.clone(), i);
    }
    let mut taken = names_of(into);
    for style in styles {
        taken.insert(style.name.clone());
    }
    let mut next: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut seen: HashMap<Vec<u8>, usize> = HashMap::new();

    for style in styles {
        let occurrence = {
            let entry = seen.entry(style.name.clone()).or_insert(0);
            let occ = *entry;
            *entry += 1;
            occ
        };
        let Some(&found) = first.get(&style.name) else {
            first.entry(style.name.clone()).or_insert(into.len());
            taken.insert(style.name.clone());
            into.push(style.clone());
            rows.push(into.len() - 1);
            continue;
        };
        let Some(choice) = choices.get(&(style.name.clone(), occurrence)) else {
            continue;
        };
        match choice.action {
            ClashAction::Skip => {}
            ClashAction::Replace => {
                into[found] = style.clone();
                rows.push(found);
            }
            ClashAction::Rename => {
                let mut renamed = style.clone();
                let wanted = &choice.new_name;
                if taken.contains(wanted) {
                    let count = next.entry(wanted.clone()).or_insert(2);
                    loop {
                        let candidate = numbered_name(wanted, *count);
                        if !taken.contains(&candidate) {
                            renamed.name = candidate;
                            break;
                        }
                        *count += 1;
                    }
                } else {
                    renamed.name = wanted.clone();
                }
                first.entry(renamed.name.clone()).or_insert(into.len());
                taken.insert(renamed.name.clone());
                into.push(renamed);
                rows.push(into.len() - 1);
            }
        }
    }
    rows
}

/// Moves ascending `rows` together in `styles` according to `direction`, returning their new indices.
pub fn move_styles(styles: &mut StyleList, rows: Vec<usize>, direction: StyleMove) -> Vec<usize> {
    move_rows(styles, rows, direction)
}

fn move_rows<T>(items: &mut Vec<T>, mut rows: Vec<usize>, direction: StyleMove) -> Vec<usize> {
    let size = items.len() as isize;
    if rows.is_empty() || size == 0 {
        return rows;
    }
    let step = match direction {
        StyleMove::ToStart => -size,
        StyleMove::Up => -1,
        StyleMove::Down => 1,
        StyleMove::ToEnd => size,
    };
    let up = matches!(direction, StyleMove::ToStart | StyleMove::Up);
    let from = rows.clone();
    let mut last_up = 0isize;
    let mut last_down = size - 1;
    let count = rows.len();
    for k in 0..count {
        let i = if up { k } else { count - 1 - k };
        let mut to = from[i] as isize + step;
        if up && to < last_up {
            to = last_up;
        } else if !up && to > last_down {
            to = last_down;
        }
        rows[i] = to as usize;
        if up {
            last_up += 1;
        } else {
            last_down -= 1;
        }
    }
    let mut moved = vec![false; items.len()];
    let mut placed = vec![false; items.len()];
    let mut source: Vec<Option<T>> = items.drain(..).map(Some).collect();
    let mut out: Vec<Option<T>> = source.iter().map(|_| None).collect();
    for k in 0..rows.len() {
        out[rows[k]] = source[from[k]].take();
        moved[from[k]] = true;
        placed[rows[k]] = true;
    }
    let mut next = 0usize;
    for r in 0..source.len() {
        if moved[r] {
            continue;
        }
        while placed[next] {
            next += 1;
        }
        out[next] = source[r].take();
        next += 1;
    }
    *items = out.into_iter().map(|s| s.expect("moved style")).collect();
    rows
}

/// Moves `rows` of the document's styles as [`move_styles`] does, in one undo step.
pub fn move_document_styles(
    session: &mut DocumentSession,
    rows: Vec<usize>,
    direction: StyleMove,
) -> Result<Vec<usize>, CommandRefusal> {
    let styles = document_styles(session).ok_or(CommandRefusal::Invalid)?;
    let mut order: Vec<usize> = (0..styles.len()).collect();
    let rows = move_rows(&mut order, rows, direction);
    reorder_document_styles(session, &styles, &order)?;
    Ok(rows)
}

/// Sorts the document's styles as [`sort_styles`] does, in one undo step.
pub fn sort_document_styles(
    session: &mut DocumentSession,
    compare: Option<NameCompare<'_>>,
) -> Result<Vec<usize>, CommandRefusal> {
    let styles = document_styles(session).ok_or(CommandRefusal::Invalid)?;
    let order = sort_styles(&mut styles.clone(), compare);
    reorder_document_styles(session, &styles, &order)?;
    Ok(order)
}

fn reorder_document_styles(
    session: &mut DocumentSession,
    styles: &[StyleValues],
    order: &[usize],
) -> Result<(), CommandRefusal> {
    let reordered: StyleList = order.iter().map(|&row| styles[row].clone()).collect();
    let origin: Vec<Option<usize>> = order.iter().copied().map(Some).collect();
    set_document_styles(session, &reordered, &origin, None, None)
}

pub type NameCompare<'a> = &'a dyn Fn(&[u8], &[u8]) -> std::cmp::Ordering;

/// Stable-sorts `styles` by name using `compare` (or byte order if `None`), returning the earlier
/// row of each style.
pub fn sort_styles(styles: &mut StyleList, compare: Option<NameCompare<'_>>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..styles.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&styles[a].name, &styles[b].name);
        compare.map_or_else(|| a.cmp(b), |compare| compare(a, b))
    });
    *styles = order.iter().map(|&row| styles[row].clone()).collect();
    order
}

/// Commits a new or edited style (with optional multi-edit across `selected`), refusing taken names.
pub fn commit_style(styles: &mut StyleList, edit: &StyleEdit) -> Result<usize, Vec<u8>> {
    let mut dummy = edit.row.is_none_or(|r| r >= styles.len());
    let found = last_named(styles, &edit.style.name);
    if (found.is_some() && dummy) || (found.is_some() && edit.old_name != edit.style.name && !dummy)
    {
        return Err(edit.style.name.clone());
    }
    let row = if let Some(r) = edit.row
        && !dummy
        && styles[r].name == edit.old_name
    {
        Some(r)
    } else if found.is_some() {
        found
    } else if !dummy {
        first_named(styles, &edit.old_name)
    } else {
        None
    };
    if row.is_none() {
        dummy = true;
    }
    if edit.fields != 0 {
        for &r in &edit.selected {
            if row == Some(r) {
                continue;
            }
            if r >= styles.len() {
                break;
            }
            styles[r] = copy_style_changes(styles[r].clone(), &edit.style, edit.fields);
        }
    }
    if dummy {
        styles.push(edit.style.clone());
        return Ok(styles.len() - 1);
    }
    let idx = row.expect("resolved row");
    styles[idx] = edit.style.clone();
    Ok(idx)
}

/// Decodes ASS styles from `session`, returning `None` for non-ASS or SSA-only documents without `[V4+ Styles]`.
pub fn document_styles(session: &DocumentSession) -> Option<StyleList> {
    let d = session.document();
    if !matches!(
        d.parts().format,
        SubtitleFormat::Ass | SubtitleFormat::PlainText
    ) {
        return None;
    }
    let mut has_styles = false;
    for section in d.parts().sections.iter() {
        if section.kind == SectionKind::SsaStyles {
            return None;
        }
        has_styles |= section.kind == SectionKind::Styles;
    }
    if !has_styles {
        return None;
    }
    Some(decode_styles(d))
}

fn followed_srv3_options(
    options: &[Srv3StyleOptions],
    before: &[StyleValues],
    after: &[StyleValues],
    origin: &[Option<usize>],
    copy: Option<&(Vec<u8>, Vec<u8>)>,
) -> Vec<Srv3StyleOptions> {
    let entry_for = |style: &[u8]| options.iter().find(|o| o.style == style);
    let mut out = Vec::new();
    for (i, style) in after.iter().enumerate() {
        let from = if let Some(orig) = origin[i]
            && orig < before.len()
            && first_named(before, &before[orig].name) == Some(orig)
        {
            entry_for(&before[orig].name)
        } else if origin[i].is_none()
            && let Some((src, dst)) = copy
            && dst == &style.name
        {
            entry_for(src)
        } else {
            None
        };
        if let Some(mut entry) = from.cloned() {
            entry.style = style.name.clone();
            out.push(entry);
        }
    }
    for o in options {
        if first_named(before, &o.style).is_none() {
            out.push(o.clone());
        }
    }
    out
}

/// Replaces document styles in one undo step, preserving untouched raw bytes and updating renamed lines and SRV3 style options.
pub fn set_document_styles(
    session: &mut DocumentSession,
    styles: &[StyleValues],
    origin: &[Option<usize>],
    rename: Option<(Vec<u8>, Vec<u8>)>,
    copy: Option<(Vec<u8>, Vec<u8>)>,
) -> Result<(), CommandRefusal> {
    let Some(current) = document_styles(session) else {
        return Err(CommandRefusal::Invalid);
    };
    if origin.len() != styles.len() {
        return Err(CommandRefusal::Invalid);
    }
    let mut slots = Vec::with_capacity(styles.len());
    let mut changed = styles.len() != current.len();
    for (i, style) in styles.iter().enumerate() {
        let orig = origin[i];
        let needs_fields = match orig {
            Some(idx) if idx < current.len() => {
                compare_styles(&current[idx], style) != 0 || current[idx].name != style.name
            }
            _ => true,
        };
        let fields = needs_fields.then(|| style_raw_fields(style));
        changed |= orig != Some(i) || fields.is_some();
        slots.push(StyleSlot { from: orig, fields });
    }
    let mut touches: BTreeSet<LineId> = BTreeSet::new();
    if let Some((ref old_name, _)) = rename {
        for line in session.document().lines() {
            if &line.style == old_name {
                touches.insert(line.id);
            }
        }
    }
    if !changed && touches.is_empty() {
        return Ok(());
    }
    let srv3_before = srv3_style_options(session.document());
    let srv3_after = followed_srv3_options(&srv3_before, &current, styles, origin, copy.as_ref());
    let update_srv3 = srv3_after != srv3_before;
    let expected_revision = session.revision();
    let touch_ids: Vec<LineId> = touches.iter().copied().collect();
    session.run(Command {
        name: b"Style editing".to_vec(),
        expected_revision,
        touches,
        keep_groups: false,
        apply: move |d: &mut SubtitleDocument| {
            if !d.rearrange_styles(&slots) {
                return false;
            }
            if update_srv3 && !set_srv3_style_options(d, &srv3_after) {
                return false;
            }
            if let Some((_, ref new_name)) = rename {
                for &id in &touch_ids {
                    let Some(line) = d.line(id) else {
                        return false;
                    };
                    let mut next = (**line).clone();
                    next.style = new_name.as_slice().into();
                    next.edited = true;
                    d.replace_line(SharedLine::new(next));
                }
            }
            true
        },
    })?;
    Ok(())
}

/// Removes styles unused by any line, always keeping the `TLMode Style`.
pub fn clean_document_styles(session: &mut DocumentSession) -> Result<CleanResult, CommandRefusal> {
    let Some(styles) = document_styles(session) else {
        return Err(CommandRefusal::Invalid);
    };
    let used_set: HashSet<Vec<u8>> = session
        .document()
        .lines()
        .map(|l| l.style.to_vec())
        .collect();
    let tl_style = session
        .document()
        .script_info(b"TLMode Style")
        .map(Vec::from)
        .unwrap_or_default();
    let mut result = CleanResult::default();
    let mut kept = Vec::new();
    let mut origin = Vec::new();
    for (i, style) in styles.into_iter().enumerate() {
        if used_set.contains(&style.name) || style.name == tl_style {
            result.used.push(style.name.clone());
            kept.push(style);
            origin.push(Some(i));
        } else {
            result.deleted.push(style.name);
        }
    }
    if !result.deleted.is_empty() {
        set_document_styles(session, &kept, &origin, None, None)?;
    }
    Ok(result)
}

/// A style whose name the destination already has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleClash {
    pub name: Vec<u8>,
    /// Which of several copied styles of the same name this is.
    pub occurrence: usize,
    /// The `style_field` bits that differ; 0 when both styles are the same.
    pub fields: u32,
    pub suggestion: Vec<u8>,
}

/// The styles of `styles` that clash with `into`, or with an earlier one of `styles`.
pub fn style_clashes(into: &[StyleValues], styles: &[StyleValues]) -> Vec<StyleClash> {
    let mut first: HashMap<&[u8], &StyleValues> = HashMap::new();
    for style in into {
        first.entry(&style.name).or_insert(style);
    }
    let mut taken = names_of(into);
    taken.extend(styles.iter().map(|style| style.name.clone()));
    let mut seen: HashMap<&[u8], usize> = HashMap::new();
    let mut out = Vec::new();
    for style in styles {
        let count = seen.entry(&style.name).or_default();
        let occurrence = *count;
        *count += 1;
        let Some(there) = first.get(style.name.as_slice()) else {
            first.insert(&style.name, style);
            continue;
        };
        let suggestion = free_style_name_in(&taken, &style.name);
        taken.insert(suggestion.clone());
        out.push(StyleClash {
            name: style.name.clone(),
            occurrence,
            fields: compare_styles(there, style),
            suggestion,
        });
    }
    out
}

/// The styles between the first `Style:` line and `[Events]` of an ASS file's bytes.
pub fn styles_in_file(bytes: &[u8]) -> StyleList {
    let start = memchr::memmem::find(bytes, b"\nStyle: ");
    let end = memchr::memmem::find(bytes, b"[Events]");
    match (start, end) {
        (Some(start), Some(end)) if start < end => read_catalog(&bytes[start..end]),
        _ => StyleList::new(),
    }
}

/// Reads a `.sty` catalogue file (optional UTF-8 BOM, `Style: ` lines).
pub fn read_catalog(mut bytes: &[u8]) -> StyleList {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        bytes = rest;
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let j = bytes[i..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |off| i + off);
        let mut line = &bytes[i..j];
        i = j + 1;
        if !line.starts_with(b"Style: ") {
            continue;
        }
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        out.push(decode_style(line, false));
    }
    out
}

/// Encodes `styles` as a `.sty` catalogue (UTF-8 BOM and CRLF line endings).
pub fn write_catalog(styles: &[StyleValues]) -> Vec<u8> {
    let mut out = Vec::from(&b"\xEF\xBB\xBF"[..]);
    for style in styles {
        let fields = style_raw_fields(style);
        out.extend_from_slice(b"Style: ");
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            out.extend_from_slice(field);
        }
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Combines `project` and `mine` names in tier order, marking shadowed `mine` names as hidden.
pub fn hide_by_name(project: &[Vec<u8>], mine: &[Vec<u8>]) -> Vec<TieredName> {
    let mut out = Vec::with_capacity(project.len() + mine.len());
    for name in project {
        out.push(TieredName {
            name: name.clone(),
            tier: Tier::Project,
            hidden: false,
        });
    }
    for name in mine {
        let hidden = project.iter().any(|p| p == name);
        out.push(TieredName {
            name: name.clone(),
            tier: Tier::Mine,
            hidden,
        });
    }
    out
}

/// Resolves the target name when copying into a tier with `taken` names under `choice`.
pub fn landing_name(taken: &[Vec<u8>], name: &[u8], choice: &ClashChoice) -> Option<Vec<u8>> {
    let is_taken = |candidate: &[u8]| taken.iter().any(|t| t.as_slice() == candidate);
    if !is_taken(name) {
        return Some(name.to_vec());
    }
    match choice.action {
        ClashAction::Replace => Some(name.to_vec()),
        ClashAction::Skip => None,
        ClashAction::Rename => {
            let base = if choice.new_name.is_empty() {
                name
            } else {
                choice.new_name.as_slice()
            };
            if !is_taken(base) {
                return Some(base.to_vec());
            }
            for n in 2usize.. {
                let candidate = numbered_name(base, n);
                if !is_taken(&candidate) {
                    return Some(candidate);
                }
            }
            unreachable!()
        }
    }
}

fn scan_catalogs(dir: &Path) -> Vec<Vec<u8>> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("sty")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            names.push(stem.as_bytes().to_vec());
        }
    }
    names.sort();
    names
}

fn read_catalog_file(path: &Path) -> std::io::Result<StyleList> {
    fs::read(path).map(|bytes| read_catalog(&bytes))
}

fn write_own_file(path: &Path, bytes: &[u8]) -> bool {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    atomic_write(&target, bytes, None).is_ok()
}

fn listed(names: &[Vec<u8>], name: &[u8]) -> bool {
    names.iter().any(|n| n.as_slice() == name)
}

fn is_safe_catalog_name(name: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(name) else {
        return false;
    };
    if s.is_empty() || s == "." || s == ".." || s.bytes().any(|b| matches!(b, b'/' | b'\\' | 0)) {
        return false;
    }
    let mut comps = Path::new(s).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

/// Manages Mine, Project, Cloud, and read-only Plugin style catalogues.
pub struct StyleCatalogs {
    dir: PathBuf,
    project_root: PathBuf,
    project_dir: PathBuf,
    names: Vec<Vec<u8>>,
    project_names: Vec<Vec<u8>>,
    current: Vec<u8>,
    current_tier: Tier,
    styles: StyleList,
    changed: bool,
    unreadable: bool,
    plugin_catalogs: Vec<PluginCatalog>,
    from_plugin: bool,
    cloud_enabled: bool,
    cloud_offline: bool,
    cloud_limit: usize,
    cloud_styles: Vec<CloudStyleSlot>,
    in_cloud: bool,
}

impl StyleCatalogs {
    pub fn new(directory: PathBuf) -> Self {
        let _ = fs::create_dir_all(&directory);
        let mut names = scan_catalogs(&directory);
        if names.is_empty() {
            let default_bytes = b"\xEF\xBB\xBFStyle: Default,Garamond,30,&H00FFFFFF,&H000000FF,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,0,2,2,2,10,10,10,1";
            let default_file = directory.join("Default.sty");
            if matches!(default_file.try_exists(), Ok(false)) {
                write_own_file(&default_file, default_bytes);
            }
            names.push(b"Default".to_vec());
        }
        let mut catalogs = Self {
            dir: directory,
            project_root: PathBuf::new(),
            project_dir: PathBuf::new(),
            names,
            project_names: Vec::new(),
            current: Vec::new(),
            current_tier: Tier::Mine,
            styles: Vec::new(),
            changed: false,
            unreadable: false,
            plugin_catalogs: Vec::new(),
            from_plugin: false,
            cloud_enabled: false,
            cloud_offline: false,
            cloud_limit: CLOUD_STYLE_LIMIT,
            cloud_styles: Vec::new(),
            in_cloud: false,
        };
        catalogs.load_default();
        catalogs
    }

    /// Lists the catalogues of the project at `root`, or only the user's own for an empty path.
    /// The user's catalogue stays shown when it couldn't be saved.
    pub fn set_project_root(&mut self, root: PathBuf) {
        let saved = self.save();
        self.project_dir = project_path_of("styleCatalogs", &root).unwrap_or_default();
        self.project_root = root;
        self.project_names = if self.has_project() {
            scan_catalogs(&self.project_dir)
        } else {
            Vec::new()
        };
        if self.in_cloud || (!saved && self.current_tier == Tier::Mine && !self.read_only()) {
            return;
        }
        let name = self.current.clone();
        if listed(&self.project_names, &name) || listed(&self.names, &name) {
            let tier = self.resolve(&name);
            self.load(&name, tier);
        } else {
            self.load_default();
        }
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn has_project(&self) -> bool {
        !self.project_dir.as_os_str().is_empty()
    }

    /// Whether the shown catalogue has changes that aren't in its file.
    pub const fn unsaved(&self) -> bool {
        self.changed
    }

    pub fn directory(&self, tier: Tier) -> &Path {
        match tier {
            Tier::Project => &self.project_dir,
            Tier::Mine => &self.dir,
        }
    }

    pub fn names_in_tier(&self, tier: Tier) -> &[Vec<u8>] {
        match tier {
            Tier::Project => &self.project_names,
            Tier::Mine => &self.names,
        }
    }

    pub fn names(&self) -> Vec<Vec<u8>> {
        let mut out = self.names.clone();
        for name in &self.project_names {
            if !listed(&out, name) {
                out.push(name.clone());
            }
        }
        out
    }

    pub fn rows(&self) -> Vec<TieredName> {
        hide_by_name(&self.project_names, &self.names)
    }

    pub fn current(&self) -> &[u8] {
        &self.current
    }

    pub const fn current_tier(&self) -> Tier {
        self.current_tier
    }

    pub const fn from_plugin(&self) -> bool {
        self.from_plugin
    }

    pub const fn in_cloud(&self) -> bool {
        self.in_cloud
    }

    pub const fn cloud_enabled(&self) -> bool {
        self.cloud_enabled
    }

    pub const fn cloud_offline(&self) -> bool {
        self.cloud_offline
    }

    pub const fn cloud_limit(&self) -> usize {
        self.cloud_limit
    }

    pub fn cloud_count(&self) -> usize {
        self.cloud_styles.len()
    }

    pub fn cloud_at_limit(&self) -> bool {
        self.cloud_styles.len() >= self.cloud_limit
    }

    pub fn cloud_remaining(&self) -> usize {
        self.cloud_limit.saturating_sub(self.cloud_styles.len())
    }

    pub fn cloud_slots(&self) -> &[CloudStyleSlot] {
        &self.cloud_styles
    }

    pub fn cloud_slot(&self, row: usize) -> Option<&CloudStyleSlot> {
        self.cloud_styles.get(row)
    }

    /// Replaces the Cloud tier availability, offline flag, quota limit, and cached style entries.
    pub fn set_cloud_state(
        &mut self,
        enabled: bool,
        offline: bool,
        limit: usize,
        slots: Vec<CloudStyleSlot>,
    ) {
        self.cloud_enabled = enabled;
        self.cloud_offline = offline;
        self.cloud_limit = if limit == 0 { CLOUD_STYLE_LIMIT } else { limit };
        self.cloud_styles = slots;
        if self.in_cloud {
            if !enabled {
                self.in_cloud = false;
                self.load_default();
            } else {
                self.styles = self.cloud_styles.iter().map(|s| s.style.clone()).collect();
                self.changed = false;
            }
        }
    }

    /// Selects the Cloud tier when signed in, saving any pending local catalogue changes first.
    pub fn choose_cloud(&mut self) -> bool {
        if !self.cloud_enabled || !self.save() {
            return false;
        }
        if self.from_plugin {
            self.from_plugin = false;
            self.current = b"Default".to_vec();
            self.current_tier = Tier::Mine;
        }
        self.in_cloud = true;
        self.styles = self.cloud_styles.iter().map(|s| s.style.clone()).collect();
        self.changed = false;
        true
    }

    pub const fn unreadable(&self) -> bool {
        self.unreadable && !self.in_cloud
    }

    pub fn read_only(&self) -> bool {
        if self.in_cloud {
            return self.cloud_offline;
        }
        self.from_plugin
            || self.unreadable
            || (self.current_tier == Tier::Mine && listed(&self.project_names, &self.current))
    }

    pub fn styles(&self) -> &StyleList {
        &self.styles
    }

    pub fn styles_mut(&mut self) -> &mut StyleList {
        &mut self.styles
    }

    pub fn mark_changed(&mut self) {
        self.changed = true;
    }

    pub fn plugin_catalogs(&self) -> &[PluginCatalog] {
        &self.plugin_catalogs
    }

    pub fn set_plugin_catalogs(&mut self, catalogs: Vec<PluginCatalog>) {
        let old = std::mem::replace(&mut self.plugin_catalogs, catalogs);
        if !self.from_plugin {
            return;
        }
        let shown = old.into_iter().find(|c| c.name == self.current);
        let known = &self.plugin_catalogs;
        if let Some(shown) = shown.and_then(|old| known.iter().find(|c| c.file == old.file)) {
            self.current.clone_from(&shown.name);
            self.styles = read_catalog_file(&shown.file).unwrap_or_default();
        } else {
            self.load_default();
        }
    }

    pub fn choose_plugin(&mut self, name: &[u8]) -> bool {
        let Some(chosen) = self
            .plugin_catalogs
            .iter()
            .find(|c| c.name.as_slice() == name)
            .cloned()
        else {
            return false;
        };
        if !self.save() {
            return false;
        }
        self.current = chosen.name;
        self.from_plugin = true;
        self.in_cloud = false;
        self.styles = read_catalog_file(&chosen.file).unwrap_or_default();
        self.changed = false;
        self.unreadable = false;
        true
    }

    pub fn copy_plugin_to_mine(&mut self) -> Option<Vec<u8>> {
        if !self.from_plugin {
            return None;
        }
        let landed = landing_name(
            &self.names(),
            &self.current,
            &ClashChoice {
                action: ClashAction::Rename,
                new_name: Vec::new(),
            },
        )?;
        if !is_safe_catalog_name(&landed) {
            return None;
        }
        if !self.write(&landed, Tier::Mine, &self.styles) {
            return None;
        }
        if !listed(&self.names, &landed) {
            let pos = self.names.partition_point(|n| n <= &landed);
            self.names.insert(pos, landed.clone());
        }
        self.load(&landed, Tier::Mine);
        Some(landed)
    }

    pub fn choose(&mut self, name: &[u8]) -> bool {
        let tier = self.resolve(name);
        self.choose_in(name, tier)
    }

    pub fn choose_in(&mut self, name: &[u8], tier: Tier) -> bool {
        if !listed(self.names_in_tier(tier), name) || !self.save() {
            return false;
        }
        self.load(name, tier);
        true
    }

    /// Whether `tier`, or the project, already has a catalogue called `name`.
    pub fn taken(&self, name: &[u8], tier: Tier) -> bool {
        listed(self.names_in_tier(tier), name)
            || listed(&self.project_names, name)
            || is_safe_catalog_name(name) && self.file(name, tier).exists()
    }

    pub fn can_create(&self, name: &[u8], tier: Tier) -> bool {
        is_safe_catalog_name(name)
            && (tier == Tier::Mine || self.has_project())
            && !self.taken(name, tier)
    }

    pub fn create(&mut self, name: Vec<u8>, tier: Tier) -> bool {
        if !self.can_create(&name, tier) || !self.save() || !self.write(&name, tier, &[]) {
            return false;
        }
        let into = self.names_in_mut(tier);
        let at = into.partition_point(|other| *other < name);
        into.insert(at, name.clone());
        self.current = name;
        self.current_tier = tier;
        self.from_plugin = false;
        self.in_cloud = false;
        self.styles.clear();
        self.changed = false;
        self.unreadable = false;
        true
    }

    pub fn remove(&mut self, name: &[u8]) -> bool {
        let tier = self.resolve(name);
        self.remove_in(name, tier)
    }

    pub fn remove_in(&mut self, name: &[u8], tier: Tier) -> bool {
        if !is_safe_catalog_name(name) || (tier == Tier::Mine && name == b"Default") {
            return false;
        }
        let Some(index) = self
            .names_in_tier(tier)
            .iter()
            .position(|n| n.as_slice() == name)
        else {
            return false;
        };
        let shown = !self.from_plugin
            && !self.in_cloud
            && self.current.as_slice() == name
            && self.current_tier == tier;
        if !shown && !self.save() || !self.delete_file(name, tier) {
            return false;
        }
        self.names_in_mut(tier).remove(index);
        if !shown {
            if tier == Tier::Project
                && !self.from_plugin
                && !self.in_cloud
                && self.current_tier == Tier::Mine
                && self.current.as_slice() == name
            {
                let reload = name.to_vec();
                self.load(&reload, Tier::Mine);
            }
            return true;
        }
        let next = self
            .names_in_tier(tier)
            .get(index.saturating_sub(1))
            .cloned();
        match next {
            Some(next_name) => self.load(&next_name, tier),
            None => self.load_default(),
        }
        true
    }

    pub fn copy(&mut self, name: &[u8], from: Tier, clash: &ClashChoice) -> Option<Vec<u8>> {
        let to = from.other();
        if !is_safe_catalog_name(name)
            || (to == Tier::Project && !self.has_project())
            || !listed(self.names_in_tier(from), name)
        {
            return None;
        }
        if !self.from_plugin
            && !self.in_cloud
            && self.current.as_slice() == name
            && self.current_tier == from
            && !self.save()
        {
            return None;
        }
        let landed = landing_name(self.names_in_tier(to), name, clash)?;
        if !is_safe_catalog_name(&landed) {
            return None;
        }
        let styles = read_catalog(&fs::read(self.file(name, from)).ok()?);
        if !self.write(&landed, to, &styles) {
            return None;
        }
        let into = self.names_in_mut(to);
        if !listed(into, &landed) {
            let pos = into.partition_point(|n| n <= &landed);
            into.insert(pos, landed.clone());
        }
        if !self.from_plugin && !self.in_cloud && self.current == landed && self.current_tier == to
        {
            self.load(&landed, to);
        }
        Some(landed)
    }

    pub fn move_catalog(
        &mut self,
        name: &[u8],
        from: Tier,
        clash: &ClashChoice,
    ) -> Option<Vec<u8>> {
        let was_shown = !self.from_plugin
            && !self.in_cloud
            && self.current.as_slice() == name
            && self.current_tier == from;
        let landed = self.copy(name, from, clash)?;
        if from == Tier::Mine && name == b"Default" {
            return Some(landed);
        }
        if !self.remove_in(name, from) {
            return Some(landed);
        }
        if was_shown {
            self.load(&landed, from.other());
        }
        Some(landed)
    }

    pub fn list(&self, catalog: &[u8]) -> Option<StyleList> {
        self.list_in(catalog, self.resolve(catalog))
    }

    pub fn list_in(&self, catalog: &[u8], tier: Tier) -> Option<StyleList> {
        if !self.from_plugin
            && !self.in_cloud
            && self.current.as_slice() == catalog
            && self.current_tier == tier
        {
            return Some(self.styles.clone());
        }
        if !listed(self.names_in_tier(tier), catalog) {
            return None;
        }
        Some(read_catalog_file(&self.file(catalog, tier)).unwrap_or_default())
    }

    pub fn find(&self, catalog: &[u8], style: &[u8]) -> Option<StyleValues> {
        let styles = self.list(catalog)?;
        let row = first_named(&styles, style)?;
        styles.into_iter().nth(row)
    }

    pub fn save(&mut self) -> bool {
        if self.in_cloud || !self.changed || self.read_only() {
            return true;
        }
        if !is_safe_catalog_name(&self.current) {
            return false;
        }
        let ok = self.write(&self.current, self.current_tier, &self.styles);
        self.changed = !ok;
        ok
    }

    /// The free name to offer when the other tier already has a catalogue called `name`.
    pub fn catalog_clash(&self, name: &[u8], from: Tier) -> Option<Vec<u8>> {
        let taken = self.names_in_tier(from.other());
        let rename = ClashChoice {
            action: ClashAction::Rename,
            new_name: Vec::new(),
        };
        listed(taken, name)
            .then(|| landing_name(taken, name, &rename))
            .flatten()
    }

    fn write(&self, name: &[u8], tier: Tier, styles: &[StyleValues]) -> bool {
        let (path, bytes) = (self.file(name, tier), write_catalog(styles));
        match tier {
            Tier::Mine => write_own_file(&path, &bytes),
            Tier::Project => write_in_project(&self.project_root, &path, &bytes).is_ok(),
        }
    }

    fn delete_file(&self, name: &[u8], tier: Tier) -> bool {
        let path = self.file(name, tier);
        let path = match tier {
            Tier::Mine => Ok(path),
            Tier::Project => resolve_in_project(&self.project_root, &path),
        };
        match path.and_then(fs::remove_file) {
            Ok(()) => true,
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    }

    fn file(&self, name: &[u8], tier: Tier) -> PathBuf {
        let mut filename = String::from_utf8_lossy(name).into_owned();
        filename.push_str(".sty");
        self.directory(tier).join(filename)
    }

    fn names_in_mut(&mut self, tier: Tier) -> &mut Vec<Vec<u8>> {
        match tier {
            Tier::Project => &mut self.project_names,
            Tier::Mine => &mut self.names,
        }
    }

    fn resolve(&self, name: &[u8]) -> Tier {
        if listed(&self.project_names, name) {
            Tier::Project
        } else {
            Tier::Mine
        }
    }

    fn load(&mut self, name: &[u8], tier: Tier) {
        self.current = name.to_vec();
        self.current_tier = tier;
        self.from_plugin = false;
        self.in_cloud = false;
        let read = read_catalog_file(&self.file(name, tier));
        self.unreadable = read
            .as_ref()
            .is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound);
        self.styles = read.unwrap_or_default();
        self.changed = false;
    }

    fn load_default(&mut self) {
        if listed(&self.project_names, b"Default") {
            self.load(b"Default", Tier::Project);
        } else if listed(&self.names, b"Default") {
            self.load(b"Default", Tier::Mine);
        } else if let Some(first) = self.names.first().cloned() {
            self.load(&first, Tier::Mine);
        }
    }
}

/// Validates a plugin style catalogue payload (`ContentFileCheck` compatible).
pub fn style_catalogue_problem(bytes: &[u8]) -> Option<String> {
    if read_catalog(bytes).is_empty() {
        Some("holds no Style: lines".to_owned())
    } else {
        None
    }
}

#[cfg(test)]
mod plugin_content_tests {
    use super::style_catalogue_problem;

    #[test]
    fn a_style_catalogue_needs_a_style_line() {
        assert_eq!(
            style_catalogue_problem(
                "\u{feff}Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1"
                    .as_bytes()
            ),
            None
        );
        assert_eq!(
            style_catalogue_problem(b"[V4+ Styles]\nFormat: Name\n"),
            Some("holds no Style: lines".to_owned())
        );
        assert_eq!(
            style_catalogue_problem(b""),
            Some("holds no Style: lines".to_owned())
        );
    }
}
