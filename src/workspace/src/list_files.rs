use crate::file_write_queue::FileWriteQueue;
use crate::toml_file::{format_toml_file, parse_toml_file};
use hikari_settings::{
    Conversion, FileProblem, FileState, FolderLock, ParseFailure, convert_once, load_owned_file,
    read_owned_file, resolve_in_project, write_file_atomically,
};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

const FROM_CURSOR_NAMES: &[&str] = &["widthAndHeight", "keepAspectRatio", "widthOnly"];
const SCALING_NAMES: &[&str] = &["points", "scale"];
const PLACING_NAMES: &[&str] = &["cursor", "textStart", "clipAnimation"];
const CHANGE_NAMES: &[&str] = &[
    "add",
    "set",
    "multiply",
    "multiplyAdd",
    "gradientCharsUp",
    "gradientCharsDown",
    "gradientLinesUp",
    "gradientLinesDown",
];
const MAX_BYTE: i64 = 255;

/// Schema description for a versioned TOML list file (`shapes.toml`, `tags.toml`, `fonts.toml`).
#[derive(Clone, Copy)]
pub struct ListFormat {
    pub array: &'static str,
    pub name: &'static str,
    pub keys: &'static [&'static str],
    pub check: fn(&str, &[toml::Value]) -> Option<ParseFailure>,
}

/// Serializes `items` under `format.array` as a versioned TOML file.
pub fn list_file_text(format: &ListFormat, items: Vec<toml::Value>) -> String {
    let mut table = toml::Table::new();
    table.insert(format.array.to_owned(), toml::Value::Array(items));
    format_toml_file(&table, ListFile::VERSION)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeListItem {
    pub name: String,
    pub shape: String,
    pub mode: i32,
    pub scaling_mode: i32,
}

impl ShapeListItem {
    pub const SEPARATE_SCALE_XY: i32 = 0;
    pub const BOTH_SCALE_X: i32 = 1;
    pub const ONLY_SCALE_X: i32 = 2;
    pub const CHANGE_POINTS: i32 = 0;
    pub const CHANGE_SCALE: i32 = 1;
}

#[derive(Debug, Clone, PartialEq)]
pub struct TagListItem {
    pub name: String,
    pub tag: String,
    pub range_min: f32,
    pub range_max: f32,
    pub step: f32,
    pub values: [f32; 4],
    pub digits_after_dot: u8,
    pub mode: u8,
    pub tag_mode: i32,
    pub num_of_values: u8,
}

impl Default for TagListItem {
    fn default() -> Self {
        Self {
            name: String::new(),
            tag: String::new(),
            range_min: 0.0,
            range_max: 0.0,
            step: 0.0,
            values: [0.0; 4],
            digits_after_dot: 0,
            mode: 0,
            tag_mode: 0,
            num_of_values: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontCatalogItem {
    pub name: String,
    pub fonts: Vec<String>,
}

fn f32_to_toml_float(value: f32) -> toml::Value {
    let text = format!("{value}");
    let parsed = text.parse::<f64>().unwrap_or(f64::from(value));
    toml::Value::Float(parsed)
}

fn put_choice(item: &mut toml::Table, key: &str, value: i32, names: &[&str]) {
    let val = if value >= 0 && (value as usize) < names.len() {
        toml::Value::String(names[value as usize].to_owned())
    } else {
        toml::Value::Integer(i64::from(value))
    };
    item.insert(key.to_owned(), val);
}

fn find_top_level_key_line(source: &str, key: &str) -> usize {
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix(key)
            && rest.trim_start().starts_with('=')
        {
            return idx + 1;
        }
    }
    0
}

fn find_array_field_line(source: &str, array: &str, item_index: usize, key: Option<&str>) -> usize {
    let header = format!("[[{array}]]");
    let mut seen = 0usize;
    let mut in_item = false;
    let mut header_line = 0usize;
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed == header {
            if seen == item_index {
                in_item = true;
                header_line = idx + 1;
                if key.is_none() {
                    return header_line;
                }
            } else if in_item {
                break;
            }
            seen += 1;
            continue;
        }
        if in_item {
            if trimmed.starts_with('[') {
                break;
            }
            if let Some(k) = key
                && let Some(rest) = trimmed.strip_prefix(k)
                && rest.trim_start().starts_with('=')
            {
                return idx + 1;
            }
        }
    }
    header_line
}

struct Fields<'a> {
    item: &'a toml::Table,
    source: &'a str,
    array: &'static str,
    index: usize,
    failure: Option<ParseFailure>,
}

impl<'a> Fields<'a> {
    fn new(item: &'a toml::Table, source: &'a str, array: &'static str, index: usize) -> Self {
        Self {
            item,
            source,
            array,
            index,
            failure: None,
        }
    }

    fn fail(&mut self, key: &str, what: &str) {
        if self.failure.is_some() {
            return;
        }
        let line = find_array_field_line(self.source, self.array, self.index, Some(key));
        self.failure = Some(ParseFailure {
            line,
            column: 0,
            message: format!("{} {}: \"{key}\" {what}.", self.array, self.index + 1),
        });
    }

    fn text(&mut self, key: &str) -> String {
        if self.failure.is_some() {
            return String::new();
        }
        let Some(node) = self.item.get(key) else {
            return String::new();
        };
        if let Some(s) = node.as_str() {
            return s.to_owned();
        }
        self.fail(key, "is not text");
        String::new()
    }

    fn real_node(&mut self, node: Option<&toml::Value>, key: &str, fallback: f32) -> f32 {
        if self.failure.is_some() {
            return fallback;
        }
        let Some(node) = node else {
            return fallback;
        };
        if let Some(f) = node.as_float() {
            return f as f32;
        }
        if let Some(i) = node.as_integer() {
            return i as f32;
        }
        self.fail(key, "is not a number");
        fallback
    }

    fn real(&mut self, key: &str, fallback: f32) -> f32 {
        self.real_node(self.item.get(key), key, fallback)
    }

    fn whole(&mut self, key: &str, fallback: i64, min: i64, max: i64) -> i64 {
        if self.failure.is_some() {
            return fallback;
        }
        let Some(node) = self.item.get(key) else {
            return fallback;
        };
        if let Some(i) = node.as_integer()
            && (min..=max).contains(&i)
        {
            return i;
        }
        self.fail(key, &format!("is not a whole number from {min} to {max}"));
        fallback
    }

    fn choice(&mut self, key: &str, fallback: i64, names: &[&str], min: i64, max: i64) -> i64 {
        if self.failure.is_some() {
            return fallback;
        }
        let Some(node) = self.item.get(key) else {
            return fallback;
        };
        if let Some(s) = node.as_str() {
            if let Some(pos) = names.iter().position(|&n| n == s) {
                return pos as i64;
            }
            let known: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
            self.fail(key, &format!("is not one of {}", known.join(", ")));
            return fallback;
        }
        self.whole(key, fallback, min, max)
    }

    fn array(&mut self, key: &str) -> Option<&'a [toml::Value]> {
        if self.failure.is_some() {
            return None;
        }
        let node = self.item.get(key)?;
        if let Some(arr) = node.as_array() {
            return Some(arr.as_slice());
        }
        self.fail(key, "is not a list");
        None
    }
}

fn read_items<T>(
    source: &str,
    items: &[toml::Value],
    array: &'static str,
    mut read: impl FnMut(&mut Fields<'_>) -> T,
) -> Result<Vec<T>, ParseFailure> {
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let Some(table) = item.as_table() else {
            return Err(ParseFailure {
                line: find_array_field_line(source, array, i, None),
                column: 0,
                message: format!("{array} {} is not a table.", i + 1),
            });
        };
        let mut fields = Fields::new(table, source, array, i);
        let value = read(&mut fields);
        if let Some(failure) = fields.failure {
            return Err(failure);
        }
        out.push(value);
    }
    Ok(out)
}

pub static SHAPES_FORMAT: ListFormat = ListFormat {
    array: "shape",
    name: "name",
    keys: &["name", "drawing", "fromCursor", "scaling"],
    check: |source, items| shapes_from_toml_with_source(source, items).err(),
};

fn shapes_from_toml_with_source(
    source: &str,
    items: &[toml::Value],
) -> Result<Vec<ShapeListItem>, ParseFailure> {
    read_items(source, items, "shape", |f| ShapeListItem {
        name: f.text("name"),
        shape: f.text("drawing"),
        mode: f.choice("fromCursor", 0, FROM_CURSOR_NAMES, 0, MAX_BYTE) as i32,
        scaling_mode: f.choice("scaling", 0, SCALING_NAMES, 0, MAX_BYTE) as i32,
    })
}

pub fn shapes_from_toml(items: &[toml::Value]) -> Result<Vec<ShapeListItem>, ParseFailure> {
    shapes_from_toml_with_source("", items)
}

pub fn shapes_to_toml(shapes: &[ShapeListItem]) -> Vec<toml::Value> {
    shapes
        .iter()
        .map(|shape| {
            let mut item = toml::Table::new();
            item.insert(
                String::from("name"),
                toml::Value::String(shape.name.clone()),
            );
            item.insert(
                String::from("drawing"),
                toml::Value::String(shape.shape.clone()),
            );
            put_choice(&mut item, "fromCursor", shape.mode, FROM_CURSOR_NAMES);
            put_choice(&mut item, "scaling", shape.scaling_mode, SCALING_NAMES);
            toml::Value::Table(item)
        })
        .collect()
}

pub static TAGS_FORMAT: ListFormat = ListFormat {
    array: "tag",
    name: "name",
    keys: &[
        "name", "tag", "min", "max", "step", "decimals", "values", "placing", "change",
    ],
    check: |source, items| tags_from_toml_with_source(source, items).err(),
};

fn tags_from_toml_with_source(
    source: &str,
    items: &[toml::Value],
) -> Result<Vec<TagListItem>, ParseFailure> {
    read_items(source, items, "tag", |f| {
        let mut tag = TagListItem {
            name: f.text("name"),
            tag: f.text("tag"),
            ..TagListItem::default()
        };
        tag.range_min = f.real("min", tag.range_min);
        tag.range_max = f.real("max", tag.range_max);
        tag.step = f.real("step", tag.step);
        tag.digits_after_dot = f.whole("decimals", 0, 0, MAX_BYTE) as u8;
        if let Some(values) = f.array("values") {
            if values.is_empty() || values.len() > tag.values.len() {
                f.fail("values", "does not hold 1 to 4 numbers");
            } else {
                for (i, v) in values.iter().enumerate() {
                    tag.values[i] = f.real_node(Some(v), "values", 0.0);
                }
                tag.num_of_values = values.len().clamp(1, tag.values.len()) as u8;
            }
        }
        tag.mode = f.choice("placing", 0, PLACING_NAMES, 0, MAX_BYTE) as u8;
        tag.tag_mode = f.choice(
            "change",
            0,
            CHANGE_NAMES,
            i64::from(i32::MIN),
            i64::from(i32::MAX),
        ) as i32;
        tag
    })
}

pub fn tags_from_toml(items: &[toml::Value]) -> Result<Vec<TagListItem>, ParseFailure> {
    tags_from_toml_with_source("", items)
}

pub fn tags_to_toml(tags: &[TagListItem]) -> Vec<toml::Value> {
    tags.iter()
        .map(|tag| {
            let mut item = toml::Table::new();
            item.insert(String::from("name"), toml::Value::String(tag.name.clone()));
            item.insert(String::from("tag"), toml::Value::String(tag.tag.clone()));
            item.insert(String::from("min"), f32_to_toml_float(tag.range_min));
            item.insert(String::from("max"), f32_to_toml_float(tag.range_max));
            item.insert(String::from("step"), f32_to_toml_float(tag.step));
            item.insert(
                String::from("decimals"),
                toml::Value::Integer(i64::from(tag.digits_after_dot)),
            );
            let count = (tag.num_of_values as usize).clamp(1, tag.values.len());
            let values = tag.values[..count]
                .iter()
                .map(|&v| f32_to_toml_float(v))
                .collect();
            item.insert(String::from("values"), toml::Value::Array(values));
            put_choice(&mut item, "placing", i32::from(tag.mode), PLACING_NAMES);
            put_choice(&mut item, "change", tag.tag_mode, CHANGE_NAMES);
            toml::Value::Table(item)
        })
        .collect()
}

pub static FONT_CATALOGS_FORMAT: ListFormat = ListFormat {
    array: "catalog",
    name: "name",
    keys: &["name", "fonts"],
    check: |source, items| font_catalogs_from_toml_with_source(source, items).err(),
};

fn font_catalogs_from_toml_with_source(
    source: &str,
    items: &[toml::Value],
) -> Result<Vec<FontCatalogItem>, ParseFailure> {
    read_items(source, items, "catalog", |f| {
        let mut catalog = FontCatalogItem {
            name: f.text("name"),
            fonts: Vec::new(),
        };
        if let Some(fonts) = f.array("fonts") {
            for font in fonts {
                let Some(name) = font.as_str() else {
                    f.fail("fonts", "holds something that is not text");
                    break;
                };
                if !catalog.fonts.iter().any(|existing| existing == name) {
                    catalog.fonts.push(name.to_owned());
                }
            }
        }
        catalog
    })
}

pub fn font_catalogs_from_toml(
    items: &[toml::Value],
) -> Result<Vec<FontCatalogItem>, ParseFailure> {
    font_catalogs_from_toml_with_source("", items)
}

pub fn font_catalogs_to_toml(catalogs: &[FontCatalogItem]) -> Vec<toml::Value> {
    catalogs
        .iter()
        .map(|catalog| {
            let mut item = toml::Table::new();
            item.insert(
                String::from("name"),
                toml::Value::String(catalog.name.clone()),
            );
            let fonts = catalog
                .fonts
                .iter()
                .cloned()
                .map(toml::Value::String)
                .collect();
            item.insert(String::from("fonts"), toml::Value::Array(fonts));
            toml::Value::Table(item)
        })
        .collect()
}

pub fn font_catalogs_from_text(text: &str) -> Option<Vec<FontCatalogItem>> {
    let table = parse_toml_file(text, ListFile::VERSION).ok()?;
    let Some(items) = table.get(FONT_CATALOGS_FORMAT.array) else {
        return Some(Vec::new());
    };
    let arr = items.as_array()?;
    font_catalogs_from_toml(arr).ok()
}

fn legacy_tool_text(path: &Path) -> Option<String> {
    let mut text = read_owned_file(path)?;
    if let Some(stripped) = text.strip_prefix('\u{FEFF}') {
        text = stripped.to_owned();
    }
    #[cfg(windows)]
    {
        text = text.replace("\r\n", "\n");
    }
    Some(text)
}

fn strtok(text: &str, delim: char) -> Vec<&str> {
    text.split(delim).filter(|part| !part.is_empty()).collect()
}

pub fn parse_legacy_shapes(text: &str) -> Vec<ShapeListItem> {
    let mut shapes = Vec::new();
    for line in strtok(text, '\n') {
        let line = line.trim_end_matches('\r');
        let Some(rest) = line.strip_prefix("Shape: ") else {
            continue;
        };
        let parts = strtok(rest, ';');
        if parts.len() < 4 {
            continue;
        }
        let Ok(mode) = parts[2].trim().parse::<i64>() else {
            continue;
        };
        let Ok(scaling) = parts[3].trim().parse::<i64>() else {
            continue;
        };
        shapes.push(ShapeListItem {
            name: parts[0].to_owned(),
            shape: parts[1].trim_start().to_owned(),
            mode: i32::from(mode as u8),
            scaling_mode: i32::from(scaling as u8),
        });
    }
    shapes
}

pub fn default_shape_list_items() -> Vec<ShapeListItem> {
    parse_legacy_shapes(
        "Shape: rectangle; m 0 0 l 100 0 100 100 0 100; 0; 0\n\
         Shape: circle; m -100 -100 b -45 -155 45 -155 100 -100 b 155 -45 155 45 100 100 b 46 155 -45 155 -100 100 b -155 45 -155 -45 -100 -100; 1; 0\n\
         Shape: rounded square 1; m -100 -25 b -100 -92 -92 -100 -25 -100 l 25 -100 b 92 -100 100 -92 100 -25 l 100 25 b 100 92 92 100 25 100 l -25 100 b -92 100 -100 92 -100 25 l -100 -25; 1; 0\n\
         Shape: rounded square 2; m -100 -60 b -100 -92 -92 -100 -60 -100 l 60 -100 b 92 -100 100 -92 100 -60 l 100 60 b 100 92 92 100 60 100 l -60 100 b -92 100 -100 92 -100 60 l -100 -60; 1; 0\n\
         Shape: rounded square 3; m -100 -85 b -100 -96 -96 -100 -85 -100 l 85 -100 b 96 -100 100 -96 100 -85 l 100 85 b 100 96 96 100 85 100 l -85 100 b -96 100 -100 96 -100 85 l -100 -85; 1; 0\n",
    )
}

pub fn read_legacy_shapes(path: &Path) -> Option<Vec<ShapeListItem>> {
    Some(parse_legacy_shapes(&legacy_tool_text(path)?))
}

pub fn parse_legacy_tags(text: &str) -> Vec<TagListItem> {
    let settings = if text.starts_with("HYDRA2.0") {
        text
    } else {
        DEFAULT_ALL_TAGS_TEXT
    };
    let mut tags = Vec::new();
    for line in strtok(settings, '\n').into_iter().skip(1) {
        let line = line.trim_end_matches('\r');
        let Some(rest) = line.strip_prefix("Tag: ") else {
            continue;
        };
        let fields = strtok(rest, ',');
        if fields.len() < 9 {
            continue;
        }
        let Ok(range_min) = fields[2].trim().parse::<f64>() else {
            continue;
        };
        let Ok(range_max) = fields[3].trim().parse::<f64>() else {
            continue;
        };
        let Ok(v0) = fields[4].trim().parse::<f64>() else {
            continue;
        };
        let Ok(step) = fields[5].trim().parse::<f64>() else {
            continue;
        };
        let mut item = TagListItem {
            name: fields[0].to_owned(),
            tag: fields[1].trim_start().to_owned(),
            range_min: range_min as f32,
            range_max: range_max as f32,
            step: step as f32,
            values: [v0 as f32, 0.0, 0.0, 0.0],
            digits_after_dot: parse_leading_i32(fields[6].trim_start()) as u8,
            mode: parse_leading_i32(fields[7].trim_start()) as u8,
            tag_mode: parse_leading_i32(fields[8].trim_start()),
            num_of_values: 1,
        };
        for (idx, field) in fields[9..].iter().enumerate() {
            if idx + 1 < 4
                && let Ok(val) = field.trim().parse::<f64>()
            {
                item.values[idx + 1] = val as f32;
                item.num_of_values = (idx + 2) as u8;
            }
        }
        tags.push(item);
    }
    tags
}

const DEFAULT_ALL_TAGS_TEXT: &str = concat!(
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
);

fn parse_leading_i32(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut end = 0;
    if bytes.first().is_some_and(|&b| b == b'+' || b == b'-') {
        end = 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    s[..end].parse::<i32>().unwrap_or(0)
}

pub fn default_tag_list_items() -> Vec<TagListItem> {
    parse_legacy_tags(DEFAULT_ALL_TAGS_TEXT)
}

pub fn read_legacy_tags(path: &Path) -> Option<Vec<TagListItem>> {
    Some(parse_legacy_tags(&legacy_tool_text(path)?))
}

pub fn parse_legacy_font_catalogs(text: &str) -> Vec<FontCatalogItem> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut out: Vec<FontCatalogItem> = Vec::new();
    let mut in_block = false;
    let mut current = 0usize;
    for raw in text.split('\n') {
        if raw.is_empty() {
            continue;
        }
        let line = raw.trim_end_matches([' ', '\t', '\r']);
        if line.ends_with('{') && !line.starts_with('\t') {
            in_block = true;
            let name = line.rfind('=').map(|eq| &line[..eq]).unwrap_or("");
            if let Some(pos) = out.iter().position(|c| c.name == name) {
                current = pos;
            } else {
                current = out.len();
                out.push(FontCatalogItem {
                    name: name.to_owned(),
                    fonts: Vec::new(),
                });
            }
            continue;
        }
        if !in_block {
            continue;
        }
        if line == "}" {
            in_block = false;
            continue;
        }
        let font = line.trim_start_matches([' ', '\t', '\r']);
        if !font.is_empty() && !out[current].fonts.iter().any(|f| f == font) {
            out[current].fonts.push(font.to_owned());
        }
    }
    out
}

pub fn read_legacy_font_catalogs(path: &Path) -> Option<Vec<FontCatalogItem>> {
    let text = read_owned_file(path)?;
    let mut out = parse_legacy_font_catalogs(&text);
    out.retain(|c| !c.name.is_empty());
    Some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListWrite {
    Written,
    Waiting,
    Failed,
}

pub type ConvertFn = Arc<dyn Fn(&Path) -> Option<Vec<toml::Value>> + Send + Sync>;
pub type ConvertedFn = Arc<dyn Fn(&Path, &Path) + Send + Sync>;
pub type ProblemFn = Arc<dyn Fn(&FileProblem) + Send + Sync>;
pub type WrittenFn = Arc<dyn Fn(ListWrite) + Send + Sync>;
pub type UnsavedFn = Arc<dyn Fn(&Path) + Send + Sync>;

#[derive(Default, Clone)]
pub struct ListReport {
    pub converted: Option<ConvertedFn>,
    pub problem: Option<ProblemFn>,
    pub replaced: Option<ProblemFn>,
    /// Called once when an edit fails to save or stays blocked by the folder lock, and again only after a save worked.
    pub unsaved: Option<UnsavedFn>,
}

#[derive(Clone)]
struct Disk {
    path: PathBuf,
    legacy: Option<PathBuf>,
    format: &'static ListFormat,
    convert: Option<ConvertFn>,
    lock_timeout: Duration,
    project: Option<PathBuf>,
}

impl Disk {
    /// This file where it really is; `None` for a project's file that a link takes out of the project.
    fn resolved(&self) -> Option<Self> {
        let path = match &self.project {
            Some(root) => resolve_in_project(root, &self.path).ok()?,
            None => self.path.clone(),
        };
        Some(Self {
            path,
            ..self.clone()
        })
    }

    fn parse(&self, text: &str) -> Result<toml::Table, ParseFailure> {
        let table = parse_toml_file(text, ListFile::VERSION)?;
        if let Some(node) = table.get(self.format.array) {
            let Some(items) = node.as_array() else {
                return Err(ParseFailure {
                    line: find_top_level_key_line(text, self.format.array),
                    column: 0,
                    message: format!("\"{}\" is not a list.", self.format.array),
                });
            };
            if let Some(failure) = (self.format.check)(text, items) {
                return Err(failure);
            }
        }
        Ok(table)
    }

    fn merged(&self, mut items: Vec<toml::Value>, mut on_disk: toml::Table) -> toml::Table {
        let mut before: BTreeMap<String, Vec<toml::Table>> = BTreeMap::new();
        if let Some(old) = on_disk
            .get(self.format.array)
            .and_then(toml::Value::as_array)
        {
            for node in old {
                if let Some(table) = node.as_table() {
                    let name = table
                        .get(self.format.name)
                        .and_then(toml::Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    before.entry(name).or_default().push(table.clone());
                }
            }
        }
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for node in &mut items {
            let Some(item) = node.as_table_mut() else {
                continue;
            };
            let name = item
                .get(self.format.name)
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .to_owned();
            let k = {
                let count = seen.entry(name.clone()).or_insert(0);
                let current = *count;
                *count += 1;
                current
            };
            if let Some(prev_list) = before.get(&name)
                && let Some(prev) = prev_list.get(k)
            {
                for (key, value) in prev {
                    if !self.format.keys.contains(&key.as_str()) && !item.contains_key(key) {
                        item.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        on_disk.insert(self.format.array.to_owned(), toml::Value::Array(items));
        on_disk
    }

    fn lock_folder(&self) -> io::Result<Option<FolderLock>> {
        let folder = self.path.parent().unwrap_or_else(|| Path::new("."));
        let deadline = Instant::now() + self.lock_timeout;
        loop {
            let lock = FolderLock::try_lock(folder)?;
            if lock.is_some() || Instant::now() >= deadline {
                return Ok(lock);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[derive(Clone)]
struct FileMetaState {
    converted: Option<Vec<toml::Value>>,
    deferred: bool,
    writable: bool,
    reported_unreadable: bool,
}

impl Default for FileMetaState {
    fn default() -> Self {
        Self {
            converted: None,
            deferred: false,
            writable: true,
            reported_unreadable: false,
        }
    }
}

enum Event {
    Converted,
    Problem(FileProblem),
    Replaced(FileProblem),
}

struct Attempt {
    items: Vec<toml::Value>,
    state: FileMetaState,
    events: Vec<Event>,
    result: ListWrite,
}

struct ListState {
    disk: Disk,
    meta: FileMetaState,
    pending: Option<Vec<toml::Value>>,
    bg_in_flight: bool,
    sync_owner: Option<thread::ThreadId>,
    write_here_depth: usize,
    retry_queued: bool,
    retry_delay: Duration,
    blocked_since: Option<Instant>,
    unsaved_reported: bool,
    unsaved_report_delay: Duration,
    queue: Option<Arc<FileWriteQueue>>,
    written: Option<WrittenFn>,
}

/// Manages a versioned TOML list file with one-time legacy conversion, unknown-key preservation,
/// folder-lock deferral, and optional background writes through [`FileWriteQueue`].
pub struct ListFile {
    state: Mutex<ListState>,
    sync_done: Condvar,
    report: ListReport,
    retry_stop: Arc<(Mutex<bool>, Condvar)>,
}

impl ListState {
    fn should_report_unsaved(&mut self, result: ListWrite) -> bool {
        let unsaved = match result {
            ListWrite::Written => {
                self.blocked_since = None;
                self.unsaved_reported = false;
                false
            }
            ListWrite::Waiting => {
                let since = *self.blocked_since.get_or_insert_with(Instant::now);
                since.elapsed() >= self.unsaved_report_delay
            }
            ListWrite::Failed => self.meta.writable,
        };
        unsaved && !std::mem::replace(&mut self.unsaved_reported, true)
    }
}

struct WriteHereGuard<'a>(&'a ListFile);

impl<'a> WriteHereGuard<'a> {
    fn enter(file: &'a ListFile) -> Self {
        let mut st = file.state.lock().unwrap_or_else(|e| e.into_inner());
        st.write_here_depth += 1;
        Self(file)
    }
}

impl Drop for WriteHereGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        st.write_here_depth = st.write_here_depth.saturating_sub(1);
    }
}

struct SyncInFlightGuard<'a> {
    file: &'a ListFile,
    previous: Option<thread::ThreadId>,
}

impl Drop for SyncInFlightGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.file.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sync_owner = self.previous;
        if st.sync_owner.is_none() {
            self.file.sync_done.notify_all();
        }
    }
}

impl Drop for ListFile {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.retry_stop;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_all();
    }
}

impl ListFile {
    pub const VERSION: i64 = 1;

    pub fn new(
        path: impl Into<PathBuf>,
        legacy: Option<PathBuf>,
        format: &'static ListFormat,
        convert: Option<ConvertFn>,
        report: ListReport,
    ) -> Arc<Self> {
        Self::over(
            Disk {
                path: path.into(),
                legacy,
                format,
                convert,
                lock_timeout: Duration::from_millis(100),
                project: None,
            },
            report,
        )
    }

    /// A list the project at `root` keeps at `path`, never read or written outside that project.
    pub fn in_project(
        root: impl Into<PathBuf>,
        path: impl Into<PathBuf>,
        format: &'static ListFormat,
        report: ListReport,
    ) -> Arc<Self> {
        Self::over(
            Disk {
                path: path.into(),
                legacy: None,
                format,
                convert: None,
                lock_timeout: Duration::from_millis(100),
                project: Some(root.into()),
            },
            report,
        )
    }

    fn over(disk: Disk, report: ListReport) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ListState {
                disk,
                meta: FileMetaState::default(),
                pending: None,
                bg_in_flight: false,
                sync_owner: None,
                write_here_depth: 0,
                retry_queued: false,
                retry_delay: Duration::from_millis(50),
                blocked_since: None,
                unsaved_reported: false,
                unsaved_report_delay: Duration::from_secs(5),
                queue: None,
                written: None,
            }),
            sync_done: Condvar::new(),
            report,
            retry_stop: Arc::new((Mutex::new(false), Condvar::new())),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .disk
            .path
            .clone()
    }

    pub fn legacy_path(&self) -> Option<PathBuf> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .disk
            .legacy
            .clone()
    }

    pub fn set_lock_timeout(&self, timeout: Duration) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .disk
            .lock_timeout = timeout;
    }

    pub fn set_retry_delay(&self, delay: Duration) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retry_delay = delay;
    }

    pub fn set_unsaved_report_delay(&self, delay: Duration) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unsaved_report_delay = delay;
    }

    pub fn write_in_background(
        self: &Arc<Self>,
        queue: Arc<FileWriteQueue>,
        written: impl Fn(ListWrite) + Send + Sync + 'static,
    ) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.queue = Some(queue);
        st.written = Some(Arc::new(written));
    }

    pub fn convert(self: &Arc<Self>) {
        self.wait_for_in_flight();
        let (disk, mut meta) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.meta.deferred = false;
            let Some(legacy) = st.disk.legacy.as_ref() else {
                return;
            };
            if st.meta.converted.is_some() || st.disk.path.exists() || !legacy.exists() {
                return;
            }
            (st.disk.clone(), st.meta.clone())
        };
        let Ok(Some(_lock)) = disk.lock_folder() else {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .meta
                .deferred = true;
            return;
        };
        let mut events = Vec::new();
        convert_locked(&disk, &mut meta, &mut events);
        self.state.lock().unwrap_or_else(|e| e.into_inner()).meta = meta;
        self.fire_events(&disk, &events);
    }

    pub fn read(self: &Arc<Self>) -> Option<Vec<toml::Value>> {
        self.convert();
        let disk = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.meta.writable {
                return None;
            }
            if let Some(pending) = &st.pending {
                return Some(pending.clone());
            }
            if let Some(converted) = &st.meta.converted {
                return Some(converted.clone());
            }
            if st.meta.deferred {
                let legacy = st.disk.legacy.as_ref()?;
                return st.disk.convert.as_ref().and_then(|c| c(legacy));
            }
            st.disk.resolved()?
        };
        let mut parsed_table = None;
        let load = load_owned_file(&disk.path, |text| {
            let table = disk.parse(text)?;
            parsed_table = Some(table);
            Ok(())
        });
        if load.state == FileState::Missing {
            return None;
        }
        if let Some(problem) = load.problem {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .meta
                .writable = problem.kept_as.is_some();
            self.fire_events(&disk, &[Event::Problem(problem)]);
            return None;
        }
        let mut table = parsed_table?;
        match table.remove(disk.format.array) {
            Some(toml::Value::Array(items)) => Some(items),
            _ => Some(Vec::new()),
        }
    }

    pub fn write(self: &Arc<Self>, items: Vec<toml::Value>) -> ListWrite {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.pending = Some(items);
        }
        self.write_pending()
    }

    pub fn flush(self: &Arc<Self>) -> bool {
        let _guard = WriteHereGuard::enter(self);
        let me = thread::current().id();
        loop {
            enum Step {
                WaitBg(Arc<FileWriteQueue>),
                RunSync(
                    Disk,
                    Vec<toml::Value>,
                    FileMetaState,
                    Option<thread::ThreadId>,
                ),
                Done,
            }
            let step = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                while st.sync_owner.is_some_and(|owner| owner != me) {
                    st = self.sync_done.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                if st.bg_in_flight {
                    match st.queue.clone() {
                        Some(queue) => Step::WaitBg(queue),
                        None => Step::Done,
                    }
                } else if let Some(items) = st.pending.take() {
                    let previous = st.sync_owner.replace(me);
                    Step::RunSync(st.disk.clone(), items, st.meta.clone(), previous)
                } else {
                    Step::Done
                }
            };
            match step {
                Step::WaitBg(queue) => queue.finish_writes(),
                Step::RunSync(disk, items, meta, previous) => {
                    if self.run_sync_attempt(disk, items, meta, previous) != ListWrite::Written {
                        return false;
                    }
                }
                Step::Done => return true,
            }
        }
    }

    fn write_pending(self: &Arc<Self>) -> ListWrite {
        let me = thread::current().id();
        let sync_job = loop {
            let bg_wait = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.queue.is_some() && st.write_here_depth == 0 {
                    if !st.bg_in_flight && st.sync_owner.is_none() {
                        drop(st);
                        self.start_in_background();
                    }
                    return ListWrite::Waiting;
                }
                while st.sync_owner.is_some_and(|owner| owner != me) {
                    st = self.sync_done.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                if st.queue.is_some() && st.write_here_depth == 0 {
                    if !st.bg_in_flight && st.sync_owner.is_none() && st.pending.is_some() {
                        drop(st);
                        self.start_in_background();
                    }
                    return ListWrite::Waiting;
                }
                if st.bg_in_flight {
                    st.queue.clone()
                } else {
                    let Some(items) = st.pending.take() else {
                        return ListWrite::Written;
                    };
                    let previous = st.sync_owner.replace(me);
                    break (st.disk.clone(), items, st.meta.clone(), previous);
                }
            };
            if let Some(queue) = bg_wait {
                queue.finish_writes();
            }
        };
        let (disk, items, meta, previous) = sync_job;
        self.run_sync_attempt(disk, items, meta, previous)
    }

    fn run_sync_attempt(
        self: &Arc<Self>,
        disk: Disk,
        items: Vec<toml::Value>,
        meta: FileMetaState,
        previous: Option<thread::ThreadId>,
    ) -> ListWrite {
        let sync_guard = SyncInFlightGuard {
            file: self,
            previous,
        };
        let mut next = Attempt {
            items,
            state: meta,
            events: Vec::new(),
            result: ListWrite::Failed,
        };
        run_attempt(&disk, &mut next);
        let result = self.finish(disk, next, false);
        drop(sync_guard);
        let start_bg = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.queue.is_some()
                && st.write_here_depth == 0
                && !st.bg_in_flight
                && st.sync_owner.is_none()
                && st.pending.is_some()
                && result != ListWrite::Waiting
        };
        if start_bg {
            self.start_in_background();
        }
        result
    }

    fn start_in_background(self: &Arc<Self>) {
        let (queue, disk, next) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.bg_in_flight || st.sync_owner.is_some() || st.write_here_depth > 0 {
                return;
            }
            let Some(queue) = st.queue.clone() else {
                return;
            };
            let Some(items) = st.pending.take() else {
                return;
            };
            st.bg_in_flight = true;
            let next = Arc::new(Mutex::new(Some(Attempt {
                items,
                state: st.meta.clone(),
                events: Vec::new(),
                result: ListWrite::Failed,
            })));
            (queue, st.disk.clone(), next)
        };

        let key = disk.path.to_string_lossy().into_owned();
        let disk_for_write = disk.clone();
        let next_for_write = Arc::clone(&next);
        let weak_self: Weak<ListFile> = Arc::downgrade(self);
        queue.put(
            key,
            move || {
                let mut guard = next_for_write.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(attempt) = guard.as_mut() {
                    run_attempt(&disk_for_write, attempt);
                    attempt.result == ListWrite::Written
                } else {
                    false
                }
            },
            Some(Box::new(move |_| {
                if let Some(file) = weak_self.upgrade()
                    && let Some(attempt) = next.lock().unwrap_or_else(|e| e.into_inner()).take()
                {
                    file.finish_in_background(disk, attempt);
                }
            })),
        );
    }

    fn finish_in_background(self: &Arc<Self>, disk: Disk, attempt: Attempt) {
        let result = self.finish(disk, attempt, true);
        let (written_cb, should_continue) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (
                st.written.clone(),
                st.pending.is_some() && result != ListWrite::Waiting && st.write_here_depth == 0,
            )
        };
        if let Some(cb) = written_cb {
            cb(result);
        }
        if should_continue {
            self.write_pending();
        }
    }

    fn finish(self: &Arc<Self>, disk: Disk, attempt: Attempt, clear_bg: bool) -> ListWrite {
        let events = attempt.events;
        let result = attempt.result;
        let (schedule_retry, report_unsaved) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if clear_bg {
                st.bg_in_flight = false;
            }
            st.meta = attempt.state;
            if result == ListWrite::Waiting && st.pending.is_none() {
                st.pending = Some(attempt.items);
            }
            (
                result == ListWrite::Waiting,
                st.should_report_unsaved(result),
            )
        };
        self.fire_events(&disk, &events);
        if report_unsaved && let Some(cb) = &self.report.unsaved {
            cb(&disk.path);
        }
        if schedule_retry {
            self.retry_later();
        }
        result
    }

    fn wait_for_in_flight(&self) {
        let me = thread::current().id();
        loop {
            let queue = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                while st.sync_owner.is_some_and(|owner| owner != me) {
                    st = self.sync_done.wait(st).unwrap_or_else(|e| e.into_inner());
                }
                if st.bg_in_flight {
                    st.queue.clone()
                } else {
                    return;
                }
            };
            let Some(queue) = queue else {
                return;
            };
            queue.finish_writes();
        }
    }

    fn retry_later(self: &Arc<Self>) {
        let delay = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.retry_queued {
                return;
            }
            st.retry_queued = true;
            st.retry_delay
        };
        let weak_self = Arc::downgrade(self);
        let stop = Arc::clone(&self.retry_stop);
        thread::spawn(move || {
            let (lock, cvar) = &*stop;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let (stopped, _) = cvar
                .wait_timeout_while(guard, delay, |s| !*s)
                .unwrap_or_else(|e| e.into_inner());
            if *stopped {
                return;
            }
            drop(stopped);
            if let Some(file) = weak_self.upgrade() {
                let has_pending = {
                    let mut st = file.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.retry_queued = false;
                    st.pending.is_some()
                };
                if has_pending {
                    let _ = file.write_pending();
                }
            }
        });
    }

    fn fire_events(&self, disk: &Disk, events: &[Event]) {
        for event in events {
            match event {
                Event::Converted => {
                    if let Some(cb) = &self.report.converted
                        && let Some(legacy) = &disk.legacy
                    {
                        cb(legacy, &disk.path);
                    }
                }
                Event::Problem(problem) => {
                    if let Some(cb) = &self.report.problem {
                        cb(problem);
                    }
                }
                Event::Replaced(problem) => {
                    if let Some(cb) = &self.report.replaced {
                        cb(problem);
                    }
                }
            }
        }
    }
}

fn convert_locked(disk: &Disk, state: &mut FileMetaState, events: &mut Vec<Event>) {
    state.deferred = false;
    let Some(legacy) = disk.legacy.as_ref() else {
        return;
    };
    if state.converted.is_some() {
        return;
    }
    let mut items: Option<Vec<toml::Value>> = None;
    let mut unreadable = false;
    let conversion = convert_once(&disk.path, legacy, || {
        if let Some(convert) = &disk.convert {
            items = convert(legacy);
        }
        let Some(ref converted_items) = items else {
            unreadable = true;
            return false;
        };
        let text = list_file_text(disk.format, converted_items.clone());
        write_file_atomically(&disk.path, text.as_bytes(), Some(legacy)).is_ok()
    });
    if conversion == Conversion::Converted {
        state.writable = true;
        events.push(Event::Converted);
    } else if unreadable {
        state.writable = false;
        if !std::mem::replace(&mut state.reported_unreadable, true) {
            events.push(Event::Problem(FileProblem {
                file: legacy.clone(),
                kept_as: None,
                failure: ParseFailure {
                    line: 0,
                    column: 0,
                    message: String::from("It could not be read."),
                },
            }));
        }
    } else if conversion == Conversion::Failed {
        state.converted = items;
    }
}

fn run_attempt(disk: &Disk, attempt: &mut Attempt) {
    let Some(disk) = &disk.resolved() else {
        attempt.result = ListWrite::Failed;
        return;
    };
    let _lock = if attempt.state.writable {
        let lock = match disk.lock_folder() {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                attempt.result = ListWrite::Waiting;
                return;
            }
            Err(_) => {
                attempt.result = ListWrite::Failed;
                return;
            }
        };
        convert_locked(disk, &mut attempt.state, &mut attempt.events);
        Some(lock)
    } else {
        None
    };

    attempt.result = ListWrite::Failed;
    if !attempt.state.writable {
        return;
    }
    if attempt.state.converted.is_some()
        && let Some(legacy) = disk.legacy.as_ref()
    {
        let text = list_file_text(disk.format, attempt.items.clone());
        let conversion = convert_once(&disk.path, legacy, || {
            write_file_atomically(&disk.path, text.as_bytes(), Some(legacy)).is_ok()
        });
        if conversion == Conversion::Failed {
            attempt.state.converted = Some(std::mem::take(&mut attempt.items));
            return;
        }
        attempt.state.converted = None;
        if conversion == Conversion::Converted {
            attempt.result = ListWrite::Written;
            return;
        }
    }

    let mut on_disk = toml::Table::new();
    let load = load_owned_file(&disk.path, |text| {
        on_disk = disk.parse(text)?;
        Ok(())
    });
    if let Some(problem) = load.problem {
        attempt.state.writable = problem.kept_as.is_some();
        if attempt.state.writable {
            attempt.events.push(Event::Replaced(problem));
        } else {
            attempt.events.push(Event::Problem(problem));
            return;
        }
    }
    let merged = disk.merged(std::mem::take(&mut attempt.items), on_disk);
    let text = format_toml_file(&merged, ListFile::VERSION);
    if write_file_atomically(&disk.path, text.as_bytes(), None).is_ok() {
        attempt.result = ListWrite::Written;
    }
}
