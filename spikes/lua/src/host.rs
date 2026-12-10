use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_subtitle::{
    Arranged, Document, DocumentTime, Extradata, IntField, Line, LineId, PropertySlot, Record,
    SectionKind, StyleSlot, TimeField,
};
use mlua::{
    Function, Lua, MetaMethod, MultiValue, RegistryKey, Table, UserData, UserDataMethods, Value,
};

#[derive(Debug)]
struct CancelSignal;

impl fmt::Display for CancelSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for CancelSignal {}

#[derive(Debug, Clone)]
pub struct MacroInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Ok,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct DialogControl {
    pub class: String,
    pub name: String,
    pub text: String,
    pub value: DialogValue,
}

#[derive(Debug, Clone)]
pub enum DialogValue {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

#[derive(Debug, Clone)]
pub struct DialogAnswer {
    pub pressed: i32,
    pub values: HashMap<String, DialogValue>,
}

pub type DialogHandler = Box<dyn Fn(&[DialogControl], &[String], &[String]) -> DialogAnswer>;

#[derive(Debug, Clone)]
struct StagedInfo {
    orig_index: Option<usize>,
    key: String,
    value: String,
    changed: bool,
}

#[derive(Debug, Clone)]
struct StagedStyle {
    orig_index: Option<usize>,
    fields: Vec<String>,
    changed: bool,
}

#[derive(Debug, Clone)]
struct StagedDialogue {
    orig_id: Option<LineId>,
    raw: String,
    comment: bool,
    layer: i64,
    start_ms: i64,
    end_ms: i64,
    style: String,
    actor: String,
    margin_l: i64,
    margin_r: i64,
    margin_v: i64,
    effect: String,
    text: String,
    translation: String,
    extra: Vec<(String, String)>,
    changed: bool,
}

#[derive(Debug, Clone, Default)]
struct StagedSubs {
    info: Vec<StagedInfo>,
    styles: Vec<StagedStyle>,
    dialogues: Vec<StagedDialogue>,
}

impl StagedSubs {
    fn from_document(doc: &Document) -> Self {
        let mut info = Vec::new();
        let mut styles = Vec::new();
        let mut dialogues = Vec::new();

        for section in &doc.parts().sections {
            match section.kind {
                SectionKind::ScriptInfo => {
                    for rec in section.records.iter() {
                        if let Record::Property(p) = rec {
                            let idx = info.len();
                            info.push(StagedInfo {
                                orig_index: Some(idx),
                                key: String::from_utf8_lossy(&p.key).into_owned(),
                                value: String::from_utf8_lossy(&p.value).into_owned(),
                                changed: false,
                            });
                        }
                    }
                }
                SectionKind::Styles | SectionKind::SsaStyles => {
                    for rec in section.records.iter() {
                        if let Record::Style(s) = rec {
                            let idx = styles.len();
                            styles.push(StagedStyle {
                                orig_index: Some(idx),
                                fields: s
                                    .fields
                                    .iter()
                                    .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                                    .collect(),
                                changed: false,
                            });
                        }
                    }
                }
                _ => {}
            }
        }

        for line in doc.lines() {
            let raw = if line.span.length > 0 {
                let bytes: &[u8] = &doc.parts().source;
                let end = (line.span.offset + line.span.length).min(bytes.len());
                if line.span.offset <= end {
                    String::from_utf8_lossy(&bytes[line.span.offset..end]).into_owned()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            dialogues.push(StagedDialogue {
                orig_id: Some(line.id),
                raw,
                comment: line.comment,
                layer: line.layer.value,
                start_ms: line.start.value.microseconds() / 1000,
                end_ms: line.end.value.microseconds() / 1000,
                style: String::from_utf8_lossy(&line.style).into_owned(),
                actor: String::from_utf8_lossy(&line.actor).into_owned(),
                margin_l: line.margin_left.value,
                margin_r: line.margin_right.value,
                margin_v: line.margin_vertical.value,
                effect: String::from_utf8_lossy(&line.effect).into_owned(),
                text: String::from_utf8_lossy(&line.text).into_owned(),
                translation: String::from_utf8_lossy(&line.translation).into_owned(),
                extra: line
                    .extra
                    .iter()
                    .map(|e| {
                        (
                            String::from_utf8_lossy(&e.key).into_owned(),
                            String::from_utf8_lossy(&e.value).into_owned(),
                        )
                    })
                    .collect(),
                changed: false,
            });
        }

        Self {
            info,
            styles,
            dialogues,
        }
    }

    fn total_len(&self) -> usize {
        self.info.len() + self.styles.len() + self.dialogues.len()
    }

    fn script_resolution(&self) -> (i64, i64) {
        let mut rx = 0i64;
        let mut ry = 0i64;
        for item in &self.info {
            if item.key.eq_ignore_ascii_case("PlayResX") {
                rx = item.value.trim().parse().unwrap_or(0);
            } else if item.key.eq_ignore_ascii_case("PlayResY") {
                ry = item.value.trim().parse().unwrap_or(0);
            }
        }
        if rx <= 0 && ry <= 0 {
            (1280, 720)
        } else if rx <= 0 {
            (ry * 16 / 9, ry)
        } else if ry <= 0 {
            (rx, rx * 9 / 16)
        } else {
            (rx, ry)
        }
    }

    fn apply_to_document(&self, doc: &mut Document) {
        let info_slots: Vec<PropertySlot> = self
            .info
            .iter()
            .map(|i| PropertySlot {
                from: i.orig_index,
                property: if i.changed || i.orig_index.is_none() {
                    Some((i.key.as_bytes().to_vec(), i.value.as_bytes().to_vec()))
                } else {
                    None
                },
            })
            .collect();
        let _ = doc.rearrange_script_info(&info_slots);

        let style_slots: Vec<StyleSlot> = self
            .styles
            .iter()
            .map(|s| StyleSlot {
                from: s.orig_index,
                fields: if s.changed || s.orig_index.is_none() {
                    Some(s.fields.iter().map(|f| f.as_bytes().to_vec()).collect())
                } else {
                    None
                },
            })
            .collect();
        let _ = doc.rearrange_styles(&style_slots);

        let surviving: HashSet<LineId> = self.dialogues.iter().filter_map(|d| d.orig_id).collect();
        let _ = doc.remove_lines_if(|line| !surviving.contains(&line.id));

        let mut arranged = Vec::with_capacity(self.dialogues.len());
        let mut updates = Vec::new();
        for d in &self.dialogues {
            if let Some(id) = d.orig_id {
                arranged.push(Arranged::Keep(id));
                if d.changed {
                    let mut line = doc.line(id).cloned().unwrap_or_default();
                    write_staged_to_line(d, &mut line);
                    line.id = id;
                    line.edited = true;
                    updates.push(line);
                }
            } else {
                let mut line = Line::default();
                write_staged_to_line(d, &mut line);
                line.inserted = true;
                line.edited = true;
                arranged.push(Arranged::New(line));
            }
        }
        let ok = doc.arrange_lines(arranged);
        debug_assert!(ok, "Document::arrange_lines rejected staged arrangement");
        for line in updates {
            let _ = doc.replace_line(line);
        }
    }
}

fn write_staged_to_line(d: &StagedDialogue, line: &mut Line) {
    line.comment = d.comment;
    line.layer = IntField {
        lexeme: Vec::new(),
        value: d.layer,
    };
    line.start = TimeField {
        lexeme: Vec::new(),
        value: DocumentTime::from_microseconds(d.start_ms * 1000),
    };
    line.end = TimeField {
        lexeme: Vec::new(),
        value: DocumentTime::from_microseconds(d.end_ms * 1000),
    };
    line.style = d.style.as_bytes().to_vec();
    line.actor = d.actor.as_bytes().to_vec();
    line.margin_left = IntField {
        lexeme: Vec::new(),
        value: d.margin_l,
    };
    line.margin_right = IntField {
        lexeme: Vec::new(),
        value: d.margin_r,
    };
    line.margin_vertical = IntField {
        lexeme: Vec::new(),
        value: d.margin_v,
    };
    line.effect = d.effect.as_bytes().to_vec();
    line.text = d.text.as_bytes().to_vec();
    line.translation = d.translation.as_bytes().to_vec();
    line.extra = d
        .extra
        .iter()
        .map(|(k, v)| Extradata {
            key: k.as_bytes().to_vec(),
            value: v.as_bytes().to_vec(),
        })
        .collect();
}

fn parse_ass_color_abgr(value: &str) -> (u8, u8, u8, u8) {
    let trimmed = value.trim();
    let hex = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
        .unwrap_or(trimmed)
        .trim_end_matches('&');
    let n = u32::from_str_radix(hex, 16).unwrap_or(0);
    let a = ((n >> 24) & 0xFF) as u8;
    let b = ((n >> 16) & 0xFF) as u8;
    let g = ((n >> 8) & 0xFF) as u8;
    let r = (n & 0xFF) as u8;
    (a, b, g, r)
}

fn format_ass_color_lua(value: &str) -> String {
    let (a, b, g, r) = parse_ass_color_abgr(value);
    format!("&H{a:02X}{b:02X}{g:02X}{r:02X}&")
}

fn format_ass_color_doc(value: &str) -> String {
    let (a, b, g, r) = parse_ass_color_abgr(value);
    format!("&H{a:02X}{b:02X}{g:02X}{r:02X}")
}

fn format_number_g(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn field_or_empty(fields: &[String], idx: usize) -> &str {
    fields.get(idx).map(String::as_str).unwrap_or("")
}

fn line_to_lua(lua: &Lua, subs: &StagedSubs, idx: usize) -> mlua::Result<Option<Table>> {
    let sinfo = subs.info.len();
    let styles = sinfo + subs.styles.len();
    if idx >= subs.total_len() {
        return Ok(None);
    }
    let tbl = lua.create_table()?;
    if idx < sinfo {
        let info = &subs.info[idx];
        tbl.set("class", "info")?;
        tbl.set("section", "[Script Info]")?;
        tbl.set("raw", format!("{}: {}", info.key, info.value))?;
        tbl.set("key", info.key.as_str())?;
        tbl.set("value", info.value.as_str())?;
    } else if idx < styles {
        let s = &subs.styles[idx - sinfo];
        tbl.set("class", "style")?;
        tbl.set("section", "[V4+ Styles]")?;
        tbl.set("raw", format!("Style: {}", s.fields.join(",")))?;
        tbl.set("name", field_or_empty(&s.fields, 0))?;
        tbl.set("fontname", field_or_empty(&s.fields, 1))?;
        tbl.set(
            "fontsize",
            field_or_empty(&s.fields, 2).parse::<f64>().unwrap_or(0.0),
        )?;
        tbl.set("color1", format_ass_color_lua(field_or_empty(&s.fields, 3)))?;
        tbl.set("color2", format_ass_color_lua(field_or_empty(&s.fields, 4)))?;
        tbl.set("color3", format_ass_color_lua(field_or_empty(&s.fields, 5)))?;
        tbl.set("color4", format_ass_color_lua(field_or_empty(&s.fields, 6)))?;
        tbl.set(
            "bold",
            field_or_empty(&s.fields, 7).parse::<i64>().unwrap_or(0) != 0,
        )?;
        tbl.set(
            "italic",
            field_or_empty(&s.fields, 8).parse::<i64>().unwrap_or(0) != 0,
        )?;
        tbl.set(
            "underline",
            field_or_empty(&s.fields, 9).parse::<i64>().unwrap_or(0) != 0,
        )?;
        tbl.set(
            "strikeout",
            field_or_empty(&s.fields, 10).parse::<i64>().unwrap_or(0) != 0,
        )?;
        tbl.set(
            "scale_x",
            field_or_empty(&s.fields, 11)
                .parse::<f64>()
                .unwrap_or(100.0),
        )?;
        tbl.set(
            "scale_y",
            field_or_empty(&s.fields, 12)
                .parse::<f64>()
                .unwrap_or(100.0),
        )?;
        tbl.set(
            "spacing",
            field_or_empty(&s.fields, 13).parse::<f64>().unwrap_or(0.0),
        )?;
        tbl.set(
            "angle",
            field_or_empty(&s.fields, 14).parse::<f64>().unwrap_or(0.0),
        )?;
        tbl.set(
            "borderstyle",
            field_or_empty(&s.fields, 15).parse::<i64>().unwrap_or(1),
        )?;
        tbl.set(
            "outline",
            field_or_empty(&s.fields, 16).parse::<f64>().unwrap_or(0.0),
        )?;
        tbl.set(
            "shadow",
            field_or_empty(&s.fields, 17).parse::<f64>().unwrap_or(0.0),
        )?;
        tbl.set(
            "align",
            field_or_empty(&s.fields, 18).parse::<i64>().unwrap_or(2),
        )?;
        tbl.set(
            "margin_l",
            field_or_empty(&s.fields, 19).parse::<i64>().unwrap_or(0),
        )?;
        tbl.set(
            "margin_r",
            field_or_empty(&s.fields, 20).parse::<i64>().unwrap_or(0),
        )?;
        let mv = field_or_empty(&s.fields, 21).parse::<i64>().unwrap_or(0);
        tbl.set("margin_t", mv)?;
        tbl.set("margin_b", mv)?;
        tbl.set(
            "encoding",
            field_or_empty(&s.fields, 22).parse::<i64>().unwrap_or(1),
        )?;
        tbl.set("relative_to", 2)?;
    } else {
        let d = &subs.dialogues[idx - styles];
        tbl.set("class", "dialogue")?;
        tbl.set("section", "[Events]")?;
        tbl.set("raw", d.raw.as_str())?;
        tbl.set("comment", d.comment)?;
        tbl.set("layer", d.layer)?;
        tbl.set("start_time", d.start_ms as f64)?;
        tbl.set("end_time", d.end_ms as f64)?;
        tbl.set("style", d.style.as_str())?;
        tbl.set("actor", d.actor.as_str())?;
        tbl.set("margin_l", d.margin_l)?;
        tbl.set("margin_r", d.margin_r)?;
        tbl.set("margin_t", d.margin_v)?;
        tbl.set("margin_b", d.margin_v)?;
        tbl.set("effect", d.effect.as_str())?;
        tbl.set("text", d.text.as_str())?;
        if !d.translation.is_empty() {
            tbl.set("text_translation", d.translation.as_str())?;
        }
        let extra = lua.create_table()?;
        for (k, v) in &d.extra {
            extra.set(k.as_str(), v.as_str())?;
        }
        tbl.set("extra", extra)?;
    }
    Ok(Some(tbl))
}

enum LuaEntry {
    Info(StagedInfo),
    Style(StagedStyle),
    Dialogue(StagedDialogue),
}

fn lua_to_entry(val: Value) -> mlua::Result<Option<LuaEntry>> {
    let Value::Table(tbl) = val else {
        return Err(mlua::Error::RuntimeError(
            "Cannot convert non table value".to_owned(),
        ));
    };
    let cls: String = tbl
        .get("class")
        .map_err(|_| mlua::Error::RuntimeError("Table do not have class field".to_owned()))?;
    match cls.to_ascii_lowercase().as_str() {
        "dialogue" => {
            let mut extra = Vec::new();
            match tbl.get::<Value>("extra")? {
                Value::Table(et) => {
                    for pair in et.pairs::<Value, Value>() {
                        let (k, v) = pair?;
                        if let Value::String(ks) = k {
                            let val_str = match v {
                                Value::String(vs) => vs.to_str()?.to_owned(),
                                Value::Integer(i) => i.to_string(),
                                Value::Number(n) => format_number_g(n),
                                _ => "<not a string>".to_owned(),
                            };
                            extra.push((ks.to_str()?.to_owned(), val_str));
                        }
                    }
                    extra.sort_by(|a, b| a.0.cmp(&b.0));
                }
                Value::Nil => {}
                _ => {
                    return Err(mlua::Error::RuntimeError(
                        "dialogue extradata must be a table".to_owned(),
                    ));
                }
            }
            let translation = match tbl.get::<Value>("text_translation")? {
                Value::String(s) => s.to_str()?.to_owned(),
                _ => String::new(),
            };
            Ok(Some(LuaEntry::Dialogue(StagedDialogue {
                orig_id: None,
                raw: String::new(),
                comment: tbl.get("comment")?,
                layer: tbl.get::<f64>("layer")? as i64,
                start_ms: tbl.get::<f64>("start_time")? as i64,
                end_ms: tbl.get::<f64>("end_time")? as i64,
                style: tbl.get("style")?,
                actor: tbl.get("actor")?,
                margin_l: tbl.get::<f64>("margin_l")? as i64,
                margin_r: tbl.get::<f64>("margin_r")? as i64,
                margin_v: tbl.get::<f64>("margin_t")? as i64,
                effect: tbl.get("effect")?,
                text: tbl.get("text")?,
                translation,
                extra,
                changed: true,
            })))
        }
        "style" => {
            let flag = |name: &str| -> mlua::Result<String> {
                Ok(if tbl.get::<bool>(name)? { "-1" } else { "0" }.to_owned())
            };
            let mt = tbl.get::<f64>("margin_t")? as i64;
            let mb = tbl.get::<f64>("margin_b")? as i64;
            let fields = vec![
                tbl.get("name")?,
                tbl.get("fontname")?,
                format_number_g(tbl.get::<f64>("fontsize")?),
                format_ass_color_doc(&tbl.get::<String>("color1")?),
                format_ass_color_doc(&tbl.get::<String>("color2")?),
                format_ass_color_doc(&tbl.get::<String>("color3")?),
                format_ass_color_doc(&tbl.get::<String>("color4")?),
                flag("bold")?,
                flag("italic")?,
                flag("underline")?,
                flag("strikeout")?,
                format_number_g(tbl.get::<f64>("scale_x")?),
                format_number_g(tbl.get::<f64>("scale_y")?),
                format_number_g(tbl.get::<f64>("spacing")?),
                format_number_g(tbl.get::<f64>("angle")?),
                (tbl.get::<f64>("borderstyle")? as i64).to_string(),
                format_number_g(tbl.get::<f64>("outline")?),
                format_number_g(tbl.get::<f64>("shadow")?),
                (tbl.get::<f64>("align")? as i64).to_string(),
                (tbl.get::<f64>("margin_l")? as i64).to_string(),
                (tbl.get::<f64>("margin_r")? as i64).to_string(),
                mt.max(mb).to_string(),
                (tbl.get::<f64>("encoding")? as i64).to_string(),
            ];
            Ok(Some(LuaEntry::Style(StagedStyle {
                orig_index: None,
                fields,
                changed: true,
            })))
        }
        "info" => Ok(Some(LuaEntry::Info(StagedInfo {
            orig_index: None,
            key: tbl.get("key")?,
            value: tbl.get("value")?,
            changed: true,
        }))),
        _ => Ok(None),
    }
}

fn remove_index(subs: &mut StagedSubs, idx: usize) {
    let sinfo = subs.info.len();
    let styles = sinfo + subs.styles.len();
    if idx < sinfo {
        subs.info.remove(idx);
    } else if idx < styles {
        subs.styles.remove(idx - sinfo);
    } else if idx < subs.total_len() {
        subs.dialogues.remove(idx - styles);
    }
}

fn insert_entry(subs: &mut StagedSubs, start: usize, entry: LuaEntry) {
    let sinfo = subs.info.len();
    let styles = sinfo + subs.styles.len();
    match entry {
        LuaEntry::Info(e) => {
            let at = start.min(subs.info.len());
            subs.info.insert(at, e);
        }
        LuaEntry::Style(e) => {
            let at = start.saturating_sub(sinfo).min(subs.styles.len());
            subs.styles.insert(at, e);
        }
        LuaEntry::Dialogue(e) => {
            let at = start.saturating_sub(styles).min(subs.dialogues.len());
            subs.dialogues.insert(at, e);
        }
    }
}

fn append_entry(subs: &mut StagedSubs, entry: LuaEntry) {
    match entry {
        LuaEntry::Info(e) => subs.info.push(e),
        LuaEntry::Style(e) => subs.styles.push(e),
        LuaEntry::Dialogue(e) => subs.dialogues.push(e),
    }
}

#[derive(Clone)]
struct SubtitlesHandle(Rc<RefCell<StagedSubs>>);

impl UserData for SubtitlesHandle {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Len, |_, this, ()| {
            Ok(this.0.borrow().total_len())
        });

        methods.add_meta_method(MetaMethod::IPairs, |lua, this, ()| {
            let handle = this.clone();
            let next_fn = lua.create_function(move |lua, (_, i): (Value, i64)| {
                let subs = handle.0.borrow();
                if i < 0 || (i as usize) >= subs.total_len() {
                    return Ok((Value::Nil, Value::Nil));
                }
                let tbl = line_to_lua(lua, &subs, i as usize)?
                    .map(Value::Table)
                    .unwrap_or(Value::Nil);
                Ok((Value::Integer(i + 1), tbl))
            })?;
            Ok((next_fn, Value::Nil, 0i64))
        });

        methods.add_meta_method(MetaMethod::Index, |lua, this, key: Value| match key {
            Value::Integer(n) => {
                if n <= 0 {
                    return Ok(Value::Nil);
                }
                let subs = this.0.borrow();
                Ok(line_to_lua(lua, &subs, (n - 1) as usize)?
                    .map(Value::Table)
                    .unwrap_or(Value::Nil))
            }
            Value::Number(n) => {
                let n = n as i64;
                if n <= 0 {
                    return Ok(Value::Nil);
                }
                let subs = this.0.borrow();
                Ok(line_to_lua(lua, &subs, (n - 1) as usize)?
                    .map(Value::Table)
                    .unwrap_or(Value::Nil))
            }
            Value::String(s) => {
                let k = s.to_str()?;
                if &*k == "n" {
                    return Ok(Value::Integer(this.0.borrow().total_len() as i64));
                }
                let handle = this.clone();
                let func = match &*k {
                    "delete" => lua.create_function(move |_, args: MultiValue| {
                        let mut subs = handle.0.borrow_mut();
                        let total = subs.total_len() as i64;
                        let mut ids = Vec::new();
                        if args.len() == 1
                            && let Some(Value::Table(t)) = args.front()
                        {
                            for pair in t.pairs::<Value, i64>() {
                                let (_, n) = pair?;
                                if n <= 0 || n > total {
                                    return Err(mlua::Error::RuntimeError(
                                        "Line index is out of range".to_owned(),
                                    ));
                                }
                                ids.push((n - 1) as usize);
                            }
                        } else {
                            for arg in args {
                                let n = match arg {
                                    Value::Integer(i) => i,
                                    Value::Number(f) => f as i64,
                                    _ => {
                                        return Err(mlua::Error::RuntimeError(
                                            "You trying to delete non number line".to_owned(),
                                        ));
                                    }
                                };
                                if n <= 0 || n > total {
                                    return Err(mlua::Error::RuntimeError(
                                        "Out of range line index".to_owned(),
                                    ));
                                }
                                ids.push((n - 1) as usize);
                            }
                        }
                        ids.sort_unstable();
                        ids.dedup();
                        for idx in ids.into_iter().rev() {
                            remove_index(&mut subs, idx);
                        }
                        Ok(())
                    })?,
                    "deleterange" => lua.create_function(move |_, (a, b): (i64, i64)| {
                        let mut subs = handle.0.borrow_mut();
                        let all = (subs.total_len() + 1) as i64;
                        let a = a.max(1);
                        let b = b.min(all);
                        for idx in (a..=b).rev() {
                            remove_index(&mut subs, (idx - 1) as usize);
                        }
                        Ok(())
                    })?,
                    "append" => lua.create_function(move |_, args: MultiValue| {
                        let mut subs = handle.0.borrow_mut();
                        for arg in args {
                            if let Some(entry) = lua_to_entry(arg)? {
                                append_entry(&mut subs, entry);
                            }
                        }
                        Ok(())
                    })?,
                    "insert" => lua.create_function(move |_, args: MultiValue| {
                        let mut iter = args.into_iter();
                        let start_val = iter.next().ok_or_else(|| {
                            mlua::Error::RuntimeError("Cannot put non numeric index".to_owned())
                        })?;
                        let start_raw = match start_val {
                            Value::Integer(i) => i - 1,
                            Value::Number(f) => (f as i64) - 1,
                            _ => {
                                return Err(mlua::Error::RuntimeError(
                                    "Cannot put non numeric index".to_owned(),
                                ));
                            }
                        };
                        let mut subs = handle.0.borrow_mut();
                        if start_raw < 0 || (start_raw as usize) > subs.total_len() {
                            return Err(mlua::Error::RuntimeError(
                                "Out of range line index".to_owned(),
                            ));
                        }
                        for (at, arg) in (start_raw as usize..).zip(iter) {
                            let entry = lua_to_entry(arg)?.ok_or_else(|| {
                                mlua::Error::RuntimeError(
                                    "You trying to put line of unknown class".to_owned(),
                                )
                            })?;
                            insert_entry(&mut subs, at, entry);
                        }
                        Ok(())
                    })?,
                    "lengths" => lua.create_function(move |_, ()| {
                        let subs = handle.0.borrow();
                        Ok((
                            subs.info.len() as i64,
                            subs.styles.len() as i64,
                            subs.dialogues.len() as i64,
                        ))
                    })?,
                    "script_resolution" => lua.create_function(move |_, ()| {
                        let subs = handle.0.borrow();
                        Ok(subs.script_resolution())
                    })?,
                    other => {
                        return Err(mlua::Error::RuntimeError(format!(
                            "Subtitles object do not have index: '{other}'"
                        )));
                    }
                };
                Ok(Value::Function(func))
            }
            other => Err(mlua::Error::RuntimeError(format!(
                "Subtitles object do not have index type: '{}'.",
                other.type_name()
            ))),
        });

        methods.add_meta_method(
            MetaMethod::NewIndex,
            |_, this, (key, val): (Value, Value)| {
                let n = match key {
                    Value::Integer(i) => i,
                    Value::Number(f) => f as i64,
                    _ => {
                        return Err(mlua::Error::RuntimeError(
                            "You cannot write usnig non number index".to_owned(),
                        ));
                    }
                };
                let mut subs = this.0.borrow_mut();
                if n < 0 {
                    let start = (-n - 1) as usize;
                    if start > subs.total_len() {
                        return Err(mlua::Error::RuntimeError(
                            "Out of range line index".to_owned(),
                        ));
                    }
                    let entry = lua_to_entry(val)?.ok_or_else(|| {
                        mlua::Error::RuntimeError(
                            "You trying to put line of unknown class".to_owned(),
                        )
                    })?;
                    insert_entry(&mut subs, start, entry);
                    return Ok(());
                }
                if n == 0 {
                    if let Some(entry) = lua_to_entry(val)? {
                        append_entry(&mut subs, entry);
                    }
                    return Ok(());
                }
                if matches!(val, Value::Nil) {
                    let idx = (n - 1) as usize;
                    if idx >= subs.total_len() {
                        return Err(mlua::Error::RuntimeError(
                            "Line index is out of range".to_owned(),
                        ));
                    }
                    remove_index(&mut subs, idx);
                    return Ok(());
                }
                let idx = (n - 1) as usize;
                if idx >= subs.total_len() {
                    return Err(mlua::Error::RuntimeError(
                        "Line index is out of range".to_owned(),
                    ));
                }
                let entry = lua_to_entry(val)?;
                let sinfo = subs.info.len();
                let styles = sinfo + subs.styles.len();
                match entry {
                    Some(LuaEntry::Info(mut item)) if idx < sinfo => {
                        item.orig_index = subs.info[idx].orig_index;
                        subs.info[idx] = item;
                    }
                    Some(LuaEntry::Style(mut item)) if idx >= sinfo && idx < styles => {
                        item.orig_index = subs.styles[idx - sinfo].orig_index;
                        subs.styles[idx - sinfo] = item;
                    }
                    Some(LuaEntry::Dialogue(mut item)) if idx >= styles => {
                        let slot = &mut subs.dialogues[idx - styles];
                        item.orig_id = slot.orig_id;
                        item.raw = slot.raw.clone();
                        *slot = item;
                    }
                    _ => {
                        return Err(mlua::Error::RuntimeError(
                            "Cannot add a line of wrong class to slot".to_owned(),
                        ));
                    }
                }
                Ok(())
            },
        );
    }
}

fn is_combining_mark(c: char) -> bool {
    let cp = c as u32;
    (0x0300..=0x036F).contains(&cp)
        || (0x1AB0..=0x1AFF).contains(&cp)
        || (0x1DC0..=0x1DFF).contains(&cp)
        || (0x20D0..=0x20FF).contains(&cp)
        || (0xFE20..=0xFE2F).contains(&cp)
        || cp == 0x0E31
        || (0x0E34..=0x0E3A).contains(&cp)
        || (0x0E47..=0x0E4E).contains(&cp)
}

fn default_text_extents(style: &Table, text: &str) -> mlua::Result<(f64, f64, f64, f64)> {
    let size: f64 = style.get("fontsize").unwrap_or(20.0);
    let scale_x: f64 = style.get::<f64>("scale_x").unwrap_or(100.0) / 100.0;
    let scale_y: f64 = style.get::<f64>("scale_y").unwrap_or(100.0) / 100.0;
    let spacing: f64 = style.get("spacing").unwrap_or(0.0);
    let mut ems = 0.0f64;
    let mut chars = 0i64;
    for ch in text.chars() {
        if !is_combining_mark(ch) {
            ems += 0.55;
        }
        chars += 1;
    }
    Ok((
        ems * size * scale_x + spacing * (chars as f64),
        size * scale_y,
        size * 0.21,
        0.0,
    ))
}

struct RegisteredMacro {
    info: MacroInfo,
    func: RegistryKey,
    validate: Option<RegistryKey>,
}

struct HostState {
    macros: Vec<RegisteredMacro>,
    logs: Vec<String>,
    dialog_handler: Option<DialogHandler>,
    automation_dir: PathBuf,
    temp_dir: PathBuf,
}

pub struct LuaHost {
    lua: Lua,
    state: Rc<RefCell<HostState>>,
}

fn resolve_module_file(include_dirs: &[PathBuf], module_name: &str) -> Option<PathBuf> {
    let rel = module_name.replace('.', "/");
    for dir in include_dirs {
        for suffix in [".moon", ".lua", "/init.moon", "/init.lua"] {
            let candidate = dir.join(format!("{rel}{suffix}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn load_source_file(lua: &Lua, path: &Path) -> mlua::Result<Function> {
    let raw = fs::read_to_string(path)
        .map_err(|e| mlua::Error::RuntimeError(format!("cannot read {}: {e}", path.display())))?;
    let source = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let name = path.to_string_lossy().into_owned();
    let is_moon = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("moon"));
    if !is_moon {
        return lua
            .load(source)
            .set_name(format!("@{name}"))
            .into_function();
    }
    let to_lua: Function = lua.named_registry_value("hikari_moon_to_lua")?;
    let line_tables: Table = lua.named_registry_value("hikari_moon_line_tables")?;
    let (compiled, ltable): (Value, Value) = to_lua.call(source)?;
    let Value::String(code) = compiled else {
        let err_msg = match ltable {
            Value::String(s) => s.to_str()?.to_owned(),
            _ => "MoonScript compilation failed".to_owned(),
        };
        return Err(mlua::Error::RuntimeError(format!(
            "Failed to parse MoonScript {name}: {err_msg}"
        )));
    };
    let chunk_name = format!("@{name}");
    line_tables.set(chunk_name.as_str(), ltable)?;
    let code_str = code.to_str()?;
    lua.load(&*code_str).set_name(chunk_name).into_function()
}

fn strip_ass_blocks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_block = false;
    for ch in s.chars() {
        if ch == '{' {
            in_block = true;
        } else if ch == '}' {
            in_block = false;
        } else if !in_block {
            out.push(ch);
        }
    }
    out
}

fn push_syllable(
    lua: &Lua,
    out: &Table,
    idx: i64,
    duration_ms: i64,
    start_ms: i64,
    tag: &str,
    text: &str,
) -> mlua::Result<()> {
    let syl = lua.create_table()?;
    let stripped = strip_ass_blocks(text);
    let trimmed = stripped.trim_matches(' ');
    let prespace_len = stripped.len() - stripped.trim_start_matches(' ').len();
    let postspace_len = stripped.len() - stripped.trim_end_matches(' ').len();
    syl.set("duration", duration_ms)?;
    syl.set("start_time", start_ms)?;
    syl.set("end_time", start_ms + duration_ms)?;
    syl.set("tag", tag)?;
    syl.set("text", text)?;
    syl.set("text_stripped", stripped.as_str())?;
    syl.set("text_spacestripped", trimmed)?;
    syl.set("prespace", &stripped[..prespace_len])?;
    syl.set("postspace", &stripped[stripped.len() - postspace_len..])?;
    out.raw_set(idx, syl)?;
    Ok(())
}

fn parse_karaoke_data(lua: &Lua, line: &Table) -> mlua::Result<Table> {
    let text: String = line.get("text").unwrap_or_default();
    let start_ms = line.get::<f64>("start_time").unwrap_or(0.0) as i64;
    let end_ms = line.get::<f64>("end_time").unwrap_or(0.0) as i64;
    let out = lua.create_table()?;
    let bytes = text.as_bytes();
    let mut tags: Vec<(usize, usize, String, i64)> = Vec::new();
    let mut i = 0usize;
    let mut in_block = false;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            in_block = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            in_block = false;
            i += 1;
            continue;
        }
        if in_block && bytes[i] == b'\\' {
            let tag_start = i;
            let rest = &text[i + 1..];
            let matched = if rest.starts_with("kf") {
                Some("kf")
            } else if rest.starts_with("ko") {
                Some("ko")
            } else if rest.starts_with('k') {
                Some("k")
            } else if rest.starts_with('K') {
                Some("K")
            } else {
                None
            };
            if let Some(name) = matched {
                let num_start = i + 1 + name.len();
                let mut num_end = num_start;
                while num_end < bytes.len()
                    && (bytes[num_end].is_ascii_digit()
                        || bytes[num_end] == b'.'
                        || bytes[num_end] == b'-')
                {
                    num_end += 1;
                }
                if num_end > num_start
                    && let Ok(val) = text[num_start..num_end].parse::<f64>()
                {
                    tags.push((tag_start, num_end, name.to_owned(), (val * 10.0) as i64));
                    i = num_end;
                    continue;
                }
            }
        }
        i += 1;
    }

    if tags.is_empty() {
        let dur = (end_ms - start_ms).max(0);
        push_syllable(lua, &out, 0, dur, 0, "", &text)?;
        return Ok(out);
    }

    let first_start = tags[0].0;
    push_syllable(lua, &out, 0, 0, 0, "", &text[..first_start])?;
    let mut cur_ms = 0i64;
    for (idx, (_, end_pos, name, dur)) in tags.iter().enumerate() {
        let next_start = tags.get(idx + 1).map(|t| t.0).unwrap_or(text.len());
        let syl_text = text[*end_pos..next_start]
            .strip_prefix('}')
            .unwrap_or(&text[*end_pos..next_start]);
        push_syllable(lua, &out, (idx + 1) as i64, *dur, cur_ms, name, syl_text)?;
        cur_ms += *dur;
    }
    Ok(out)
}

impl LuaHost {
    pub fn load_script(
        script_path: &Path,
        shipped_include: &Path,
        automation_dir: &Path,
    ) -> Result<Self, String> {
        let temp_dir = automation_dir.join("temp");
        let _ = fs::create_dir_all(&temp_dir);
        let _ = fs::create_dir_all(automation_dir.join("log"));
        let _ = fs::create_dir_all(automation_dir.join("autosave"));
        let config_dir = automation_dir.join("config");
        let _ = fs::create_dir_all(&config_dir);
        let depctrl_cfg = config_dir.join("l0.DependencyControl.json");
        if !depctrl_cfg.exists() {
            let _ = fs::write(&depctrl_cfg, r#"{"config": {"updaterEnabled": false}}"#);
        }

        // SAFETY: spike harness runs trusted bundled Automation scripts with full LuaJIT stdlib.
        let lua = unsafe { Lua::unsafe_new() };
        crate::native::preload_native_modules(&lua).map_err(|e| e.to_string())?;

        let mut include_dirs = Vec::new();
        if let Some(parent) = script_path.parent() {
            include_dirs.push(parent.to_path_buf());
        }
        include_dirs.push(shipped_include.to_path_buf());

        let mut pkg_path = String::new();
        for dir in &include_dirs {
            let d = dir.to_string_lossy();
            pkg_path.push_str(&format!("{d}/?.lua;{d}/?/init.lua;"));
        }
        let package: Table = lua.globals().get("package").map_err(|e| e.to_string())?;
        package.set("path", pkg_path).map_err(|e| e.to_string())?;

        let loader_dirs = include_dirs.clone();
        let loader = lua
            .create_function(move |lua, module_name: String| -> mlua::Result<Value> {
                if let Some(file) = resolve_module_file(&loader_dirs, &module_name) {
                    let f = load_source_file(lua, &file)?;
                    return Ok(Value::Function(f));
                }
                Ok(Value::Nil)
            })
            .map_err(|e| e.to_string())?;
        let loaders: Table = package.get("loaders").map_err(|e| e.to_string())?;
        loaders.raw_set(2, loader).map_err(|e| e.to_string())?;

        #[cfg(not(target_os = "windows"))]
        {
            let so_path = shipped_include.join("SubInspector/Inspector/libSubInspector.so");
            if !so_path.is_file() {
                let preload: Table = package.get("preload").map_err(|e| e.to_string())?;
                let stub_loader = lua
                    .create_function(|lua, ()| {
                        let stub: Value = lua
                            .load(
                                r#"
                                local ok, DepCtrl = pcall(require, "l0.DependencyControl")
                                local version = "0.7.2"
                                if ok then
                                    version = DepCtrl({
                                        name = "SubInspector",
                                        version = "0.7.2",
                                        moduleName = "SubInspector.Inspector",
                                    })
                                end
                                local mod = setmetatable({ version = version }, {
                                    __call = function()
                                        return nil, "SubInspector native library not staged in spike"
                                    end,
                                })
                                if ok then
                                    return version:register(mod)
                                end
                                return mod
                                "#,
                            )
                            .eval()?;
                        Ok(stub)
                    })
                    .map_err(|e| e.to_string())?;
                preload
                    .set("SubInspector.Inspector", stub_loader)
                    .map_err(|e| e.to_string())?;
            }
        }

        let (to_lua, line_tables): (Function, Table) = lua
            .load("return require('moonscript').to_lua, require('moonscript.line_tables')")
            .eval()
            .map_err(|e| format!("failed to load moonscript: {e}"))?;
        lua.set_named_registry_value("hikari_moon_to_lua", to_lua)
            .map_err(|e| e.to_string())?;
        lua.set_named_registry_value("hikari_moon_line_tables", line_tables)
            .map_err(|e| e.to_string())?;

        let inc_dirs = include_dirs.clone();
        let include_fn = lua
            .create_function(move |lua, filename: String| -> mlua::Result<Value> {
                for dir in &inc_dirs {
                    let direct = dir.join(&filename);
                    if direct.is_file() {
                        let f = load_source_file(lua, &direct)?;
                        return f.call(());
                    }
                    if let Some(stem) = filename.strip_suffix(".lua") {
                        let moon = dir.join(format!("{stem}.moon"));
                        if moon.is_file() {
                            let f = load_source_file(lua, &moon)?;
                            return f.call(());
                        }
                    }
                }
                Err(mlua::Error::RuntimeError(format!(
                    "Lua include not found: {filename}"
                )))
            })
            .map_err(|e| e.to_string())?;
        lua.globals()
            .set("include", include_fn)
            .map_err(|e| e.to_string())?;

        let state = Rc::new(RefCell::new(HostState {
            macros: Vec::new(),
            logs: Vec::new(),
            dialog_handler: None,
            automation_dir: automation_dir.to_path_buf(),
            temp_dir,
        }));

        install_aegisub(&lua, Rc::clone(&state)).map_err(|e| e.to_string())?;

        let chunk = load_source_file(&lua, script_path).map_err(|e| e.to_string())?;
        chunk.call::<()>(()).map_err(|e| e.to_string())?;

        Ok(Self { lua, state })
    }

    pub fn macros(&self) -> Vec<MacroInfo> {
        self.state
            .borrow()
            .macros
            .iter()
            .map(|m| m.info.clone())
            .collect()
    }

    pub fn set_dialog_handler(&mut self, handler: DialogHandler) {
        self.state.borrow_mut().dialog_handler = Some(handler);
    }

    pub fn run_macro(
        &mut self,
        macro_name: &str,
        ass_text: &str,
        select_all_dialogue: bool,
    ) -> (RunOutcome, String, Vec<String>, Vec<i64>) {
        self.state.borrow_mut().logs.clear();

        let macro_idx = {
            let st = self.state.borrow();
            st.macros.iter().position(|m| m.info.name == macro_name)
        };
        let Some(macro_idx) = macro_idx else {
            return (
                RunOutcome::Failed(format!("macro not found: {macro_name}")),
                String::new(),
                Vec::new(),
                Vec::new(),
            );
        };

        let mut doc = Document::new(load_ass(ass_text.as_bytes()).document);
        let staged = Rc::new(RefCell::new(StagedSubs::from_document(&doc)));
        let sel_indices: Vec<i64> = {
            let s = staged.borrow();
            let offset = (s.info.len() + s.styles.len()) as i64;
            if select_all_dialogue {
                s.dialogues
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| !d.comment)
                    .map(|(i, _)| offset + (i as i64) + 1)
                    .collect()
            } else if !s.dialogues.is_empty() {
                vec![offset + 1]
            } else {
                Vec::new()
            }
        };
        let active = sel_indices.first().copied().unwrap_or(1);

        let subs_ud = match self
            .lua
            .create_userdata(SubtitlesHandle(Rc::clone(&staged)))
        {
            Ok(ud) => ud,
            Err(e) => {
                return (
                    RunOutcome::Failed(e.to_string()),
                    String::new(),
                    Vec::new(),
                    Vec::new(),
                );
            }
        };
        let sel_tbl = match self.lua.create_table() {
            Ok(t) => t,
            Err(e) => {
                return (
                    RunOutcome::Failed(e.to_string()),
                    String::new(),
                    Vec::new(),
                    Vec::new(),
                );
            }
        };
        for (i, idx) in sel_indices.iter().enumerate() {
            if let Err(e) = sel_tbl.raw_set(i + 1, *idx) {
                return (
                    RunOutcome::Failed(e.to_string()),
                    String::new(),
                    Vec::new(),
                    Vec::new(),
                );
            }
        }

        let validate_fn: Option<Function> = {
            let st = self.state.borrow();
            st.macros[macro_idx]
                .validate
                .as_ref()
                .and_then(|k| self.lua.registry_value(k).ok())
        };
        if let Some(vf) = validate_fn {
            match vf.call::<Value>((subs_ud.clone(), sel_tbl.clone(), active)) {
                Ok(v) if !matches!(v, Value::Boolean(false) | Value::Nil) => {}
                Ok(_) => {
                    let logs = self.state.borrow().logs.clone();
                    return (
                        RunOutcome::Failed("validation returned false".to_owned()),
                        ass_text.to_owned(),
                        logs,
                        Vec::new(),
                    );
                }
                Err(e) => {
                    let logs = self.state.borrow().logs.clone();
                    return (classify_error(e), ass_text.to_owned(), logs, Vec::new());
                }
            }
        }

        let func: Function = {
            let st = self.state.borrow();
            match self.lua.registry_value(&st.macros[macro_idx].func) {
                Ok(f) => f,
                Err(e) => {
                    return (
                        RunOutcome::Failed(e.to_string()),
                        String::new(),
                        Vec::new(),
                        Vec::new(),
                    );
                }
            }
        };

        let call_res = func.call::<MultiValue>((subs_ud, sel_tbl, active));
        let logs = self.state.borrow().logs.clone();
        match call_res {
            Ok(vals) => {
                let mut returned_sel = Vec::new();
                if let Some(Value::Table(t)) = vals.front() {
                    for idx in t.sequence_values::<i64>().flatten() {
                        returned_sel.push(idx);
                    }
                }
                staged.borrow().apply_to_document(&mut doc);
                let out_bytes = encode_ass(doc.parts(), SaveOptions::default());
                let out_str = String::from_utf8_lossy(&out_bytes).into_owned();
                (RunOutcome::Ok, out_str, logs, returned_sel)
            }
            Err(e) => (classify_error(e), ass_text.to_owned(), logs, Vec::new()),
        }
    }

    pub fn eval_lua<T: mlua::FromLua>(&self, code: &str) -> mlua::Result<T> {
        self.lua.load(code).eval()
    }
}

fn is_cancel_error(err: &mlua::Error) -> bool {
    match err {
        mlua::Error::ExternalError(arc) => arc.is::<CancelSignal>(),
        mlua::Error::CallbackError { cause, .. } => is_cancel_error(cause),
        _ => false,
    }
}

fn classify_error(err: mlua::Error) -> RunOutcome {
    if is_cancel_error(&err) {
        RunOutcome::Cancelled
    } else {
        RunOutcome::Failed(err.to_string())
    }
}

fn install_aegisub(lua: &Lua, state: Rc<RefCell<HostState>>) -> mlua::Result<()> {
    let aegisub = lua.create_table()?;
    aegisub.set("lua_automation_version", 4)?;

    let version = lua.create_table()?;
    version.set("string", "3.5.1")?;
    version.set("major", 3)?;
    version.set("minor", 5)?;
    version.set("patch", 1)?;
    version.set("build", 9914)?;
    aegisub.set("version", version)?;

    let st_reg = Rc::clone(&state);
    aegisub.set(
        "register_macro",
        lua.create_function(
            move |lua,
                  (name, desc, func, validate, _is_active): (
                String,
                Option<String>,
                Function,
                Option<Function>,
                Option<Function>,
            )| {
                let func_key = lua.create_registry_value(func)?;
                let val_key = match validate {
                    Some(v) => Some(lua.create_registry_value(v)?),
                    None => None,
                };
                st_reg.borrow_mut().macros.push(RegisteredMacro {
                    info: MacroInfo {
                        name,
                        description: desc.unwrap_or_default(),
                    },
                    func: func_key,
                    validate: val_key,
                });
                Ok(())
            },
        )?,
    )?;

    aegisub.set(
        "register_filter",
        lua.create_function(|_, _args: MultiValue| Ok(()))?,
    )?;

    aegisub.set(
        "cancel",
        lua.create_function(|_, ()| -> mlua::Result<()> {
            Err(mlua::Error::ExternalError(Arc::new(CancelSignal)))
        })?,
    )?;

    aegisub.set("gettext", lua.create_function(|_, s: String| Ok(s))?)?;
    aegisub.set(
        "set_undo_point",
        lua.create_function(|_, _desc: Option<String>| Ok(()))?,
    )?;
    aegisub.set(
        "set_status_text",
        lua.create_function(|_, _s: Option<String>| Ok(()))?,
    )?;

    let st_log = Rc::clone(&state);
    let log_fn = lua.create_function(move |lua, args: MultiValue| {
        let mut iter = args.into_iter();
        let Some(first) = iter.next() else {
            return Ok(());
        };
        let (fmt_val, rest): (Value, Vec<Value>) = match first {
            Value::Integer(level) => {
                if level > 3 {
                    return Ok(());
                }
                let Some(f) = iter.next() else {
                    return Ok(());
                };
                (f, iter.collect())
            }
            Value::Number(level) => {
                if level > 3.0 {
                    return Ok(());
                }
                let Some(f) = iter.next() else {
                    return Ok(());
                };
                (f, iter.collect())
            }
            other => (other, iter.collect()),
        };
        let msg = if rest.is_empty() {
            match fmt_val {
                Value::String(s) => s.to_str()?.to_owned(),
                other => {
                    let tostring: Function = lua.globals().get("tostring")?;
                    tostring.call::<String>(other)?
                }
            }
        } else {
            let string_tbl: Table = lua.globals().get("string")?;
            let format_fn: Function = string_tbl.get("format")?;
            let mut call_args = MultiValue::new();
            call_args.push_back(fmt_val);
            for r in rest {
                call_args.push_back(r);
            }
            format_fn.call::<String>(call_args)?
        };
        st_log.borrow_mut().logs.push(msg);
        Ok(())
    })?;
    aegisub.set("log", log_fn.clone())?;
    let debug_tbl = lua.create_table()?;
    debug_tbl.set("out", log_fn)?;
    aegisub.set("debug", debug_tbl)?;

    let progress = lua.create_table()?;
    progress.set("set", lua.create_function(|_, _p: Value| Ok(()))?)?;
    progress.set("task", lua.create_function(|_, _args: MultiValue| Ok(()))?)?;
    progress.set("title", lua.create_function(|_, _args: MultiValue| Ok(()))?)?;
    progress.set("is_cancelled", lua.create_function(|_, ()| Ok(false))?)?;
    aegisub.set("progress", progress)?;

    let st_dlg = Rc::clone(&state);
    let dialog = lua.create_table()?;
    dialog.set(
        "display",
        lua.create_function(
            move |lua,
                  (controls_tbl, buttons_opt, button_ids_opt): (
                Table,
                Option<Table>,
                Option<Table>,
            )| {
                let mut controls = Vec::new();
                for pair in controls_tbl.sequence_values::<Table>() {
                    let c = pair?;
                    let class: String = c.get("class").unwrap_or_default();
                    let name: String = c.get("name").unwrap_or_default();
                    let text: String = c
                        .get("text")
                        .or_else(|_| c.get("label"))
                        .unwrap_or_default();
                    let value = match c.get::<Value>("value")? {
                        Value::Boolean(b) => DialogValue::Bool(b),
                        Value::Integer(i) => DialogValue::Int(i),
                        Value::Number(f) => DialogValue::Float(f),
                        Value::String(s) => DialogValue::String(s.to_str()?.to_owned()),
                        _ => DialogValue::None,
                    };
                    controls.push(DialogControl {
                        class,
                        name,
                        text,
                        value,
                    });
                }
                let mut buttons = Vec::new();
                if let Some(bt) = buttons_opt {
                    for b in bt.sequence_values::<String>() {
                        buttons.push(b?);
                    }
                }
                let mut button_ids = vec![String::new(); buttons.len()];
                if let Some(bit) = button_ids_opt {
                    for pair in bit.pairs::<String, String>() {
                        let (id, label) = pair?;
                        if let Some(pos) = buttons.iter().position(|b| b == &label) {
                            button_ids[pos] = id;
                        }
                    }
                }
                let answer = {
                    let st = st_dlg.borrow();
                    if let Some(handler) = &st.dialog_handler {
                        handler(&controls, &buttons, &button_ids)
                    } else {
                        let mut values = HashMap::new();
                        for c in &controls {
                            if !c.name.is_empty() {
                                values.insert(c.name.clone(), c.value.clone());
                            }
                        }
                        DialogAnswer { pressed: 0, values }
                    }
                };
                let btn_val = if answer.pressed < 0
                    || (buttons.is_empty() && answer.pressed == 1)
                    || button_ids
                        .get(answer.pressed as usize)
                        .is_some_and(|id| id == "cancel")
                {
                    Value::Boolean(false)
                } else if buttons.is_empty() {
                    Value::String(lua.create_string("")?)
                } else {
                    let label = buttons
                        .get(answer.pressed as usize)
                        .map(String::as_str)
                        .unwrap_or("");
                    Value::String(lua.create_string(label)?)
                };
                let out_tbl = lua.create_table()?;
                for c in &controls {
                    if c.name.is_empty() {
                        continue;
                    }
                    let val = answer.values.get(&c.name).unwrap_or(&c.value);
                    match val {
                        DialogValue::Bool(b) => out_tbl.set(c.name.as_str(), *b)?,
                        DialogValue::Int(i) => out_tbl.set(c.name.as_str(), *i)?,
                        DialogValue::Float(f) => out_tbl.set(c.name.as_str(), *f)?,
                        DialogValue::String(s) => out_tbl.set(c.name.as_str(), s.as_str())?,
                        DialogValue::None => {
                            if matches!(
                                c.class.as_str(),
                                "edit" | "textbox" | "dropdown" | "color" | "coloralpha"
                            ) {
                                out_tbl.set(c.name.as_str(), c.text.as_str())?;
                            } else if matches!(c.class.as_str(), "intedit" | "floatedit") {
                                out_tbl.set(c.name.as_str(), 0.0)?;
                            } else if c.class == "checkbox" {
                                out_tbl.set(c.name.as_str(), false)?;
                            }
                        }
                    }
                }
                Ok((btn_val, out_tbl))
            },
        )?,
    )?;
    dialog.set(
        "open",
        lua.create_function(|_, _args: MultiValue| Ok(Value::Nil))?,
    )?;
    dialog.set(
        "save",
        lua.create_function(|_, _args: MultiValue| Ok(Value::Nil))?,
    )?;
    aegisub.set("dialog", dialog)?;

    let st_path = Rc::clone(&state);
    aegisub.set(
        "decode_path",
        lua.create_function(move |_, path: String| {
            let st = st_path.borrow();
            let auto = st.automation_dir.to_string_lossy();
            let temp = st.temp_dir.to_string_lossy();
            let decoded = if let Some(rest) = path.strip_prefix("?user") {
                format!("{auto}{rest}")
            } else if let Some(rest) = path.strip_prefix("?data") {
                format!("{auto}{rest}")
            } else if let Some(rest) = path.strip_prefix("?temp") {
                format!("{temp}{rest}")
            } else if let Some(rest) = path.strip_prefix("?script") {
                format!("{auto}{rest}")
            } else {
                path
            };
            Ok(decoded)
        })?,
    )?;

    aegisub.set(
        "text_extents",
        lua.create_function(|_, (style, text): (Table, String)| {
            default_text_extents(&style, &text)
        })?,
    )?;
    aegisub.set("video_size", lua.create_function(|_, ()| Ok(Value::Nil))?)?;
    aegisub.set(
        "ms_from_frame",
        lua.create_function(|_, _f: i64| Ok(Value::Nil))?,
    )?;
    aegisub.set(
        "frame_from_ms",
        lua.create_function(|_, _ms: f64| Ok(Value::Nil))?,
    )?;
    aegisub.set(
        "keyframes",
        lua.create_function(|lua, ()| lua.create_table())?,
    )?;
    aegisub.set("file_name", lua.create_function(|_, ()| Ok(""))?)?;
    aegisub.set(
        "project_properties",
        lua.create_function(|lua, ()| lua.create_table())?,
    )?;
    aegisub.set(
        "get_audio_selection",
        lua.create_function(|_, ()| Ok(Value::Nil))?,
    )?;
    aegisub.set(
        "__init_clipboard",
        lua.create_function(|lua, ()| {
            let tbl = lua.create_table()?;
            tbl.set("get", lua.create_function(|_, ()| Ok(Value::Nil))?)?;
            tbl.set("set", lua.create_function(|_, _s: String| Ok(true))?)?;
            Ok(tbl)
        })?,
    )?;
    aegisub.set("hikari", lua.create_table()?)?;
    aegisub.set(
        "parse_karaoke_data",
        lua.create_function(|lua, line: Table| parse_karaoke_data(lua, &line))?,
    )?;

    lua.globals().set("aegisub", aegisub)?;
    Ok(())
}
