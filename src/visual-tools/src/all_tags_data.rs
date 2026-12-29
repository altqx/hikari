use crate::format::is_blank;
use crate::tiers::{EditableItem, EditionSteps, Tier, TierMark, TieredEdition, TieredItem};
use crate::transform::{getfloat, to_double};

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

pub fn default_all_tags() -> Vec<AllTagsSetting> {
    [
        ("blur", "blur", [0.0, 100.0, 0.0, 0.5], 1, 0, 1, 1),
        ("border", "bord", [0.0, 50.0, 0.0, 1.0], 1, 0, 0, 1),
        ("blur edge", "be", [0.0, 100.0, 0.0, 1.0], 1, 0, 1, 1),
        ("alpha", "alpha", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 1),
        ("1a", "1a", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 1),
        ("3a", "3a", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 1),
        ("4a", "4a", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 1),
        ("color1", "1c", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 3),
        ("color3", "3c", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 3),
        ("color4", "4c", [0.0, 255.0, 0.0, 1.0], 0, 0, 1, 3),
        ("fading", "fad", [0.0, 2000.0, 0.0, 5.0], 0, 1, 1, 2),
        ("fax", "fax", [-10.0, 10.0, 0.0, 0.01], 3, 0, 0, 1),
        ("fay", "fay", [-10.0, 10.0, 0.0, 0.01], 3, 0, 0, 1),
        ("font size", "fs", [20.0, 300.0, 70.0, 1.0], 1, 0, 0, 1),
        ("spacing", "fsp", [-100.0, 100.0, 0.0, 1.0], 1, 0, 1, 1),
        ("shadow", "shad", [0.0, 80.0, 0.0, 1.0], 1, 0, 0, 1),
        ("xborder", "xbord", [0.0, 80.0, 0.0, 1.0], 1, 0, 0, 1),
        ("yborder", "ybord", [0.0, 80.0, 0.0, 1.0], 1, 0, 0, 1),
        ("xshadow", "xshad", [-80.0, 80.0, 0.0, 1.0], 1, 0, 0, 1),
        ("yshadow", "yshad", [-80.0, 80.0, 0.0, 1.0], 1, 0, 0, 1),
        ("position", "pos", [0.0, 100.0, 0.0, 0.1], 3, 1, 2, 2),
        ("tanimation", "t", [0.0, 9999.0, 0.0, 10.0], 0, 1, 1, 2),
    ]
    .into_iter()
    .map(
        |(
            name,
            tag,
            [range_min, range_max, value, step],
            digits_after_dot,
            mode,
            tag_mode,
            num_of_values,
        )| AllTagsSetting {
            name: name.to_owned(),
            tag: tag.to_owned(),
            range_min,
            range_max,
            step,
            values: [value, 0.0, 0.0, 0.0],
            mode,
            digits_after_dot,
            num_of_values,
            tag_mode,
            mark: TierMark::default(),
        },
    )
    .collect()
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

fn usable_count(all: &[AllTagsSetting]) -> usize {
    all.iter().filter(|t| !t.tag.is_empty()).count()
}

impl EditableItem for AllTagsSetting {
    const STEPS: EditionSteps = EditionSteps {
        duplicate: AllTagsStep::DuplicateTag as i32,
        delete: AllTagsStep::DeleteTag as i32,
        restore_defaults: AllTagsStep::RestoreDefaults as i32,
        undo_all: AllTagsStep::UndoAll as i32,
        copy_to_tier: AllTagsStep::CopyToTier as i32,
        move_to_tier: AllTagsStep::MoveToTier as i32,
    };

    fn may_remove(&self, all: &[Self]) -> bool {
        self.tag.is_empty() || usable_count(all) > 1
    }
}

pub type AllTagsEdition = TieredEdition<AllTagsSetting>;

impl AllTagsEdition {
    pub fn tags(&self) -> &[AllTagsSetting] {
        self.items()
    }

    pub fn usable(&self) -> Vec<AllTagsSetting> {
        self.tags()
            .iter()
            .filter(|t| !t.tag.is_empty())
            .cloned()
            .collect()
    }

    pub fn set_name(&mut self, name: &str, taken: Option<&mut String>) -> AllTagsCheck {
        if name.is_empty() || is_all_blank(name) {
            return AllTagsCheck::Empty;
        }
        if name.contains([',', '\r', '\n']) {
            return AllTagsCheck::Separator;
        }
        if let Some(other) = self.other_named(name) {
            if let Some(out) = taken {
                *out = self.tags()[other].name.clone();
            }
            return if self.replaces_last_usable(other) {
                AllTagsCheck::TakenLastUsable
            } else {
                AllTagsCheck::Taken
            };
        }
        self.rename(name, AllTagsStep::Rename as i32);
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
        self.edit(t, AllTagsStep::EditTag as i32, "tag", Vec::new());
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
            self.edit(t, AllTagsStep::EditDecimals as i32, "digits", Vec::new());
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
                self.edit(t, step as i32, key, Vec::new());
                AllTagsCheck::Ok
            }
            _ => {
                let at = (field as i32 - AllTagsNumber::Value0 as i32) as usize;
                t.values[at] = v;
                let key = format!("value{at}");
                self.edit(t, AllTagsStep::EditValue as i32, &key, Vec::new());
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
        self.edit(t, AllTagsStep::EditCount as i32, "", Vec::new());
    }

    pub fn set_change_option(&mut self, option: i32) {
        if !(PASTE_ADD..=PASTE_GRADIENT_LINE_DECREASE).contains(&option) {
            return;
        }
        let mut t = self.current().clone();
        t.tag_mode = option;
        self.edit(t, AllTagsStep::ChangeOption as i32, "", Vec::new());
    }

    pub fn set_placing(&mut self, placing: i32) {
        if !(0..=2).contains(&placing) {
            return;
        }
        let mut t = self.current().clone();
        t.mode = placing as u8;
        self.edit(t, AllTagsStep::ChangePlacing as i32, "", Vec::new());
    }

    pub fn add_tag(&mut self, tier: Tier) {
        let mut t = AllTagsSetting::named(self.free_name("New tag", false, tier));
        t.tag.clear();
        t.mark.tier = tier;
        self.add(t, AllTagsStep::NewTag as i32);
    }

    fn replaces_last_usable(&self, other: usize) -> bool {
        !self.tags()[other].tag.is_empty()
            && self.current().tag.is_empty()
            && usable_count(self.tags()) <= 1
    }

    pub fn replace_named(&mut self, name: &str) {
        if self
            .other_named(name)
            .is_some_and(|other| self.replaces_last_usable(other))
        {
            return;
        }
        self.replace_other_named(name, AllTagsStep::ReplaceTag as i32);
    }

    pub fn restore_defaults(&mut self) {
        self.restore(default_all_tags());
    }
}
