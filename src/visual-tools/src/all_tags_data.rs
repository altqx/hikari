use std::cell::Cell;

use crate::tiers::{
    ClashChoice, EditHistory, Renamed, Renames, Tier, TierMark, TieredItem, items_in, mark_hidden,
    other_tier_clash, same_name_ignoring_case, send_to_other_tier, tier_end,
};
use crate::transform::{atoi, getfloat, to_double};

pub mod all_tags_kind {
    pub const IS_HEX_ALPHA: i32 = 1;
    pub const IS_HEX_COLOUR: i32 = 2;
    pub const IS_VECTOR: i32 = 4;
    pub const IS_T_ANIMATION: i32 = 8;
}

pub mod all_tags_paste_mode {
    pub const PASTE_ADD: i32 = 0;
    pub const PASTE_INSERT: i32 = 1;
    pub const PASTE_MULTIPLY: i32 = 2;
    pub const PASTE_MULTIPLY_PLUS: i32 = 3;
    pub const PASTE_GRADIENT_TEXT_INCREASE: i32 = 4;
    pub const PASTE_GRADIENT_TEXT_DECREASE: i32 = 5;
    pub const PASTE_GRADIENT_LINE_INCREASE: i32 = 6;
    pub const PASTE_GRADIENT_LINE_DECREASE: i32 = 7;
}

use all_tags_paste_mode::*;

#[derive(Clone, Debug, PartialEq)]
pub struct AllTagsSetting {
    pub name: String,
    pub tag: String,
    pub range_min: f32,
    pub range_max: f32,
    pub step: f32,
    pub values: [f32; 4],
    pub mode: u8,
    pub digits_after_dot: u8,
    pub num_of_values: u8,
    pub tag_mode: i32,
    pub mark: TierMark,
}

impl Default for AllTagsSetting {
    fn default() -> Self {
        Self {
            name: String::new(),
            tag: String::new(),
            range_min: 0.0,
            range_max: 0.0,
            step: 0.0,
            values: [0.0; 4],
            mode: 0,
            digits_after_dot: 0,
            num_of_values: 1,
            tag_mode: 0,
            mark: TierMark::default(),
        }
    }
}

impl AllTagsSetting {
    pub fn named(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            tag: name.clone(),
            name,
            step: 1.0,
            range_max: 100.0,
            ..Self::default()
        }
    }
}

impl TieredItem for AllTagsSetting {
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

fn trim_start(text: &str) -> &str {
    text.trim_start_matches(is_blank)
}

fn strtok(text: &str, delimiter: char) -> Vec<&str> {
    text.split(delimiter).filter(|s| !s.is_empty()).collect()
}

fn streamed(value: f32) -> String {
    format!("{:.6}", f64::from(value))
}

pub fn default_all_tags_text() -> &'static str {
    concat!(
        "HYDRA2.0\n",
        "Tag: blur, blur,       0, 100,  0,  0.5,  1, 0, 1\n",
        "Tag: border, bord,     0, 50,   0,  1,    1, 0, 0\n",
        "Tag: blur edge, be,    0, 100,  0,  1,    1, 0, 1\n",
        "Tag: alpha, alpha,     0, 255,  0,  1,    0, 0, 1\n",
        "Tag: 1a, 1a,           0, 255,  0,  1,    0, 0, 1\n",
        "Tag: 3a, 3a,           0, 255,  0,  1,    0, 0, 1\n",
        "Tag: 4a, 4a,           0, 255,  0,  1,    0, 0, 1\n",
        "Tag: color1, 1c,       0, 255,  0,  1,    0, 0, 1, 0, 0\n",
        "Tag: color3, 3c,       0, 255,  0,  1,    0, 0, 1, 0, 0\n",
        "Tag: color4, 4c,       0, 255,  0,  1,    0, 0, 1, 0, 0\n",
        "Tag: fading, fad,      0, 2000, 0,  5,    0, 1, 1, 0\n",
        "Tag: fax, fax,       -10, 10,   0,  0.01, 3, 0, 0\n",
        "Tag: fay, fay,       -10, 10,   0,  0.01, 3, 0, 0\n",
        "Tag: font size, fs,   20, 300,  70, 1,    1, 0, 0\n",
        "Tag: spacing, fsp,  -100, 100,  0,  1,    1, 0, 1\n",
        "Tag: shadow, shad,     0, 80,   0,  1,    1, 0, 0\n",
        "Tag: xborder, xbord,   0, 80,   0,  1,    1, 0, 0\n",
        "Tag: yborder, ybord,   0, 80,   0,  1,    1, 0, 0\n",
        "Tag: xshadow, xshad, -80, 80,   0,  1,    1, 0, 0\n",
        "Tag: yshadow, yshad, -80, 80,   0,  1,    1, 0, 0\n",
        "Tag: position, pos,    0, 100,  0,  0.1,  3, 1, 2, 0\n",
        "Tag: tanimation, t,    0, 9999, 0,  10,   0, 1, 1, 0\n",
    )
}

pub fn default_all_tags() -> Vec<AllTagsSetting> {
    parse_all_tags(default_all_tags_text(), None)
}

pub fn parse_all_tags(text: &str, write_defaults: Option<&mut bool>) -> Vec<AllTagsSetting> {
    let mut settings = text;
    if let Some(wd) = write_defaults {
        *wd = false;
        if !settings.starts_with("HYDRA2.0") {
            *wd = !settings.is_empty();
            settings = default_all_tags_text();
        }
    } else if !settings.starts_with("HYDRA2.0") {
        settings = default_all_tags_text();
    }
    let mut tags = Vec::new();
    let lines = strtok(settings, '\n');
    for line in lines.iter().skip(1) {
        let Some(rest) = line.strip_prefix("Tag: ") else {
            continue;
        };
        let fields = strtok(rest, ',');
        let mut f = 0usize;
        let next_num = |f: &mut usize| -> Option<f32> {
            let field = fields.get(*f)?;
            *f += 1;
            to_double(trim_start(field)).map(|v| v as f32)
        };
        let Some(&name) = fields.get(f) else {
            continue;
        };
        f += 1;
        let Some(&tag) = fields.get(f) else {
            continue;
        };
        f += 1;
        let Some(range_min) = next_num(&mut f) else {
            continue;
        };
        let Some(range_max) = next_num(&mut f) else {
            continue;
        };
        let Some(v0) = next_num(&mut f) else {
            continue;
        };
        let Some(step) = next_num(&mut f) else {
            continue;
        };
        let Some(&digits_s) = fields.get(f) else {
            continue;
        };
        f += 1;
        let Some(&mode_s) = fields.get(f) else {
            continue;
        };
        f += 1;
        let Some(&tag_mode_s) = fields.get(f) else {
            continue;
        };
        f += 1;
        let mut tmp = AllTagsSetting {
            name: name.to_owned(),
            tag: trim_start(tag).to_owned(),
            range_min,
            range_max,
            step,
            values: [v0, 0.0, 0.0, 0.0],
            digits_after_dot: atoi(trim_start(digits_s)) as u8,
            mode: atoi(trim_start(mode_s)) as u8,
            tag_mode: atoi(trim_start(tag_mode_s)),
            num_of_values: 1,
            mark: TierMark::default(),
        };
        let mut i = 1usize;
        while f < fields.len() {
            if let Some(value) = next_num(&mut f)
                && i < 4
            {
                tmp.values[i] = value;
                tmp.num_of_values = (i + 1) as u8;
            }
            i += 1;
        }
        tags.push(tmp);
    }
    tags
}

pub fn write_all_tags(tags: &[AllTagsSetting]) -> String {
    let mut out = String::new();
    for (i, tag) in tags.iter().enumerate() {
        out.push_str(if i == 0 { "HYDRA2.0\nTag: " } else { "Tag: " });
        out.push_str(&tag.name);
        out.push_str(", ");
        out.push_str(&tag.tag);
        out.push_str(", ");
        out.push_str(&streamed(tag.range_min));
        out.push_str(", ");
        out.push_str(&streamed(tag.range_max));
        out.push_str(", ");
        out.push_str(&streamed(tag.values[0]));
        out.push_str(", ");
        out.push_str(&streamed(tag.step));
        out.push_str(", ");
        out.push_str(&tag.digits_after_dot.to_string());
        out.push_str(", ");
        out.push_str(&tag.mode.to_string());
        out.push_str(", ");
        out.push_str(&tag.tag_mode.to_string());
        if tag.num_of_values > 1 {
            for &val in tag
                .values
                .iter()
                .take(usize::from(tag.num_of_values).min(4))
                .skip(1)
            {
                out.push_str(", ");
                out.push_str(&streamed(val));
            }
        }
        out.push('\n');
    }
    out
}

pub fn all_tags_names(tags: &[AllTagsSetting]) -> Vec<String> {
    tags.iter().map(|t| t.name.clone()).collect()
}

pub fn num_ctrl_text(value: f64) -> String {
    let mut s = format!("{value:.6}").replace(',', ".");
    let bytes = s.as_bytes();
    let mut rmv = 0usize;
    let mut i = bytes.len().saturating_sub(1);
    while i > 0 {
        if bytes[i] == b'0' {
            rmv += 1;
        } else if bytes[i] == b'.' {
            rmv += 1;
            break;
        } else {
            break;
        }
        i -= 1;
    }
    s.truncate(s.len() - rmv);
    s
}

#[derive(Clone, Debug)]
pub struct NumberField {
    from: f64,
    to: f64,
    int_only: bool,
    text: String,
    oldval: String,
    value: Cell<f64>,
}

impl NumberField {
    pub fn new(value: f64, mut range_from: f64, mut range_to: f64, int_only: bool) -> Self {
        if range_to < range_from {
            std::mem::swap(&mut range_from, &mut range_to);
        }
        let mut nf = Self {
            from: range_from,
            to: range_to,
            int_only,
            text: String::new(),
            oldval: String::new(),
            value: Cell::new(0.0),
        };
        nf.set_double(value);
        nf
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub const fn int_only(&self) -> bool {
        self.int_only
    }

    pub const fn range_from(&self) -> f64 {
        self.from
    }

    pub const fn range_to(&self) -> f64 {
        self.to
    }

    pub fn set_double(&mut self, value: f64) {
        let clamped = value.clamp(self.from, self.to);
        self.value.set(clamped);
        self.oldval = num_ctrl_text(clamped);
        self.text = self.oldval.clone();
    }

    pub fn set_int(&mut self, value: i32) {
        let clamped = value.clamp(self.from as i32, self.to as i32);
        self.value.set(f64::from(clamped));
        self.oldval = clamped.to_string();
        self.text = self.oldval.clone();
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        let val = self.text.replace(',', ".");
        let points = val.bytes().filter(|&b| b == b'.').count();
        if val == "-" || val.is_empty() {
        } else if val.ends_with('.') || val.starts_with('.') {
            if points > 1 {
                self.text = self.oldval.clone();
            }
        } else if let Some(parsed) = to_double(&val)
            && parsed >= self.from
            && parsed <= self.to
        {
            self.value.set(parsed);
            self.oldval = val;
        }
    }

    pub fn get_double(&self) -> f64 {
        let mut val = self.text.replace(',', ".");
        if val == "-" {
            val = self.oldval.clone();
        }
        if val.starts_with('.') {
            val.insert(0, '0');
        }
        if val.ends_with('.') {
            val.push('0');
        }
        let mut parsed = self.value.get();
        if let Some(v) = to_double(&val) {
            parsed = v;
        } else if let Some(v) = to_double(&self.oldval) {
            parsed = v;
        }
        parsed = parsed.clamp(self.from, self.to);
        self.value.set(parsed);
        parsed
    }

    pub fn get_int(&self) -> i32 {
        self.get_double() as i32
    }
}

pub fn all_tags_sections(tags: &[AllTagsSetting]) -> Vec<i32> {
    const COMMON: [&str; 9] = [
        "blur",
        "blur edge",
        "border",
        "shadow",
        "font size",
        "spacing",
        "alpha",
        "color1",
        "color3",
    ];
    let built_in = all_tags_names(&default_all_tags());
    tags.iter()
        .map(|tag| {
            if COMMON.contains(&tag.name.as_str()) {
                0
            } else if built_in.iter().any(|n| n == &tag.name) {
                1
            } else {
                2
            }
        })
        .collect()
}

fn is_colour_tag(tag: &str) -> bool {
    matches!(tag, "1c" | "2c" | "3c" | "4c" | "c")
}

fn is_alpha_tag(tag: &str) -> bool {
    matches!(tag, "1a" | "2a" | "3a" | "4a" | "alpha")
}

fn hex_byte_f32(value: f32) -> String {
    let v = ((value + 0.5) as i32).clamp(0, 255);
    format!("{v:02X}")
}

pub fn all_tags_value_names(tag: &AllTagsSetting) -> Vec<String> {
    let n = usize::from(tag.num_of_values).clamp(1, 4);
    if n == 1 {
        return vec!["Value".to_owned()];
    }
    let names: &[&str] = if is_colour_tag(&tag.tag) {
        &["R", "G", "B"]
    } else if tag.tag == "pos" {
        &["X", "Y"]
    } else if tag.tag == "fad" {
        &["In", "Out"]
    } else if tag.tag == "t" {
        &["Start", "End"]
    } else {
        &["1", "2", "3", "4"]
    };
    (0..n)
        .map(|i| names[i.min(names.len() - 1)].to_owned())
        .collect()
}

pub fn all_tags_set_text(tag: &AllTagsSetting) -> String {
    let format = format!("5.{}f", tag.digits_after_dot);
    let v = &tag.values;
    let value = if is_alpha_tag(&tag.tag) {
        format!("&H{}&", hex_byte_f32(v[0]))
    } else if is_colour_tag(&tag.tag) {
        format!(
            "&H{}{}{}&",
            hex_byte_f32(v[2]),
            hex_byte_f32(v[1]),
            hex_byte_f32(v[0])
        )
    } else if tag.num_of_values > 1 {
        let mut s = String::from("(");
        for (i, &val) in v
            .iter()
            .enumerate()
            .take(usize::from(tag.num_of_values).min(4))
        {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&getfloat(val, &format));
        }
        if tag.tag == "t" {
            s.push(',');
        }
        s.push(')');
        s
    } else {
        getfloat(v[0], &format)
    };
    format!("\\{}{value}", tag.tag)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum AllTagsStep {
    Rename = 0,
    EditTag = 1,
    EditRange = 2,
    EditStep = 3,
    EditDecimals = 4,
    EditCount = 5,
    EditValue = 6,
    ChangeOption = 7,
    ChangePlacing = 8,
    NewTag = 9,
    DuplicateTag = 10,
    DeleteTag = 11,
    ReplaceTag = 12,
    RestoreDefaults = 13,
    UndoAll = 14,
    CopyToTier = 15,
    MoveToTier = 16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllTagsCheck {
    Ok,
    Empty,
    Taken,
    Separator,
    NotANumber,
    OutOfRange,
    MaxNotAboveMin,
    MinNotBelowMax,
    StepNotPositive,
    StepTooLarge,
    TakenLastUsable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum AllTagsNumber {
    Min = 0,
    Max = 1,
    Step = 2,
    Digits = 3,
    Value0 = 4,
    Value1 = 5,
    Value2 = 6,
    Value3 = 7,
}

pub const ALL_TAGS_NUMBER_LIMIT: f64 = 10000.0;
pub const ALL_TAGS_MAX_DIGITS: i32 = 6;

fn clamped_selection(selection: i32, size: usize) -> i32 {
    if selection < 0 || selection >= size as i32 {
        0
    } else {
        selection
    }
}

fn is_all_blank(text: &str) -> bool {
    text.chars().all(is_blank)
}

fn read_number(text: &str) -> Option<f64> {
    let t = text.trim_matches(is_blank).replace(',', ".");
    if t.is_empty() {
        return None;
    }
    let value = to_double(&t)?;
    value.is_finite().then_some(value)
}

fn check_range(t: &AllTagsSetting, edited: AllTagsNumber) -> AllTagsCheck {
    if t.range_max <= t.range_min {
        return if edited == AllTagsNumber::Min {
            AllTagsCheck::MinNotBelowMax
        } else {
            AllTagsCheck::MaxNotAboveMin
        };
    }
    if t.step <= 0.0 {
        return AllTagsCheck::StepNotPositive;
    }
    if (t.range_max - t.range_min) / t.step < 2.0 {
        return AllTagsCheck::StepTooLarge;
    }
    AllTagsCheck::Ok
}

#[derive(Clone, Debug)]
pub struct AllTagsEdition {
    history: EditHistory<AllTagsSetting>,
    empty: AllTagsSetting,
}

impl AllTagsEdition {
    pub fn new(tags: Vec<AllTagsSetting>, selection: i32) -> Self {
        let sel = clamped_selection(selection, tags.len());
        Self {
            history: EditHistory::new(tags, sel),
            empty: AllTagsSetting::default(),
        }
    }

    pub fn tags(&self) -> &[AllTagsSetting] {
        self.history.items()
    }

    pub fn usable(&self) -> Vec<AllTagsSetting> {
        self.tags()
            .iter()
            .filter(|t| !t.tag.is_empty())
            .cloned()
            .collect()
    }

    pub const fn selection(&self) -> i32 {
        self.history.selection()
    }

    pub fn current(&self) -> &AllTagsSetting {
        let i = self.selection();
        if i >= 0 && (i as usize) < self.tags().len() {
            &self.tags()[i as usize]
        } else {
            &self.empty
        }
    }

    pub fn select(&mut self, index: i32) {
        if index >= 0 && (index as usize) < self.tags().len() {
            self.history.select(index);
        }
    }

    pub fn read_only(&self) -> bool {
        self.current().mark.hidden
    }

    fn change(
        &mut self,
        mut items: Vec<AllTagsSetting>,
        selection: i32,
        step: AllTagsStep,
        merge_key: String,
        renamed: Renames,
    ) {
        mark_hidden(&mut items, same_name_ignoring_case);
        self.history
            .change(items, selection, step as i32, merge_key, renamed);
    }

    fn taken_in_tier(&self, name: &str, tier: Tier, except: i32) -> bool {
        self.tags().iter().enumerate().any(|(i, t)| {
            i as i32 != except && t.mark.tier == tier && same_name_ignoring_case(&t.name, name)
        })
    }

    fn edit(&mut self, tag: AllTagsSetting, step: AllTagsStep, merge_key: &str, renamed: Renames) {
        let i = self.selection();
        if i < 0
            || (i as usize) >= self.tags().len()
            || self.tags()[i as usize] == tag
            || self.read_only()
        {
            return;
        }
        let mut items = self.tags().to_vec();
        items[i as usize] = tag;
        let key = if merge_key.is_empty() {
            String::new()
        } else {
            format!("{merge_key}:{i}")
        };
        self.change(items, i, step, key, renamed);
    }

    pub fn set_name(&mut self, name: &str, taken: Option<&mut String>) -> AllTagsCheck {
        if name.is_empty() || is_all_blank(name) {
            return AllTagsCheck::Empty;
        }
        if name.contains([',', '\r', '\n']) {
            return AllTagsCheck::Separator;
        }
        let cur_tier = self.current().mark.tier;
        for (i, t) in self.tags().iter().enumerate() {
            if i as i32 != self.selection()
                && t.mark.tier == cur_tier
                && same_name_ignoring_case(&t.name, name)
            {
                if let Some(out) = taken {
                    *out = t.name.clone();
                }
                return if self.replaces_last_usable(i) {
                    AllTagsCheck::TakenLastUsable
                } else {
                    AllTagsCheck::Taken
                };
            }
        }
        let mut t = self.current().clone();
        let renamed = vec![Renamed {
            from: t.name.clone(),
            to: name.to_owned(),
        }];
        t.name = name.to_owned();
        self.edit(t, AllTagsStep::Rename, "name", renamed);
        AllTagsCheck::Ok
    }

    pub fn set_tag(&mut self, tag: &str) -> AllTagsCheck {
        let trimmed = tag
            .trim_start_matches(|c| c == '\\' || is_blank(c))
            .trim_end_matches(is_blank);
        if trimmed.is_empty() {
            return AllTagsCheck::Empty;
        }
        if trimmed.contains([',', '\r', '\n']) {
            return AllTagsCheck::Separator;
        }
        let mut t = self.current().clone();
        t.tag = trimmed.to_owned();
        self.edit(t, AllTagsStep::EditTag, "tag", Vec::new());
        AllTagsCheck::Ok
    }

    pub fn set_number(
        &mut self,
        field: AllTagsNumber,
        text: &str,
        limit: Option<&mut f32>,
    ) -> AllTagsCheck {
        let Some(value) = read_number(text) else {
            return AllTagsCheck::NotANumber;
        };
        let mut t = self.current().clone();
        if field == AllTagsNumber::Digits {
            if value != value.floor() || value < 0.0 || value > f64::from(ALL_TAGS_MAX_DIGITS) {
                return AllTagsCheck::OutOfRange;
            }
            t.digits_after_dot = value as u8;
            self.edit(t, AllTagsStep::EditDecimals, "digits", Vec::new());
            return AllTagsCheck::Ok;
        }
        if value.abs() > ALL_TAGS_NUMBER_LIMIT {
            return AllTagsCheck::OutOfRange;
        }
        let v = value as f32;
        match field {
            AllTagsNumber::Min | AllTagsNumber::Max | AllTagsNumber::Step => {
                match field {
                    AllTagsNumber::Min => t.range_min = v,
                    AllTagsNumber::Max => t.range_max = v,
                    AllTagsNumber::Step => t.step = v,
                    _ => unreachable!(),
                }
                let c = check_range(&t, field);
                if c != AllTagsCheck::Ok {
                    if let Some(lim) = limit {
                        *lim = match c {
                            AllTagsCheck::MaxNotAboveMin => t.range_min,
                            AllTagsCheck::MinNotBelowMax => t.range_max,
                            _ => (t.range_max - t.range_min) / 2.0,
                        };
                    }
                    return c;
                }
                let (step, key) = match field {
                    AllTagsNumber::Min => (AllTagsStep::EditRange, "min"),
                    AllTagsNumber::Max => (AllTagsStep::EditRange, "max"),
                    AllTagsNumber::Step => (AllTagsStep::EditStep, "step"),
                    _ => unreachable!(),
                };
                self.edit(t, step, key, Vec::new());
                AllTagsCheck::Ok
            }
            _ => {
                let at = (field as i32 - AllTagsNumber::Value0 as i32) as usize;
                t.values[at] = v;
                let key = format!("value{at}");
                self.edit(t, AllTagsStep::EditValue, &key, Vec::new());
                AllTagsCheck::Ok
            }
        }
    }

    pub fn set_count(&mut self, count: i32) {
        if !(1..=4).contains(&count) {
            return;
        }
        let mut t = self.current().clone();
        t.num_of_values = count as u8;
        self.edit(t, AllTagsStep::EditCount, "", Vec::new());
    }

    pub fn set_change_option(&mut self, option: i32) {
        if !(PASTE_ADD..=PASTE_GRADIENT_LINE_DECREASE).contains(&option) {
            return;
        }
        let mut t = self.current().clone();
        t.tag_mode = option;
        self.edit(t, AllTagsStep::ChangeOption, "", Vec::new());
    }

    pub fn set_placing(&mut self, placing: i32) {
        if !(0..=2).contains(&placing) {
            return;
        }
        let mut t = self.current().clone();
        t.mode = placing as u8;
        self.edit(t, AllTagsStep::ChangePlacing, "", Vec::new());
    }

    pub fn end_typing(&mut self) {
        self.history.end_merge();
    }

    fn free_name(&self, base: &str, copy: bool, tier: Tier) -> String {
        for n in 1.. {
            let mut name = if copy {
                format!("{base} copy")
            } else {
                base.to_owned()
            };
            if n > 1 {
                name.push_str(&format!(" {n}"));
            }
            if !self.taken_in_tier(&name, tier, -1) {
                return name;
            }
        }
        unreachable!()
    }

    pub fn add_tag(&mut self, tier: Tier) {
        let mut t = AllTagsSetting::named(self.free_name("New tag", false, tier));
        t.tag.clear();
        t.mark.tier = tier;
        let mut items = self.tags().to_vec();
        let at = tier_end(&items, tier);
        items.insert(at, t);
        self.change(
            items,
            at as i32,
            AllTagsStep::NewTag,
            String::new(),
            Vec::new(),
        );
    }

    pub fn tier_clash(&self) -> Option<String> {
        let at = other_tier_clash(
            self.tags(),
            self.selection().max(0) as usize,
            same_name_ignoring_case,
        )?;
        Some(self.tags()[at].name.clone())
    }

    pub fn send_to_other_tier(
        &mut self,
        move_item: bool,
        clash: &ClashChoice,
        new_name: &str,
    ) -> bool {
        let sel = self.selection();
        if sel < 0 || (sel as usize) >= self.tags().len() {
            return false;
        }
        let mut items = self.tags().to_vec();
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
        self.change(
            items,
            at as i32,
            if move_item {
                AllTagsStep::MoveToTier
            } else {
                AllTagsStep::CopyToTier
            },
            String::new(),
            Vec::new(),
        );
        true
    }

    pub fn duplicate(&mut self) {
        if self.tags().is_empty() {
            return;
        }
        let mut t = self.current().clone();
        t.name = self.free_name(&t.name, true, t.mark.tier);
        t.mark.hidden = false;
        let mut items = self.tags().to_vec();
        let at = (self.selection() + 1) as usize;
        items.insert(at, t);
        self.change(
            items,
            at as i32,
            AllTagsStep::DuplicateTag,
            String::new(),
            Vec::new(),
        );
    }

    pub fn can_remove(&self) -> bool {
        if self.tags().len() <= 1 {
            return false;
        }
        self.current().tag.is_empty() || self.usable().len() > 1
    }

    pub fn remove(&mut self) -> bool {
        if !self.can_remove() {
            return false;
        }
        let mut items = self.tags().to_vec();
        let at = self.selection() as usize;
        items.remove(at);
        let next = at.min(items.len() - 1) as i32;
        self.change(
            items,
            next,
            AllTagsStep::DeleteTag,
            String::new(),
            Vec::new(),
        );
        true
    }

    fn replaces_last_usable(&self, other: usize) -> bool {
        !self.tags()[other].tag.is_empty()
            && self.current().tag.is_empty()
            && self.usable().len() <= 1
    }

    pub fn replace_named(&mut self, name: &str) {
        let mut items = self.tags().to_vec();
        let mut at = self.selection();
        if at < 0 || (at as usize) >= items.len() || name.is_empty() || self.read_only() {
            return;
        }
        let cur_tier = items[at as usize].mark.tier;
        for i in 0..items.len() {
            if i as i32 != at
                && items[i].mark.tier == cur_tier
                && same_name_ignoring_case(&items[i].name, name)
            {
                if self.replaces_last_usable(i) {
                    return;
                }
                items.remove(i);
                if (i as i32) < at {
                    at -= 1;
                }
                break;
            }
        }
        let renamed = vec![Renamed {
            from: items[at as usize].name.clone(),
            to: name.to_owned(),
        }];
        items[at as usize].name = name.to_owned();
        self.change(items, at, AllTagsStep::ReplaceTag, String::new(), renamed);
    }

    pub fn restore_defaults(&mut self) {
        let mut defaults = items_in(self.tags(), Tier::Project);
        defaults.extend(default_all_tags());
        mark_hidden(&mut defaults, same_name_ignoring_case);
        if defaults == self.tags() {
            return;
        }
        let name = self.current().name.clone();
        let mut choice = if (self.selection() as usize) < defaults.len() && self.selection() >= 0 {
            self.selection()
        } else {
            0
        };
        if defaults
            .get(choice as usize)
            .is_some_and(|t| t.name != name)
        {
            choice = defaults
                .iter()
                .position(|t| t.name == name)
                .map_or(0, |p| p as i32);
        }
        self.history.change(
            defaults,
            choice,
            AllTagsStep::RestoreDefaults as i32,
            String::new(),
            Vec::new(),
        );
    }

    pub fn undo_all(&mut self) -> bool {
        self.history.undo_all(AllTagsStep::UndoAll as i32)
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
}

pub fn all_tags_change_options() -> &'static [&'static str; 8] {
    &[
        "Add",
        "Insert",
        "Multiply",
        "Multiply+",
        "Gradient text increasing",
        "Gradient text decreasing",
        "Gradient line increasing",
        "Gradient line decreasing",
    ]
}

pub fn all_tags_change_options_help() -> &'static str {
    concat!(
        "Tag change options:\n",
        "Set - inserts the tag at the cursor position for one line,\n",
        "or at the start for multiple lines.\n",
        "Add - changes all tags by adding the slider value.\n",
        "Multiply - multiplies the slider value by the selected line number;\n",
        "the first line is not changed.\n",
        "Gradient - inserts a tag at each character or in each selected line,\n",
        "increasing or decreasing the value."
    )
}
