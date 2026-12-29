use crate::format::{is_blank, strtok};
use crate::tiers::{EditableItem, EditionSteps, Tier, TierMark, TieredEdition, TieredItem};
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

fn trim_start_blank(text: &str) -> &str {
    text.trim_start_matches(is_blank)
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
        let Ok(mode_val) = trim_start_blank(parts[2]).parse::<i64>() else {
            continue;
        };
        let Ok(scaling_val) = trim_start_blank(parts[3]).parse::<i64>() else {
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

pub fn shape_list_choices(presets: &[ShapePreset]) -> Vec<String> {
    let mut list = Vec::with_capacity(presets.len() + 2);
    list.push("Choose".to_owned());
    for p in presets {
        list.push(p.name.clone());
    }
    list.push("Edit".to_owned());
    list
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

impl EditableItem for ShapePreset {
    const STEPS: EditionSteps = EditionSteps {
        duplicate: ShapesStep::DuplicateShape as i32,
        delete: ShapesStep::DeleteShape as i32,
        restore_defaults: ShapesStep::RestoreDefaults as i32,
        undo_all: ShapesStep::UndoAll as i32,
        copy_to_tier: ShapesStep::CopyToTier as i32,
        move_to_tier: ShapesStep::MoveToTier as i32,
    };

    fn copy_stem(name: &str, suffix: &str) -> String {
        let suffix_len = suffix.encode_utf16().count();
        let mut stem = name.to_owned();
        if stem.encode_utf16().count() + suffix_len > ShapesEdition::NAME_MAX_LENGTH {
            let keep = ShapesEdition::NAME_MAX_LENGTH
                .saturating_sub(suffix_len)
                .max(1);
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
        stem
    }
}

pub type ShapesEdition = TieredEdition<ShapePreset>;

impl ShapesEdition {
    pub const NAME_MAX_LENGTH: usize = 20;

    pub fn presets(&self) -> &[ShapePreset] {
        self.items()
    }

    pub fn set_name(&mut self, name: &str, taken: Option<&mut String>) -> ShapeNameCheck {
        if name.is_empty() || blank(name) {
            return ShapeNameCheck::Empty;
        }
        if name.contains([';', '\r', '\n']) {
            return ShapeNameCheck::Separator;
        }
        if let Some(other) = self.other_named(name) {
            if let Some(out) = taken {
                *out = self.presets()[other].name.clone();
            }
            return ShapeNameCheck::Taken;
        }
        self.rename(name, ShapesStep::Rename as i32);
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
        self.edit(p, ShapesStep::EditDrawing as i32, "shape", Vec::new());
        true
    }

    pub fn set_mode(&mut self, mode: i32) {
        if !(ShapePreset::SEPARATE_SCALE_XY..=ShapePreset::ONLY_SCALE_X).contains(&mode) {
            return;
        }
        let mut p = self.current().clone();
        p.mode = mode;
        self.edit(p, ShapesStep::ChangeScaling as i32, "", Vec::new());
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
        self.add(p, ShapesStep::NewShape as i32);
    }

    pub fn take_from_line(&mut self, line_text: &str) -> bool {
        let Some(shape) = last_drawing(line_text) else {
            return false;
        };
        let mut p = self.current().clone();
        p.shape = shape;
        self.edit(p, ShapesStep::TakeFromLine as i32, "", Vec::new());
        true
    }

    pub fn replace_named(&mut self, name: &str) {
        self.replace_other_named(name, ShapesStep::ReplaceShape as i32);
    }

    pub fn restore_defaults(&mut self, mine: Vec<ShapePreset>) {
        self.restore(mine);
    }
}
