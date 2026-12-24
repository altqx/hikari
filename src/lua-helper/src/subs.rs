use crate::dialog::{ass_color, ass_of, format_lua_number};
use crate::host_proxy::HostProxy;
use hikari_automation::karaoke_syllables::{KaraokeSyllable, karaoke_syllables};
use hikari_automation::script_resolution::{
    Resolution, lacks_script_resolution, layout_staged_resolution, set_staged_script_resolution,
    written_staged_script_resolution,
};
use hikari_lua_protocol::{
    HostService, HostServiceRequest, MacroDialogueLine, MacroInfoLine, MacroSnapshot,
    MacroStyleLine, MacroUndoStep, MadeAt, write_rebuilt_raw,
};
use hikari_luajit::mlua::{Error, Function, Lua, MultiValue, Result, Table, Value};
use hikari_luajit::{
    DialogueLuaView, FastDialogueSlots, FastInfoSlots, FastStyleSlots, FastSubsBackend,
    FastSubsItem, FastSubsScratch, RawDialogueScratch, RawStyleField, StyleLuaView,
    create_fast_subs_userdata, push_dialogue_table, push_info_table, push_style_table,
    try_read_plain_dialogue_table,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

pub(crate) const CANCEL_MARKER: &str = "\x00__hikari_cancel__";
pub(crate) const SLOW_MARKER: &str = "\x00__hikari_slow__";

pub(crate) fn cancel_error() -> Error {
    Error::runtime(CANCEL_MARKER)
}

pub(crate) fn slow_error() -> Error {
    Error::runtime(SLOW_MARKER)
}

pub(crate) fn is_cancel_error(err: &Error) -> bool {
    err.to_string().contains(CANCEL_MARKER)
}

pub(crate) fn is_slow_error(err: &Error) -> bool {
    err.to_string().contains(SLOW_MARKER)
}

#[derive(Default)]
pub(crate) struct Staged {
    pub lists: MacroSnapshot,
    dialogues_order: Vec<usize>,
    order_dirty: bool,
    pub can_modify: bool,
    pub can_set_undo: bool,
    pub modified_since_undo_point: bool,
    pub undo_steps: Vec<MacroUndoStep>,
    pub report: String,
    pub live: bool,
    raw_scratch: RefCell<String>,
}

impl Staged {
    pub(crate) fn new(lists: MacroSnapshot, can_modify: bool) -> Self {
        let dialogues_order = (0..lists.dialogues.len()).collect();
        Self {
            lists,
            dialogues_order,
            order_dirty: false,
            can_modify,
            can_set_undo: false,
            modified_since_undo_point: false,
            undo_steps: Vec::new(),
            report: String::new(),
            live: true,
            raw_scratch: RefCell::new(String::with_capacity(128)),
        }
    }

    pub(crate) fn dialogue_len(&self) -> usize {
        self.dialogues_order.len()
    }

    pub(crate) fn dialogue(&self, idx: usize) -> &MacroDialogueLine {
        &self.lists.dialogues[self.dialogues_order[idx]]
    }

    pub(crate) fn dialogue_mut(&mut self, idx: usize) -> &mut MacroDialogueLine {
        let slot = self.dialogues_order[idx];
        &mut self.lists.dialogues[slot]
    }

    pub(crate) fn push_dialogue(&mut self, line: MacroDialogueLine) {
        let slot = self.lists.dialogues.len();
        self.lists.dialogues.push(line);
        self.dialogues_order.push(slot);
    }

    pub(crate) fn insert_dialogue(&mut self, at: isize, line: MacroDialogueLine) {
        let pos = at.clamp(0, self.dialogues_order.len() as isize) as usize;
        let slot = self.lists.dialogues.len();
        self.lists.dialogues.push(line);
        if pos < self.dialogues_order.len() {
            self.order_dirty = true;
        }
        self.dialogues_order.insert(pos, slot);
    }

    pub(crate) fn remove_dialogue(&mut self, idx: usize) {
        self.dialogues_order.remove(idx);
        self.order_dirty = true;
    }

    pub(crate) fn snapshot_dialogues(&self) -> Vec<MacroDialogueLine> {
        if !self.order_dirty {
            return self.lists.dialogues.clone();
        }
        self.dialogues_order
            .iter()
            .map(|&slot| self.lists.dialogues[slot].clone())
            .collect()
    }

    pub(crate) fn take_dialogues(&mut self) -> Vec<MacroDialogueLine> {
        if !self.order_dirty {
            self.dialogues_order.clear();
            return std::mem::take(&mut self.lists.dialogues);
        }
        let order = std::mem::take(&mut self.dialogues_order);
        let mut pool = std::mem::take(&mut self.lists.dialogues);
        let mut out = Vec::with_capacity(order.len());
        for slot in order {
            out.push(std::mem::take(&mut pool[slot]));
        }
        self.order_dirty = false;
        out
    }

    pub(crate) fn size(&self) -> usize {
        self.lists.info.len() + self.lists.styles.len() + self.dialogues_order.len()
    }
}

#[expect(clippy::large_enum_variant)]
pub(crate) enum Entry {
    Info(MacroInfoLine),
    Style(MacroStyleLine),
    Dialogue(MacroDialogueLine),
}

fn style_field(s: &MacroStyleLine, idx: usize) -> &str {
    s.fields.get(idx).map(String::as_str).unwrap_or("")
}

fn parse_f64_prefix(s: &str) -> f64 {
    let trimmed = s.trim_start();
    if let Ok(v) = trimmed.parse::<f64>() {
        return v;
    }
    let mut end = 0;
    let bytes = trimmed.as_bytes();
    if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
        end += 1;
    }
    let mut saw_dot = false;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_digit() {
            end += 1;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
            end += 1;
        } else {
            break;
        }
    }
    trimmed[..end].parse::<f64>().unwrap_or(0.0)
}

fn parse_i32_prefix(s: &str) -> i32 {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let mut end = 0;
    if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
        end += 1;
    }
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    trimmed[..end].parse::<i32>().unwrap_or(0)
}

pub(crate) fn line_to_lua(lua: &Lua, staged: &Staged, index: usize) -> Result<Option<Table>> {
    let lists = &staged.lists;
    let sinfo = lists.info.len();
    let styles = sinfo + lists.styles.len();
    if index >= staged.size() {
        return Ok(None);
    }
    if index < sinfo {
        let info = &lists.info[index];
        let raw = format!("{}: {}", info.key, info.value);
        return Ok(Some(push_info_table(
            lua,
            info.key.as_bytes(),
            info.value.as_bytes(),
            raw.as_bytes(),
        )?));
    }
    if index < styles {
        let s = &lists.styles[index - sinfo];
        let mut raw = String::from("Style: ");
        for (k, field) in s.fields.iter().enumerate() {
            if k > 0 {
                raw.push(',');
            }
            raw.push_str(field);
        }
        let c1 = ass_of(style_field(s, 3));
        let c2 = ass_of(style_field(s, 4));
        let c3 = ass_of(style_field(s, 5));
        let c4 = ass_of(style_field(s, 6));
        let mv = f64::from(parse_i32_prefix(style_field(s, 21)));
        return Ok(Some(push_style_table(
            lua,
            StyleLuaView {
                raw: raw.as_bytes(),
                name: style_field(s, 0).as_bytes(),
                fontname: style_field(s, 1).as_bytes(),
                fontsize: parse_f64_prefix(style_field(s, 2)),
                color1: c1.as_bytes(),
                color2: c2.as_bytes(),
                color3: c3.as_bytes(),
                color4: c4.as_bytes(),
                bold: parse_i32_prefix(style_field(s, 7)) != 0,
                italic: parse_i32_prefix(style_field(s, 8)) != 0,
                underline: parse_i32_prefix(style_field(s, 9)) != 0,
                strikeout: parse_i32_prefix(style_field(s, 10)) != 0,
                scale_x: f64::from(parse_i32_prefix(style_field(s, 11))),
                scale_y: f64::from(parse_i32_prefix(style_field(s, 12))),
                spacing: parse_f64_prefix(style_field(s, 13)),
                angle: parse_f64_prefix(style_field(s, 14)),
                borderstyle: f64::from(parse_i32_prefix(style_field(s, 15))),
                outline: parse_f64_prefix(style_field(s, 16)),
                shadow: parse_f64_prefix(style_field(s, 17)),
                align: f64::from(parse_i32_prefix(style_field(s, 18))),
                margin_l: f64::from(parse_i32_prefix(style_field(s, 19))),
                margin_r: f64::from(parse_i32_prefix(style_field(s, 20))),
                margin_v: mv,
                encoding: f64::from(parse_i32_prefix(style_field(s, 22))),
            },
        )?));
    }
    let d = staged.dialogue(index - styles);
    let mut raw_scratch = staged.raw_scratch.borrow_mut();
    let raw_bytes = if d.raw.is_empty() {
        raw_scratch.clear();
        write_rebuilt_raw(d, &mut raw_scratch);
        raw_scratch.as_bytes()
    } else {
        d.raw.as_bytes()
    };
    Ok(Some(push_dialogue_table(
        lua,
        DialogueLuaView {
            raw: raw_bytes,
            comment: d.comment,
            layer: d.layer,
            start_ms: d.start_ms,
            end_ms: d.end_ms,
            style: d.style.as_bytes(),
            actor: d.actor.as_bytes(),
            margin_l: d.margin_l,
            margin_r: d.margin_r,
            margin_v: d.margin_v,
            effect: d.effect.as_bytes(),
            text: d.text.as_bytes(),
            translation: d.translation.as_bytes(),
            extra: &d.extra,
        },
    )?))
}

fn get_string(tbl: &Table, name: &str, cls: &str) -> Result<String> {
    match tbl.get::<Value>(name)? {
        Value::String(s) => Ok(s.to_string_lossy()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Number(n) => Ok(format_lua_number(n)),
        _ => Err(Error::runtime(format!(
            "Invalid string '{name}' field in '{cls}' class subtitle line"
        ))),
    }
}

fn get_number(tbl: &Table, name: &str, cls: &str) -> Result<f64> {
    match tbl.get::<Value>(name)? {
        Value::Number(n) => Ok(n),
        Value::Integer(i) => Ok(i as f64),
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|t| t.trim().parse::<f64>().ok())
            .ok_or_else(|| {
                Error::runtime(format!(
                    "Invalid number '{name}' field in '{cls}' class subtitle line"
                ))
            }),
        _ => Err(Error::runtime(format!(
            "Invalid number '{name}' field in '{cls}' class subtitle line"
        ))),
    }
}

fn get_bool(tbl: &Table, name: &str, cls: &str) -> Result<bool> {
    match tbl.get::<Value>(name)? {
        Value::Boolean(b) => Ok(b),
        _ => Err(Error::runtime(format!(
            "Invalid boolean '{name}' field in '{cls}' class subtitle line"
        ))),
    }
}

fn extra_of(tbl: &Table) -> Result<Vec<(String, String)>> {
    let mut by_key = BTreeMap::new();
    match tbl.get::<Value>("extra")? {
        Value::Nil => {}
        Value::Table(extra) => {
            for pair in extra.pairs::<Value, Value>() {
                let (k, v) = pair?;
                if let Value::String(ks) = k {
                    let key = ks.to_string_lossy();
                    let val = match v {
                        Value::String(vs) => vs.to_string_lossy(),
                        Value::Integer(i) => i.to_string(),
                        Value::Number(n) => format_lua_number(n),
                        _ => "<not a string>".to_owned(),
                    };
                    by_key.insert(key, val);
                }
            }
        }
        _ => return Err(Error::runtime("dialogue extradata must be a table")),
    }
    Ok(by_key.into_iter().collect())
}

fn raw_field_to_string(scratch: &RawDialogueScratch, f: RawStyleField) -> String {
    match f {
        RawStyleField::Str { start, len } => {
            String::from_utf8_lossy(&scratch.bytes[start..start + len]).into_owned()
        }
        RawStyleField::Num(n) => format_lua_number(n),
        RawStyleField::Bool(_) | RawStyleField::Empty => String::new(),
    }
}

pub(crate) fn lua_to_line_fast(
    lua: &Lua,
    value: &Value,
    scratch: &mut RawDialogueScratch,
) -> Result<Option<Entry>> {
    if let Value::Table(tbl) = value
        && try_read_plain_dialogue_table(lua, tbl, scratch)?
    {
        return Ok(Some(Entry::Dialogue(MacroDialogueLine {
            comment: scratch.comment,
            layer: scratch.layer,
            start_ms: scratch.start_ms,
            end_ms: scratch.end_ms,
            style: raw_field_to_string(scratch, scratch.style),
            actor: raw_field_to_string(scratch, scratch.actor),
            margin_l: scratch.margin_l,
            margin_r: scratch.margin_r,
            margin_v: scratch.margin_v,
            effect: raw_field_to_string(scratch, scratch.effect),
            text: raw_field_to_string(scratch, scratch.text),
            translation: raw_field_to_string(scratch, scratch.translation),
            ..MacroDialogueLine::default()
        })));
    }
    lua_to_line(value)
}

pub(crate) fn lua_to_line(value: &Value) -> Result<Option<Entry>> {
    let Value::Table(tbl) = value else {
        return Err(Error::runtime("Cannot convert non table value"));
    };
    let cls = match tbl.get::<Value>("class")? {
        Value::String(s) => s.to_string_lossy().to_ascii_lowercase(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => format_lua_number(n),
        _ => return Err(Error::runtime("Table do not have class field")),
    };
    match cls.as_str() {
        "dialogue" => {
            let translation = match tbl.get::<Value>("text_translation")? {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(i) => i.to_string(),
                Value::Number(n) => format_lua_number(n),
                _ => String::new(),
            };
            Ok(Some(Entry::Dialogue(MacroDialogueLine {
                comment: get_bool(tbl, "comment", "dialogue")?,
                layer: get_number(tbl, "layer", "dialogue")? as i32,
                start_ms: get_number(tbl, "start_time", "dialogue")? as i64,
                end_ms: get_number(tbl, "end_time", "dialogue")? as i64,
                style: get_string(tbl, "style", "dialogue")?,
                actor: get_string(tbl, "actor", "dialogue")?,
                margin_l: get_number(tbl, "margin_l", "dialogue")? as i32,
                margin_r: get_number(tbl, "margin_r", "dialogue")? as i32,
                margin_v: get_number(tbl, "margin_t", "dialogue")? as i32,
                effect: get_string(tbl, "effect", "dialogue")?,
                text: get_string(tbl, "text", "dialogue")?,
                translation,
                extra: extra_of(tbl)?,
                made_at: None,
                ..MacroDialogueLine::default()
            })))
        }
        "style" => {
            let s = |n: &str| get_string(tbl, n, "style");
            let num = |n: &str| get_number(tbl, n, "style");
            let flag = |n: &str| -> Result<String> {
                Ok(if get_bool(tbl, n, "style")? {
                    "-1".to_owned()
                } else {
                    "0".to_owned()
                })
            };
            let hex = |v: &str| {
                let c = ass_color(v);
                format!("&H{:02X}{:02X}{:02X}{:02X}", c.a, c.b, c.g, c.r)
            };
            let name = s("name")?;
            let font = s("fontname")?;
            let size = num("fontsize")?;
            let c1 = s("color1")?;
            let c2 = s("color2")?;
            let c3 = s("color3")?;
            let c4 = s("color4")?;
            let bold = flag("bold")?;
            let italic = flag("italic")?;
            let underline = flag("underline")?;
            let strike = flag("strikeout")?;
            let sx = num("scale_x")?;
            let sy = num("scale_y")?;
            let spacing = num("spacing")?;
            let angle = num("angle")?;
            let border = num("borderstyle")? as i32;
            let outline = num("outline")?;
            let shadow = num("shadow")?;
            let align = num("align")? as i32;
            let ml = num("margin_l")? as i32;
            let mr = num("margin_r")? as i32;
            let mt = num("margin_t")? as i32;
            let mb = num("margin_b")? as i32;
            let enc = num("encoding")? as i32;
            Ok(Some(Entry::Style(MacroStyleLine {
                fields: vec![
                    name,
                    font,
                    format_lua_number(size),
                    hex(&c1),
                    hex(&c2),
                    hex(&c3),
                    hex(&c4),
                    bold,
                    italic,
                    underline,
                    strike,
                    format_lua_number(sx),
                    format_lua_number(sy),
                    format_lua_number(spacing),
                    format_lua_number(angle),
                    border.to_string(),
                    format_lua_number(outline),
                    format_lua_number(shadow),
                    align.to_string(),
                    ml.to_string(),
                    mr.to_string(),
                    mt.max(mb).to_string(),
                    enc.to_string(),
                ],
            })))
        }
        "info" => Ok(Some(Entry::Info(MacroInfoLine {
            key: get_string(tbl, "key", "info")?,
            value: get_string(tbl, "value", "info")?,
        }))),
        _ => Ok(None),
    }
}

pub(crate) fn push_syllable(lua: &Lua, syl: &KaraokeSyllable) -> Result<Table> {
    let tbl = lua.create_table_with_capacity(0, 6)?;
    tbl.set("duration", syl.duration)?;
    tbl.set("start_time", syl.start)?;
    tbl.set("end_time", syl.end)?;
    tbl.set("tag", syl.tag.as_str())?;
    tbl.set("text", syl.text.as_str())?;
    tbl.set("text_stripped", syl.stripped.as_str())?;
    Ok(tbl)
}

pub(crate) fn fill_karaoke_data(
    lua: &Lua,
    line_tbl: &Table,
    dialogue: &MacroDialogueLine,
) -> Result<()> {
    let text = if dialogue.text.is_empty() {
        dialogue.translation.as_str()
    } else {
        dialogue.text.as_str()
    };
    let syllables = karaoke_syllables(text, dialogue.start_ms, dialogue.end_ms);
    for (idx, syl) in syllables.iter().enumerate() {
        line_tbl.raw_set(idx as i64, push_syllable(lua, syl)?)?;
    }
    Ok(())
}

fn check_live(staged: &Staged, proxy: &Option<HostProxy>) -> Result<()> {
    if !staged.live {
        return Err(Error::runtime("the subtitles object is no longer valid"));
    }
    if let Some(p) = proxy
        && p.cancelled()
    {
        return Err(cancel_error());
    }
    Ok(())
}

fn check_allow_modify(staged: &mut Staged) -> Result<()> {
    if !staged.can_modify {
        return Err(Error::runtime("You cannot modify read-only subtitles"));
    }
    staged.modified_since_undo_point = true;
    Ok(())
}

fn remove_index(staged: &mut Staged, idx: usize) {
    let sinfo = staged.lists.info.len();
    let styles = sinfo + staged.lists.styles.len();
    if idx < sinfo {
        staged.lists.info.remove(idx);
    } else if idx < styles {
        staged.lists.styles.remove(idx - sinfo);
    } else if idx < staged.size() {
        staged.remove_dialogue(idx - styles);
    }
}

fn insert_at<T>(list: &mut Vec<T>, at: isize, value: T) {
    let pos = at.clamp(0, list.len() as isize) as usize;
    list.insert(pos, value);
}

#[derive(Clone)]
pub(crate) struct SubsHandle {
    pub staged: Rc<RefCell<Staged>>,
    pub proxy: Rc<RefCell<Option<HostProxy>>>,
}

impl SubsHandle {
    fn do_delete(&self, args: MultiValue) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        check_allow_modify(&mut staged)?;
        let total = staged.size() as i64;
        let mut ids: Vec<usize> = Vec::new();
        if args.len() == 1
            && let Some(Value::Table(tbl)) = args.front()
        {
            for pair in tbl.pairs::<Value, Value>() {
                let (_, v) = pair?;
                let n = match v {
                    Value::Integer(i) => i,
                    Value::Number(f) => f as i64,
                    _ => 0,
                };
                if n <= 0 || n > total {
                    return Err(Error::runtime("Line index is out of range"));
                }
                ids.push((n - 1) as usize);
            }
        } else {
            for v in args.iter() {
                let n = match v {
                    Value::Integer(i) => *i,
                    Value::Number(f) => *f as i64,
                    _ => return Err(Error::runtime("You trying to delete non number line")),
                };
                if n <= 0 || n > total {
                    return Err(Error::runtime("Out of range line index"));
                }
                ids.push((n - 1) as usize);
            }
        }
        ids.sort_unstable();
        for idx in ids.into_iter().rev() {
            remove_index(&mut staged, idx);
        }
        Ok(())
    }

    fn do_delete_range(&self, a: Value, b: Value) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        check_allow_modify(&mut staged)?;
        let a = match a {
            Value::Integer(i) => i,
            Value::Number(f) => f as i64,
            _ => {
                return Err(Error::runtime(
                    "Non number argument of function DeleteRange",
                ));
            }
        };
        let b = match b {
            Value::Integer(i) => i,
            Value::Number(f) => f as i64,
            _ => {
                return Err(Error::runtime(
                    "Non number argument of function DeleteRange",
                ));
            }
        };
        let all = staged.size() as i64 + 1;
        let start = a.max(1);
        let end = b.min(all);
        for i in (start - 1..end).rev() {
            if i >= 0 {
                remove_index(&mut staged, i as usize);
            }
        }
        Ok(())
    }

    fn do_append(&self, lua: &Lua, args: MultiValue) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        check_allow_modify(&mut staged)?;
        let mut scratch = RawDialogueScratch::default();
        for v in args.iter() {
            let Some(entry) = lua_to_line_fast(lua, v, &mut scratch)? else {
                continue;
            };
            match entry {
                Entry::Info(line) => staged.lists.info.push(line),
                Entry::Style(line) => staged.lists.styles.push(line),
                Entry::Dialogue(line) => staged.push_dialogue(line),
            }
        }
        Ok(())
    }

    fn do_insert(&self, lua: &Lua, mut args: MultiValue) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        check_allow_modify(&mut staged)?;
        let first = args
            .pop_front()
            .ok_or_else(|| Error::runtime("Cannot put non numeric index"))?;
        let start = match first {
            Value::Integer(i) => i as isize - 1,
            Value::Number(f) => f as isize - 1,
            _ => return Err(Error::runtime("Cannot put non numeric index")),
        };
        if start < 0 || (start as usize) > staged.size() {
            return Err(Error::runtime("Out of range line index"));
        }
        let mut scratch = RawDialogueScratch::default();
        if args.len() > 1 {
            let sinfo = staged.lists.info.len() as isize;
            let styles = sinfo + staged.lists.styles.len() as isize;
            if start >= styles {
                let mut entries = Vec::with_capacity(args.len());
                let mut all_dialogue = true;
                for v in args.iter() {
                    let Some(entry) = lua_to_line_fast(lua, v, &mut scratch)? else {
                        return Err(Error::runtime("You trying to put line of unknown class"));
                    };
                    if !matches!(entry, Entry::Dialogue(_)) {
                        all_dialogue = false;
                    }
                    entries.push(entry);
                }
                if all_dialogue {
                    let pos = ((start - styles).clamp(0, staged.dialogue_len() as isize)) as usize;
                    let base = staged.lists.dialogues.len();
                    let count = entries.len();
                    staged.lists.dialogues.reserve(count);
                    for entry in entries {
                        if let Entry::Dialogue(line) = entry {
                            staged.lists.dialogues.push(line);
                        }
                    }
                    if pos < staged.dialogues_order.len() {
                        staged.order_dirty = true;
                    }
                    staged.dialogues_order.splice(pos..pos, base..base + count);
                    return Ok(());
                }
                for (offset, entry) in entries.into_iter().enumerate() {
                    let pos = start + offset as isize;
                    let sinfo = staged.lists.info.len() as isize;
                    let styles = sinfo + staged.lists.styles.len() as isize;
                    match entry {
                        Entry::Info(line) => insert_at(&mut staged.lists.info, pos, line),
                        Entry::Style(line) => {
                            insert_at(&mut staged.lists.styles, pos - sinfo, line)
                        }
                        Entry::Dialogue(line) => staged.insert_dialogue(pos - styles, line),
                    }
                }
                return Ok(());
            }
        }
        for (offset, v) in args.iter().enumerate() {
            let pos = start + offset as isize;
            let Some(entry) = lua_to_line_fast(lua, v, &mut scratch)? else {
                return Err(Error::runtime("You trying to put line of unknown class"));
            };
            let sinfo = staged.lists.info.len() as isize;
            let styles = sinfo + staged.lists.styles.len() as isize;
            match entry {
                Entry::Info(line) => insert_at(&mut staged.lists.info, pos, line),
                Entry::Style(line) => insert_at(&mut staged.lists.styles, pos - sinfo, line),
                Entry::Dialogue(line) => staged.insert_dialogue(pos - styles, line),
            }
        }
        Ok(())
    }

    fn do_script_resolution(&self) -> Result<(i32, i32)> {
        let proxy_opt = self.proxy.borrow().clone();
        {
            let staged = self.staged.borrow();
            check_live(&staged, &proxy_opt)?;
        }
        let mut r = written_staged_script_resolution(&self.staged.borrow().lists.info);
        if lacks_script_resolution(r) {
            let reply = if let Some(p) = &proxy_opt {
                match p.ask_host(HostServiceRequest {
                    service: HostService::ScriptResolution,
                    integers: vec![i64::from(r.width), i64::from(r.height)],
                    ..HostServiceRequest::default()
                }) {
                    Ok(reply) => reply,
                    Err(hikari_helper_framing::Outcome::Cancelled) => return Err(cancel_error()),
                    Err(_) => {
                        return Err(Error::runtime("script_resolution: host service failed"));
                    }
                }
            } else {
                None
            };
            let chosen = Resolution {
                width: reply
                    .as_ref()
                    .and_then(|rep| rep.integers.first().copied())
                    .unwrap_or(0) as i32,
                height: reply
                    .as_ref()
                    .and_then(|rep| rep.integers.get(1).copied())
                    .unwrap_or(0) as i32,
            };
            let mut staged = self.staged.borrow_mut();
            let has_dialogue = (0..staged.dialogue_len()).any(|k| !staged.dialogue(k).comment);
            r = if lacks_script_resolution(chosen) {
                layout_staged_resolution(&staged.lists.info, has_dialogue, None)
            } else {
                chosen
            };
            set_staged_script_resolution(&mut staged.lists.info, r);
        }
        Ok((r.width, r.height))
    }

    pub(crate) fn hikari_sources(&self, lua: &Lua) -> Result<Table> {
        let staged = self.staged.borrow();
        check_live(&staged, &self.proxy.borrow())?;
        let offset = (staged.lists.info.len() + staged.lists.styles.len()) as i64 + 1;
        let mut at = HashMap::new();
        for k in 0..staged.dialogue_len() {
            let d = staged.dialogue(k);
            if d.id != 0 {
                at.insert(d.id, offset + k as i64);
            }
        }
        let tbl = lua.create_table()?;
        for k in 0..staged.dialogue_len() {
            let d = staged.dialogue(k);
            if d.generated_from != 0
                && let Some(&src_idx) = at.get(&d.generated_from)
            {
                tbl.raw_set(offset + k as i64, src_idx)?;
            }
        }
        Ok(tbl)
    }

    pub(crate) fn hikari_set_source(&self, line_arg: i64, source_arg: i64) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        check_allow_modify(&mut staged)?;
        let styles = (staged.lists.info.len() + staged.lists.styles.len()) as i64;
        let total = staged.size() as i64;
        let line_i = line_arg - 1;
        if line_i < styles || line_i >= total {
            return Err(Error::runtime(format!(
                "Line {line_arg} is not a dialogue line"
            )));
        }
        let source_i = source_arg - 1;
        if source_i < styles || source_i >= total {
            return Err(Error::runtime(format!(
                "Line {source_arg} is not a dialogue line"
            )));
        }
        let line_slot = (line_i - styles) as usize;
        let source_slot = (source_i - styles) as usize;
        if staged.dialogue(line_slot).id != 0 {
            return Err(Error::runtime(format!(
                "Line {line_arg} is a Line of the Document, not one the macro added"
            )));
        }
        let source_id = staged.dialogue(source_slot).id;
        if source_id == 0 {
            return Err(Error::runtime(format!(
                "Line {source_arg} is not a Line of the Document"
            )));
        }
        staged.dialogue_mut(line_slot).generated_from = source_id;
        Ok(())
    }

    /// Says where the Line that was added last was made, and answers the bytes of its text.
    pub(crate) fn set_made_at(&self, line_arg: i64, made_at: MadeAt) -> usize {
        let mut staged = self.staged.borrow_mut();
        let styles = (staged.lists.info.len() + staged.lists.styles.len()) as i64;
        if (styles + 1..=staged.size() as i64).contains(&line_arg) {
            let slot = (line_arg - 1 - styles) as usize;
            let line = staged.dialogue_mut(slot);
            line.made_at = Some(made_at);
            return line.text.len();
        }
        0
    }

    pub(crate) fn hikari_report(&self, text: String) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        check_live(&staged, &self.proxy.borrow())?;
        staged.report = text;
        Ok(())
    }

    pub(crate) fn set_undo_point(&self, description: String) -> Result<()> {
        let mut staged = self.staged.borrow_mut();
        if !staged.live || !staged.can_set_undo {
            return Err(Error::runtime(
                "Attempt to set an undo point in a context where it makes no sense to do so.",
            ));
        }
        check_live(&staged, &self.proxy.borrow())?;
        if !staged.modified_since_undo_point {
            return Ok(());
        }
        let step = MacroUndoStep {
            description,
            info: staged.lists.info.clone(),
            styles: staged.lists.styles.clone(),
            dialogues: staged.snapshot_dialogues(),
        };
        staged.undo_steps.push(step);
        staged.modified_since_undo_point = false;
        Ok(())
    }
}

struct SubsFastBackend {
    handle: SubsHandle,
    raw_buf: RefCell<String>,
}

impl SubsFastBackend {
    fn check_live_err(&self, staged: &Staged, err: &mut String) -> bool {
        if !staged.live {
            err.push_str("the subtitles object is no longer valid");
            return false;
        }
        if let Some(p) = self.handle.proxy.borrow().as_ref()
            && p.cancelled()
        {
            err.push_str(CANCEL_MARKER);
            return false;
        }
        true
    }
}

impl FastSubsBackend for SubsFastBackend {
    fn len(&self, err: &mut String) -> Option<usize> {
        let staged = self.handle.staged.borrow();
        if !self.check_live_err(&staged, err) {
            return None;
        }
        Some(staged.size())
    }

    fn load_one_based(&self, index: i64, scratch: &mut FastSubsScratch) -> FastSubsItem {
        scratch.reset();
        let staged = self.handle.staged.borrow();
        if !self.check_live_err(&staged, &mut scratch.err) {
            return FastSubsItem::Err;
        }
        if index <= 0 {
            return FastSubsItem::None;
        }
        let idx = (index - 1) as usize;
        if idx >= staged.size() {
            return FastSubsItem::None;
        }
        let lists = &staged.lists;
        let sinfo = lists.info.len();
        let styles = sinfo + lists.styles.len();
        if idx < sinfo {
            let info = &lists.info[idx];
            let mut raw = self.raw_buf.borrow_mut();
            raw.clear();
            raw.push_str(&info.key);
            raw.push_str(": ");
            raw.push_str(&info.value);
            scratch.info = FastInfoSlots {
                raw: scratch.push_bytes(raw.as_bytes()),
                key: scratch.push_bytes(info.key.as_bytes()),
                value: scratch.push_bytes(info.value.as_bytes()),
            };
            return FastSubsItem::Info;
        }
        if idx < styles {
            let s = &lists.styles[idx - sinfo];
            let mut raw = self.raw_buf.borrow_mut();
            raw.clear();
            raw.push_str("Style: ");
            for (k, field) in s.fields.iter().enumerate() {
                if k > 0 {
                    raw.push(',');
                }
                raw.push_str(field);
            }
            let c1 = ass_of(style_field(s, 3));
            let c2 = ass_of(style_field(s, 4));
            let c3 = ass_of(style_field(s, 5));
            let c4 = ass_of(style_field(s, 6));
            let mv = f64::from(parse_i32_prefix(style_field(s, 21)));
            scratch.style = FastStyleSlots {
                raw: scratch.push_bytes(raw.as_bytes()),
                name: scratch.push_bytes(style_field(s, 0).as_bytes()),
                fontname: scratch.push_bytes(style_field(s, 1).as_bytes()),
                fontsize: parse_f64_prefix(style_field(s, 2)),
                color1: scratch.push_bytes(c1.as_bytes()),
                color2: scratch.push_bytes(c2.as_bytes()),
                color3: scratch.push_bytes(c3.as_bytes()),
                color4: scratch.push_bytes(c4.as_bytes()),
                bold: parse_i32_prefix(style_field(s, 7)) != 0,
                italic: parse_i32_prefix(style_field(s, 8)) != 0,
                underline: parse_i32_prefix(style_field(s, 9)) != 0,
                strikeout: parse_i32_prefix(style_field(s, 10)) != 0,
                scale_x: f64::from(parse_i32_prefix(style_field(s, 11))),
                scale_y: f64::from(parse_i32_prefix(style_field(s, 12))),
                spacing: parse_f64_prefix(style_field(s, 13)),
                angle: parse_f64_prefix(style_field(s, 14)),
                borderstyle: f64::from(parse_i32_prefix(style_field(s, 15))),
                outline: parse_f64_prefix(style_field(s, 16)),
                shadow: parse_f64_prefix(style_field(s, 17)),
                align: f64::from(parse_i32_prefix(style_field(s, 18))),
                margin_l: f64::from(parse_i32_prefix(style_field(s, 19))),
                margin_r: f64::from(parse_i32_prefix(style_field(s, 20))),
                margin_v: mv,
                encoding: f64::from(parse_i32_prefix(style_field(s, 22))),
            };
            return FastSubsItem::Style;
        }
        let d = staged.dialogue(idx - styles);
        let raw_range = if d.raw.is_empty() {
            let mut raw = self.raw_buf.borrow_mut();
            raw.clear();
            write_rebuilt_raw(d, &mut raw);
            scratch.push_bytes(raw.as_bytes())
        } else {
            scratch.push_bytes(d.raw.as_bytes())
        };
        scratch.dialogue = FastDialogueSlots {
            raw: raw_range,
            comment: d.comment,
            layer: d.layer,
            start_ms: d.start_ms,
            end_ms: d.end_ms,
            style: scratch.push_bytes(d.style.as_bytes()),
            actor: scratch.push_bytes(d.actor.as_bytes()),
            margin_l: d.margin_l,
            margin_r: d.margin_r,
            margin_v: d.margin_v,
            effect: scratch.push_bytes(d.effect.as_bytes()),
            text: scratch.push_bytes(d.text.as_bytes()),
            translation: scratch.push_bytes(d.translation.as_bytes()),
        };
        if !d.extra.is_empty() {
            scratch.extra.reserve(d.extra.len());
            for (k, v) in &d.extra {
                let kr = scratch.push_bytes(k.as_bytes());
                let vr = scratch.push_bytes(v.as_bytes());
                scratch.extra.push((kr, vr));
            }
        }
        FastSubsItem::Dialogue
    }
}

pub(crate) fn create_subtitles_userdata(lua: &Lua, handle: SubsHandle) -> Result<Value> {
    if let Ok(cached) = lua.named_registry_value::<Value>("__hikari_subs_ud")
        && !matches!(cached, Value::Nil)
    {
        return Ok(cached);
    }
    let methods = lua.create_table_with_capacity(0, 6)?;
    {
        let h = handle.clone();
        methods.raw_set(
            "delete",
            lua.create_function(move |_, args: MultiValue| h.do_delete(args))?,
        )?;
    }
    {
        let h = handle.clone();
        methods.raw_set(
            "deleterange",
            lua.create_function(move |_, (a, b): (Value, Value)| h.do_delete_range(a, b))?,
        )?;
    }
    {
        let h = handle.clone();
        methods.raw_set(
            "append",
            lua.create_function(move |lua, args: MultiValue| h.do_append(lua, args))?,
        )?;
    }
    {
        let h = handle.clone();
        methods.raw_set(
            "insert",
            lua.create_function(move |lua, args: MultiValue| h.do_insert(lua, args))?,
        )?;
    }
    {
        let h = handle.clone();
        methods.raw_set(
            "lengths",
            lua.create_function(move |_, ()| {
                let st = h.staged.borrow();
                check_live(&st, &h.proxy.borrow())?;
                Ok((
                    st.lists.info.len() as i64,
                    st.lists.styles.len() as i64,
                    st.dialogue_len() as i64,
                ))
            })?,
        )?;
    }
    {
        let h = handle.clone();
        methods.raw_set(
            "script_resolution",
            lua.create_function(move |_, ()| h.do_script_resolution())?,
        )?;
    }

    let newindex = {
        let h = handle.clone();
        let scratch = RefCell::new(RawDialogueScratch::default());
        lua.create_function(move |lua, (_, key, val): (Value, Value, Value)| {
            {
                let staged = h.staged.borrow();
                check_live(&staged, &h.proxy.borrow())?;
            }
            let n = match key {
                Value::Integer(i) => i,
                Value::Number(f) => f as i64,
                _ => return Err(Error::runtime("You cannot write usnig non number index")),
            };
            if n < 0 {
                let mut args = MultiValue::with_capacity(2);
                args.push_back(Value::Integer(-n));
                args.push_back(val);
                return h.do_insert(lua, args);
            }
            if n == 0 {
                let mut args = MultiValue::with_capacity(1);
                args.push_back(val);
                return h.do_append(lua, args);
            }
            if matches!(val, Value::Nil) {
                let mut args = MultiValue::with_capacity(1);
                args.push_back(Value::Integer(n));
                return h.do_delete(args);
            }
            let mut staged = h.staged.borrow_mut();
            check_allow_modify(&mut staged)?;
            let entry = lua_to_line_fast(lua, &val, &mut scratch.borrow_mut())?;
            let i = (n - 1) as usize;
            let sinfo = staged.lists.info.len();
            let styles = sinfo + staged.lists.styles.len();
            if i >= staged.size() {
                return Err(Error::runtime("Line index is out of range"));
            }
            let slot = if i < sinfo {
                "info"
            } else if i < styles {
                "styles"
            } else {
                "dialogs"
            };
            match entry {
                Some(Entry::Info(line)) if i < sinfo => {
                    staged.lists.info[i] = line;
                    Ok(())
                }
                Some(Entry::Style(line)) if i >= sinfo && i < styles => {
                    staged.lists.styles[i - sinfo] = line;
                    Ok(())
                }
                Some(Entry::Dialogue(mut line)) if i >= styles => {
                    let existing = staged.dialogue_mut(i - styles);
                    line.id = existing.id;
                    line.generated_from = existing.generated_from;
                    line.made_at = existing.made_at.take();
                    line.raw = std::mem::take(&mut existing.raw);
                    *existing = line;
                    Ok(())
                }
                other => {
                    let given = match other {
                        Some(Entry::Info(_)) => "info",
                        Some(Entry::Style(_)) => "styles",
                        _ => "dialogs",
                    };
                    Err(Error::runtime(format!(
                        "Cannot add a line of class {given} to a field of class {slot}"
                    )))
                }
            }
        })?
    };

    let ipairs = {
        let h = handle.clone();
        let iter: Function = lua.create_function(move |lua, (_, i): (Value, i64)| {
            let staged = h.staged.borrow();
            check_live(&staged, &h.proxy.borrow())?;
            if i < 0 || (i as usize) >= staged.size() {
                return Ok((Value::Nil, Value::Nil));
            }
            let next_tbl = line_to_lua(lua, &staged, i as usize)?
                .map(Value::Table)
                .unwrap_or(Value::Nil);
            Ok((Value::Integer(i + 1), next_tbl))
        })?;
        lua.create_function(move |_, ud: Value| Ok((iter.clone(), ud, 0i64)))?
    };

    let ud = create_fast_subs_userdata(
        lua,
        Box::new(SubsFastBackend {
            handle,
            raw_buf: RefCell::new(String::with_capacity(128)),
        }),
        methods,
        newindex,
        ipairs,
    )?;
    lua.set_named_registry_value("__hikari_subs_ud", ud.clone())?;
    Ok(ud)
}
