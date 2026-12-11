use crate::tiers::{
    ClashChoice, EditHistory, Renamed, Renames, Tier, TierMark, TieredItem, items_in, mark_hidden,
    other_tier_clash, same_name_ignoring_case, send_to_other_tier, tier_end,
};
use crate::transform::parse_drawing_tags;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShapePreset {
    pub name: String,
    pub shape: String,
    pub mode: i32,
    pub scaling_mode: i32,
    pub mark: TierMark,
}

impl ShapePreset {
    pub const SEPARATE_SCALE_XY: i32 = 0;
    pub const BOTH_SCALE_X: i32 = 1;
    pub const ONLY_SCALE_X: i32 = 2;

    pub const CHANGE_POINTS: i32 = 0;
    pub const CHANGE_SCALE: i32 = 1;
}

impl TieredItem for ShapePreset {
    fn tier_mark(&self) -> TierMark {
        self.mark
    }

    fn tier_mark_mut(&mut self) -> &mut TierMark {
        &mut self.mark
    }

    fn item_name(&self) -> &str {
        &self.name
    }

    fn set_item_name(&mut self, name: String) {
        self.name = name;
    }
}

fn is_blank(c: char) -> bool {
    c == ' ' || ('\t'..='\r').contains(&c)
}

fn strtok(text: &str, delimiter: char) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && text[i..].starts_with(delimiter) {
            i += delimiter.len_utf8();
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && !text[i..].starts_with(delimiter) {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
        }
        out.push(&text[start..i]);
    }
    out
}

fn trim_start_blank(text: &str) -> &str {
    text.trim_start_matches(is_blank)
}

fn to_long(text: &str) -> Option<i64> {
    let s = trim_start_blank(text);
    let mut chars = s.chars().peekable();
    let mut negative = false;
    if let Some(&sign) = chars.peek()
        && (sign == '+' || sign == '-')
    {
        negative = sign == '-';
        chars.next();
    }
    let mut any = false;
    let mut magnitude: u128 = 0;
    let limit: u128 = if negative {
        (i64::MAX as u128) + 1
    } else {
        i64::MAX as u128
    };
    for c in chars {
        if !c.is_ascii_digit() {
            return None;
        }
        any = true;
        magnitude = magnitude * 10 + u128::from((c as u8) - b'0');
        if magnitude > limit {
            return None;
        }
    }
    if !any {
        return None;
    }
    if negative {
        if magnitude == (i64::MAX as u128) + 1 {
            Some(i64::MIN)
        } else {
            Some(-(magnitude as i64))
        }
    } else {
        Some(magnitude as i64)
    }
}

pub fn default_shape_presets_text() -> &'static str {
    concat!(
        "Shape: rectangle; m 0 0 l 100 0 100 100 0 100; 0; 0\n",
        "Shape: circle; m -100 -100 b -45 -155 45 -155 100 -100 b 155 -45 155 45 100 100 b 46 155 -45 155 -100 100 b -155 45 -155 -45 -100 -100; 1; 0\n",
        "Shape: rounded square 1; m -100 -25 b -100 -92 -92 -100 -25 -100 l 25 -100 b 92 -100 100 -92 100 -25 l 100 25 b 100 92 92 100 25 100 l -25 100 b -92 100 -100 92 -100 25 l -100 -25; 1; 0\n",
        "Shape: rounded square 2; m -100 -60 b -100 -92 -92 -100 -60 -100 l 60 -100 b 92 -100 100 -92 100 -60 l 100 60 b 100 92 92 100 60 100 l -60 100 b -92 100 -100 92 -100 60 l -100 -60; 1; 0\n",
        "Shape: rounded square 3; m -100 -85 b -100 -96 -96 -100 -85 -100 l 85 -100 b 96 -100 100 -96 100 -85 l 100 85 b 100 96 96 100 85 100 l -85 100 b -96 100 -100 96 -100 85 l -100 -85; 1; 0\n",
    )
}

pub fn default_shape_presets() -> Vec<ShapePreset> {
    parse_shape_presets(default_shape_presets_text())
}

pub fn parse_shape_presets(text: &str) -> Vec<ShapePreset> {
    let mut shapes = Vec::new();
    for token in strtok(text, '\n') {
        let Some(rest) = token.strip_prefix("Shape: ") else {
            continue;
        };
        let parts = strtok(rest, ';');
        if parts.len() < 4 {
            continue;
        }
        let Some(mode_val) = to_long(trim_start_blank(parts[2])) else {
            continue;
        };
        let Some(scaling_val) = to_long(trim_start_blank(parts[3])) else {
            continue;
        };
        shapes.push(ShapePreset {
            name: parts[0].to_owned(),
            shape: trim_start_blank(parts[1]).to_owned(),
            mode: i32::from(mode_val as u8),
            scaling_mode: i32::from(scaling_val as u8),
            mark: TierMark::default(),
        });
    }
    shapes
}

pub fn write_shape_presets(presets: &[ShapePreset]) -> String {
    let mut out = String::new();
    for p in presets {
        out.push_str("Shape: ");
        out.push_str(&p.name);
        out.push_str("; ");
        out.push_str(&p.shape);
        out.push_str("; ");
        out.push_str(&p.mode.to_string());
        out.push_str("; ");
        out.push_str(&p.scaling_mode.to_string());
        out.push('\n');
    }
    out
}

pub fn shape_list_choices(presets: &[ShapePreset]) -> Vec<String> {
    let mut list = Vec::with_capacity(presets.len() + 2);
    list.push("Choose".to_owned());
    for p in presets {
        list.push(p.name.clone());
    }
    list.push("Edit".to_owned());
    list
}

fn clamped_selection(selection: i32, size: usize) -> i32 {
    if selection < 0 || selection >= size as i32 {
        0
    } else {
        selection
    }
}

fn last_drawing(line_text: &str) -> Option<String> {
    let mut out = None;
    for tag in parse_drawing_tags(line_text, &["p"], false) {
        if tag.name == "pvector" {
            out = Some(tag.value);
        }
    }
    out
}

fn blank(text: &str) -> bool {
    text.chars().all(is_blank)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ShapesStep {
    Rename = 0,
    EditDrawing = 1,
    ChangeScaling = 2,
    NewShape = 3,
    DuplicateShape = 4,
    DeleteShape = 5,
    TakeFromLine = 6,
    ReplaceShape = 7,
    RestoreDefaults = 8,
    UndoAll = 9,
    CopyToTier = 10,
    MoveToTier = 11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeNameCheck {
    Ok,
    Empty,
    Taken,
    Separator,
}

#[derive(Clone, Debug)]
pub struct ShapesEdition {
    history: EditHistory<ShapePreset>,
    empty_fallback: ShapePreset,
}

impl ShapesEdition {
    pub const NAME_MAX_LENGTH: usize = 20;

    pub fn new(presets: Vec<ShapePreset>, selection: i32) -> Self {
        let sel = clamped_selection(selection, presets.len());
        Self {
            history: EditHistory::new(presets, sel),
            empty_fallback: ShapePreset::default(),
        }
    }

    pub fn presets(&self) -> &[ShapePreset] {
        self.history.items()
    }

    pub const fn selection(&self) -> i32 {
        self.history.selection()
    }

    pub fn current(&self) -> &ShapePreset {
        let i = self.selection();
        if i >= 0 && (i as usize) < self.presets().len() {
            &self.presets()[i as usize]
        } else {
            &self.empty_fallback
        }
    }

    pub fn select(&mut self, index: i32) {
        if index >= 0 && (index as usize) < self.presets().len() {
            self.history.select(index);
        }
    }

    pub fn end_typing(&mut self) {
        self.history.end_merge();
    }

    pub fn read_only(&self) -> bool {
        self.current().mark.hidden
    }

    pub fn set_name(&mut self, name: &str, taken: Option<&mut String>) -> ShapeNameCheck {
        if name.is_empty() || blank(name) {
            return ShapeNameCheck::Empty;
        }
        if name.contains([';', '\r', '\n']) {
            return ShapeNameCheck::Separator;
        }
        let cur_tier = self.current().mark.tier;
        for (i, preset) in self.presets().iter().enumerate() {
            if i as i32 != self.selection()
                && preset.mark.tier == cur_tier
                && same_name_ignoring_case(&preset.name, name)
            {
                if let Some(out) = taken {
                    *out = preset.name.clone();
                }
                return ShapeNameCheck::Taken;
            }
        }
        let mut p = self.current().clone();
        let renamed = vec![Renamed {
            from: p.name.clone(),
            to: name.to_owned(),
        }];
        p.name = name.to_owned();
        self.edit(p, ShapesStep::Rename, "name".to_owned(), renamed);
        ShapeNameCheck::Ok
    }

    pub fn set_shape(&mut self, shape: &str) -> bool {
        let text: String = shape
            .chars()
            .filter(|&c| c != '\r')
            .map(|c| if c == '\n' { ' ' } else { c })
            .collect();
        if blank(&text) || text.contains(';') {
            return false;
        }
        let mut p = self.current().clone();
        p.shape = text;
        self.edit(p, ShapesStep::EditDrawing, "shape".to_owned(), Vec::new());
        true
    }

    pub fn set_mode(&mut self, mode: i32) {
        if !(ShapePreset::SEPARATE_SCALE_XY..=ShapePreset::ONLY_SCALE_X).contains(&mode) {
            return;
        }
        let mut p = self.current().clone();
        p.mode = mode;
        self.edit(p, ShapesStep::ChangeScaling, String::new(), Vec::new());
    }

    pub fn add_shape(&mut self, line_text: &str, tier: Tier) {
        let p = ShapePreset {
            name: self.free_name("New shape", false, tier),
            shape: last_drawing(line_text)
                .unwrap_or_else(|| "m 0 0 l 100 0 100 100 0 100".to_owned()),
            mode: 0,
            scaling_mode: 0,
            mark: TierMark {
                tier,
                hidden: false,
            },
        };
        let mut items = self.presets().to_vec();
        let at = tier_end(&items, tier);
        items.insert(at, p);
        self.change(
            items,
            at as i32,
            ShapesStep::NewShape,
            String::new(),
            Vec::new(),
        );
    }

    pub fn tier_clash(&self) -> Option<String> {
        let idx = self.selection().max(0) as usize;
        let at = other_tier_clash(self.presets(), idx, same_name_ignoring_case)?;
        Some(self.presets()[at].name.clone())
    }

    pub fn send_to_other_tier(
        &mut self,
        move_item: bool,
        clash: &ClashChoice,
        new_name: &str,
    ) -> bool {
        let sel = self.selection();
        if sel < 0 || (sel as usize) >= self.presets().len() {
            return false;
        }
        let mut items = self.presets().to_vec();
        let Some(at) = send_to_other_tier(
            &mut items,
            sel as usize,
            clash,
            new_name,
            move_item,
            same_name_ignoring_case,
        ) else {
            return false;
        };
        let step = if move_item {
            ShapesStep::MoveToTier
        } else {
            ShapesStep::CopyToTier
        };
        self.change(items, at as i32, step, String::new(), Vec::new());
        true
    }

    pub fn duplicate(&mut self) {
        if self.presets().is_empty() {
            return;
        }
        let mut p = self.current().clone();
        p.name = self.free_name(&p.name, true, p.mark.tier);
        p.mark.hidden = false;
        let mut items = self.presets().to_vec();
        let at = (self.selection() + 1) as usize;
        items.insert(at, p);
        self.change(
            items,
            at as i32,
            ShapesStep::DuplicateShape,
            String::new(),
            Vec::new(),
        );
    }

    pub fn can_remove(&self) -> bool {
        self.presets().len() > 1
    }

    pub fn remove(&mut self) -> bool {
        if !self.can_remove() {
            return false;
        }
        let mut items = self.presets().to_vec();
        let at = self.selection() as usize;
        items.remove(at);
        let next = at.min(items.len() - 1) as i32;
        self.change(
            items,
            next,
            ShapesStep::DeleteShape,
            String::new(),
            Vec::new(),
        );
        true
    }

    pub fn take_from_line(&mut self, line_text: &str) -> bool {
        let Some(shape) = last_drawing(line_text) else {
            return false;
        };
        let mut p = self.current().clone();
        p.shape = shape;
        self.edit(p, ShapesStep::TakeFromLine, String::new(), Vec::new());
        true
    }

    pub fn replace_named(&mut self, name: &str) {
        let mut items = self.presets().to_vec();
        let mut at = self.selection();
        if at < 0 || (at as usize) >= items.len() || name.is_empty() || self.read_only() {
            return;
        }
        let cur_tier = items[at as usize].mark.tier;
        if let Some(i) = items.iter().enumerate().position(|(idx, item)| {
            idx as i32 != at
                && item.mark.tier == cur_tier
                && same_name_ignoring_case(&item.name, name)
        }) {
            items.remove(i);
            if (i as i32) < at {
                at -= 1;
            }
        }
        let renamed = vec![Renamed {
            from: items[at as usize].name.clone(),
            to: name.to_owned(),
        }];
        items[at as usize].name = name.to_owned();
        self.change(items, at, ShapesStep::ReplaceShape, String::new(), renamed);
    }

    pub fn restore_defaults(&mut self, mut mine: Vec<ShapePreset>) {
        let mut defaults = items_in(self.presets(), Tier::Project);
        for p in &mut mine {
            p.mark = TierMark::default();
        }
        defaults.extend(mine);
        mark_hidden(&mut defaults, same_name_ignoring_case);
        let name = self.current().name.clone();
        let mut choice = if (self.selection() as usize) < defaults.len() {
            self.selection()
        } else {
            0
        };
        if !defaults.is_empty() && defaults[choice as usize].name != name {
            choice = 0;
            if let Some(i) = defaults.iter().position(|p| p.name == name) {
                choice = i as i32;
            }
        }
        if defaults == self.presets() {
            return;
        }
        self.change(
            defaults,
            choice,
            ShapesStep::RestoreDefaults,
            String::new(),
            Vec::new(),
        );
    }

    pub fn undo_all(&mut self) -> bool {
        self.history.undo_all(ShapesStep::UndoAll as i32)
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo_step(&self) -> i32 {
        self.history.undo_step()
    }

    pub fn redo_step(&self) -> i32 {
        self.history.redo_step()
    }

    pub fn undo(&mut self) -> bool {
        self.history.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.history.redo()
    }

    pub fn renamed(&self) -> &[Renamed] {
        self.history.renamed()
    }

    pub const fn revision(&self) -> u64 {
        self.history.revision()
    }

    fn change(
        &mut self,
        mut items: Vec<ShapePreset>,
        selection: i32,
        step: ShapesStep,
        merge_key: String,
        renamed: Renames,
    ) {
        mark_hidden(&mut items, same_name_ignoring_case);
        self.history
            .change(items, selection, step as i32, merge_key, renamed);
    }

    fn taken_in_tier(&self, name: &str, tier: Tier, except: i32) -> bool {
        self.presets().iter().enumerate().any(|(i, p)| {
            i as i32 != except && p.mark.tier == tier && same_name_ignoring_case(&p.name, name)
        })
    }

    fn edit(
        &mut self,
        preset: ShapePreset,
        step: ShapesStep,
        mut merge_key: String,
        renamed: Renames,
    ) {
        let i = self.selection();
        if i < 0
            || (i as usize) >= self.presets().len()
            || self.presets()[i as usize] == preset
            || self.read_only()
        {
            return;
        }
        let mut items = self.presets().to_vec();
        items[i as usize] = preset;
        if !merge_key.is_empty() {
            merge_key.push(':');
            merge_key.push_str(&i.to_string());
        }
        self.change(items, i, step, merge_key, renamed);
    }

    fn free_name(&self, base: &str, copy: bool, tier: Tier) -> String {
        for n in 1.. {
            let mut suffix = if copy {
                String::from(" copy")
            } else {
                String::new()
            };
            if n > 1 {
                suffix.push(' ');
                suffix.push_str(&n.to_string());
            }
            let suffix_len = suffix.encode_utf16().count();
            let mut stem = base.to_owned();
            if copy && stem.encode_utf16().count() + suffix_len > Self::NAME_MAX_LENGTH {
                let keep = Self::NAME_MAX_LENGTH.saturating_sub(suffix_len).max(1);
                let mut utf16 = 0usize;
                let mut cut = 0usize;
                for (idx, c) in stem.char_indices() {
                    let w = c.len_utf16();
                    if utf16 + w > keep {
                        break;
                    }
                    utf16 += w;
                    cut = idx + c.len_utf8();
                }
                stem.truncate(cut);
                while stem.chars().count() > 1 && stem.chars().last().is_some_and(is_blank) {
                    stem.pop();
                }
            }
            let name = format!("{stem}{suffix}");
            if !self.taken_in_tier(&name, tier, -1) {
                return name;
            }
        }
        unreachable!()
    }
}
