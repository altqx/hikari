use crate::dialog::ass_color;
use crate::host_proxy::HostProxy;
use crate::runtime::{SharedState, lift_plain, wrap_plain};
use crate::subs::{Entry, cancel_error, fill_karaoke_data, lua_to_line};
use hikari_automation::extents_cache::ExtentsCacheResult;
use hikari_automation::karaoke_layout::{
    Highlight, KaraFuri, Layout, LayoutMeasurer, Line, LineOptions, MeasuresList,
};
use hikari_automation::karaoke_templates::number_text;
use hikari_automation::script_resolution::Resolution;
use hikari_helper_framing::Outcome;
use hikari_lua_protocol::{HostServiceRequest, MacroDialogueLine, MacroStyleLine};
use hikari_luajit::mlua::{
    Error, Function, Lua, MultiValue, ObjectLike as _, Result, Table, Value,
};

pub(crate) const REG_HOST_TEXT_EXTENTS: &str = "__hikari_host_text_extents";
pub(crate) const REG_HOST_PARSE_KARAOKE: &str = "__hikari_host_parse_karaoke_data";
pub(crate) const REG_HOST_DEBUG_OUT: &str = "__hikari_host_debug_out";

#[derive(Debug, Default)]
pub(crate) struct Head {
    pub(crate) first_style: i64,
    pub(crate) furigana_added: Vec<String>,
    pub(crate) video: Option<Resolution>,
}

pub(crate) struct HelperLayoutMeasurer<'a> {
    shared: &'a SharedState,
    proxy: Option<HostProxy>,
    pub(crate) failure: Option<Outcome>,
}

impl<'a> HelperLayoutMeasurer<'a> {
    pub(crate) fn new(shared: &'a SharedState) -> Self {
        let proxy = shared.current_service_proxy();
        Self {
            shared,
            proxy,
            failure: None,
        }
    }

    pub(crate) fn check_failure(&self) -> Result<()> {
        match self.failure {
            None => Ok(()),
            Some(Outcome::Cancelled) => Err(cancel_error()),
            Some(_) => Err(Error::runtime("aegisub.text_extents: host service failed")),
        }
    }
}

impl LayoutMeasurer for HelperLayoutMeasurer<'_> {
    fn measure_layout(&mut self, style: &[String], text: &str) -> ExtentsCacheResult {
        if self.failure.is_some() {
            return ExtentsCacheResult::default();
        }
        let proxy = &self.proxy;
        let mut ask = |req: HostServiceRequest| match proxy {
            Some(p) => p.ask_host(req),
            None => Ok(None),
        };
        match self
            .shared
            .script
            .borrow_mut()
            .caches
            .measure_layout_cached(style, text, &mut ask)
        {
            Ok(res) => res,
            Err(outcome) => {
                self.failure = Some(outcome);
                ExtentsCacheResult::default()
            }
        }
    }
}

fn parse_double_prefix(s: &str) -> f64 {
    let text = s.trim_start();
    if let Ok(v) = text.parse::<f64>() {
        return v;
    }
    let bytes = text.as_bytes();
    let mut end = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end += 1;
    }
    let mut saw_digit = false;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        saw_digit = true;
        end += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            saw_digit = true;
            end += 1;
        }
    }
    if !saw_digit {
        return 0.0;
    }
    text[..end].parse::<f64>().unwrap_or(0.0)
}

fn atoi_prefix(s: &str) -> i32 {
    let text = s.trim_start();
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    let (neg, start) = match bytes[0] {
        b'-' => (true, 1),
        b'+' => (false, 1),
        _ => (false, 0),
    };
    let mut acc = 0i64;
    for &b in &bytes[start..] {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg {
        (-acc).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    } else {
        acc.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

pub(crate) fn canonical_style(fields: &[String]) -> Vec<String> {
    let field = |i: usize| fields.get(i).map(String::as_str).unwrap_or("");
    let number = |i: usize| number_text(parse_double_prefix(field(i)));
    let integer = |i: usize| atoi_prefix(field(i));
    let colour = |i: usize| {
        let c = ass_color(field(i));
        format!("&H{:02X}{:02X}{:02X}{:02X}", c.a, c.b, c.g, c.r)
    };
    let flag = |i: usize| {
        if integer(i) != 0 {
            "-1".to_owned()
        } else {
            "0".to_owned()
        }
    };
    vec![
        field(0).to_owned(),
        field(1).to_owned(),
        number(2),
        colour(3),
        colour(4),
        colour(5),
        colour(6),
        flag(7),
        flag(8),
        flag(9),
        flag(10),
        number_text(f64::from(integer(11))),
        number_text(f64::from(integer(12))),
        number(13),
        number(14),
        integer(15).to_string(),
        number(16),
        number(17),
        integer(18).to_string(),
        integer(19).to_string(),
        integer(20).to_string(),
        integer(21).to_string(),
        integer(22).to_string(),
    ]
}

pub(crate) fn karaoke_source(dialogue: &MacroDialogueLine) -> MacroDialogueLine {
    let mut out = dialogue.clone();
    if out.text.is_empty() {
        out.text = out.translation.clone();
    }
    out
}

pub(crate) fn staged_layout(shared: &SharedState, video: Option<Resolution>) -> Layout {
    let staged = shared.subs.staged.borrow();
    let styles: Vec<MacroStyleLine> = staged
        .lists
        .styles
        .iter()
        .map(|s| MacroStyleLine {
            fields: canonical_style(&s.fields),
        })
        .collect();
    Layout::from_macro_snapshot(&staged.lists.info, &styles, video)
}

pub(crate) fn lay_line(
    shared: &SharedState,
    layout: &Layout,
    dialogue: &MacroDialogueLine,
    li: f64,
    problems: &mut Vec<String>,
) -> Result<Line> {
    let source = karaoke_source(dialogue);
    let mut measurer = HelperLayoutMeasurer::new(shared);
    let out = layout.line(&source, li, LineOptions::default(), &mut measurer, problems);
    measurer.check_failure()?;
    Ok(out)
}

fn push_as_constructor(lua: &Lua) -> Result<Table> {
    lua.create_table_with_capacity(0, 1)
}

fn push_list(lua: &Lua) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("n", 0.0f64)?;
    Ok(t)
}

fn copy_table(lua: &Lua, source: &Table) -> Result<Table> {
    let out = lua.create_table()?;
    for pair in source.pairs::<Value, Value>() {
        let (k, v) = pair?;
        out.set(k, v)?;
    }
    Ok(out)
}

fn value_as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(f) => Some(number_text(*f)),
        _ => None,
    }
}

fn value_as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(f) => Some(*f),
        Value::String(s) => s.to_string_lossy().trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn string_field(table: &Table, name: &str) -> Result<String> {
    let v: Value = table.get(name)?;
    Ok(value_as_string(&v).unwrap_or_default())
}

fn number_field(table: &Table, name: &str) -> Result<f64> {
    let v: Value = table.get(name)?;
    value_as_number(&v).ok_or_else(|| {
        Error::runtime(format!(
            "attempt to perform arithmetic on field '{}' (a {} value)",
            name,
            v.type_name()
        ))
    })
}

fn debug_out(lua: &Lua, level: i64, text: &str) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let debug: Table = aegisub.get("debug")?;
    let out: Function = debug.get("out")?;
    out.call::<()>((level, text))
}

fn cancelled(lua: &Lua) -> Result<bool> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let progress: Table = aegisub.get("progress")?;
    let is_cancelled: Function = progress.get("is_cancelled")?;
    is_cancelled.call::<bool>(())
}

fn furigana_scale(lua: &Lua) -> Result<f64> {
    let k: Value = lua.globals().get("karaskel")?;
    let Value::Table(karaskel) = k else {
        return Ok(0.5);
    };
    let v: Value = karaskel.get("furigana_scale")?;
    let truthy = !matches!(v, Value::Nil | Value::Boolean(false));
    if !truthy {
        karaskel.set("furigana_scale", 0.5f64)?;
        let v2: Value = karaskel.get("furigana_scale")?;
        return Ok(value_as_number(&v2).unwrap_or(0.5));
    }
    Ok(value_as_number(&v).unwrap_or(0.5))
}

fn push_highlight(lua: &Lua, h: Highlight) -> Result<Table> {
    let t = push_as_constructor(lua)?;
    t.set("start_time", h.start)?;
    t.set("end_time", h.end)?;
    t.set("duration", h.duration)?;
    Ok(t)
}

fn subs_len(lua: &Lua, subs: &Value) -> Result<i64> {
    let len_fn: Function = match lua.named_registry_value::<Function>("__hikari_len_fn") {
        Ok(f) => f,
        Err(_) => {
            let f: Function = lua.load("return function(s) return #s end").eval()?;
            lua.set_named_registry_value("__hikari_len_fn", f.clone())?;
            f
        }
    };
    len_fn.call::<i64>(subs.clone())
}

fn subs_get_row(subs: &Value, index: i64) -> Result<Value> {
    match subs {
        Value::UserData(ud) => ud.get::<Value>(index),
        Value::Table(tbl) => tbl.get::<Value>(index),
        _ => Ok(Value::Nil),
    }
}

fn subs_set_row(subs: &Value, index: i64, val: Value) -> Result<()> {
    match subs {
        Value::UserData(ud) => ud.set(index, val),
        Value::Table(tbl) => tbl.set(index, val),
        _ => Err(Error::runtime("cannot index subtitles")),
    }
}

fn subs_script_resolution(subs: &Value) -> Result<(f64, f64)> {
    let f: Function = match subs {
        Value::UserData(ud) => ud.get("script_resolution")?,
        Value::Table(tbl) => tbl.get("script_resolution")?,
        _ => return Err(Error::runtime("subs lacks script_resolution")),
    };
    f.call::<(f64, f64)>(())
}

pub(crate) fn push_karaskel_head(
    lua: &Lua,
    subs: &Value,
    generate_furigana: bool,
    rows: Option<&Table>,
    cancel_check: Option<&Function>,
) -> Result<(Table, Table, Head)> {
    let mut head = Head::default();
    let scale = furigana_scale(lua)?;
    let meta = push_as_constructor(lua)?;
    meta.set("res_x", 0.0f64)?;
    meta.set("res_y", 0.0f64)?;
    meta.set("video_x_correct_factor", 1.0f64)?;
    let styles = push_list(lua)?;
    let mut toinsert: Vec<Table> = Vec::new();
    let mut count = 0i64;
    let mut first_style: Option<i64> = None;

    let size = if let Some(r) = rows {
        r.raw_len() as i64
    } else {
        subs_len(lua, subs)?
    };
    for i in 1..=size {
        if let Some(check) = cancel_check {
            check.call::<()>(())?;
        } else if cancelled(lua)? {
            return Err(Error::runtime("User cancelled"));
        }
        let row_val = if let Some(r) = rows {
            r.raw_get::<Value>(i)?
        } else {
            subs_get_row(subs, i)?
        };
        let Value::Table(l) = row_val else {
            break;
        };
        let kind = string_field(&l, "class")?;
        if kind == "style" {
            if first_style.is_none() {
                first_style = Some(i);
            }
            count += 1;
            styles.raw_set(count, l.clone())?;
            styles.set("n", count as f64)?;
            let name = string_field(&l, "name")?;
            styles.set(name.as_str(), l.clone())?;
            let margin_t: Value = l.get("margin_t")?;
            l.set("margin_v", margin_t)?;
            if generate_furigana && !name.contains("furigana") {
                debug_out(
                    lua,
                    5,
                    &format!("Creating furigana style for style: {name}\n"),
                )?;
                let fs = copy_table(lua, &l)?;
                fs.set("fontsize", number_field(&l, "fontsize")? * scale)?;
                fs.set("outline", number_field(&l, "outline")? * scale)?;
                fs.set("shadow", number_field(&l, "shadow")? * scale)?;
                fs.set("name", format!("{name}-furigana"))?;
                toinsert.push(fs);
            }
        } else if kind == "info" {
            let key = string_field(&l, "key")?.to_ascii_lowercase();
            let value: Value = l.get("value")?;
            meta.set(key, value)?;
        } else {
            break;
        }
    }
    let Some(first) = first_style else {
        return Err(Error::runtime(
            "Karaskel error: No styles were found in the file, bug?!",
        ));
    };
    for fs in toinsert {
        let name = string_field(&fs, "name")?;
        let existing: Value = styles.get(name.as_str())?;
        let known = !matches!(existing, Value::Nil | Value::Boolean(false));
        if !known {
            head.furigana_added.push(name.clone());
            count += 1;
            styles.raw_set(count, fs.clone())?;
            styles.set("n", count as f64)?;
            styles.set(name, fs.clone())?;
            subs_set_row(subs, -first, Value::Table(fs))?;
        }
    }

    let (res_x, res_y) = subs_script_resolution(subs)?;
    meta.set("res_y", res_y)?;
    meta.set("res_x", res_x)?;
    head.first_style = first;
    head.furigana_added.reverse();

    let aegisub: Table = lua.globals().get("aegisub")?;
    let video_size: Function = aegisub.get("video_size")?;
    let (vx, vy): (Value, Value) = video_size.call(())?;
    if !matches!(vy, Value::Nil | Value::Boolean(false)) {
        let video_x = value_as_number(&vx).unwrap_or(0.0);
        let video_y = value_as_number(&vy).unwrap_or(0.0);
        meta.set(
            "video_x_correct_factor",
            (video_y / video_x) / (res_y / res_x),
        )?;
        head.video = Some(Resolution {
            width: video_x as i32,
            height: video_y as i32,
        });
    }
    let factor = number_field(&meta, "video_x_correct_factor").unwrap_or(1.0);
    debug_out(
        lua,
        4,
        &format!("Karaskel: Video X correction factor = {factor:.6}\n\n"),
    )?;
    Ok((meta, styles, head))
}

pub(crate) fn drop_added_furigana(styles: &Table, head: &Head) -> Result<()> {
    let mut n = number_field(styles, "n")? as i64;
    for name in &head.furigana_added {
        styles.set(name.as_str(), Value::Nil)?;
        styles.raw_set(n, Value::Nil)?;
        n -= 1;
    }
    styles.set("n", n as f64)?;
    Ok(())
}

fn list_push(list: &Table, value: Value) -> Result<i64> {
    let n = number_field(list, "n")? as i64 + 1;
    list.set("n", n as f64)?;
    list.raw_set(n, value)?;
    Ok(n)
}

fn push_furi(
    lua: &Lua,
    line: &Table,
    worksyl: &Table,
    highlight: &Table,
    part: &KaraFuri,
) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("syl", worksyl.clone())?;
    t.set("isbreak", part.is_break)?;
    t.set("spillback", part.spillback)?;
    t.set("start_time", part.start)?;
    t.set("end_time", part.end)?;
    t.set("duration", part.duration)?;
    t.set("kdur", part.kdur)?;
    t.set("text", part.text.as_str())?;
    t.set("text_stripped", part.text.as_str())?;
    t.set("text_spacestripped", part.text.as_str())?;
    t.set("line", line.clone())?;
    t.set("tag", part.tag.as_str())?;
    t.set("inline_fx", part.inline_fx.as_str())?;
    t.set("i", f64::from(part.i))?;
    t.set("prespace", "")?;
    t.set("postspace", "")?;
    let hls = push_as_constructor(lua)?;
    hls.set("n", 1.0f64)?;
    hls.raw_set(1i64, highlight.clone())?;
    t.set("highlights", hls)?;
    t.set("isfuri", true)?;
    Ok(t)
}

fn fill_as_karaskel(
    lua: &Lua,
    line: &Table,
    styleref: &Value,
    furistyle: &Value,
    layout: &Line,
) -> Result<()> {
    let k = &layout.kara;
    fill_karaoke_data(lua, line, &layout.macro_line)?;
    let kara = push_list(lua)?;
    line.set("kara", kara.clone())?;
    let furi = push_list(lua)?;
    line.set("furi", furi.clone())?;
    line.set("text_stripped", "")?;
    line.set("duration", k.duration)?;

    let last = layout.kara_syllables.len().saturating_sub(1);
    for (s, syl) in layout.kara_syllables.iter().enumerate() {
        let worksyl = push_as_constructor(lua)?;
        let highlights = push_list(lua)?;
        worksyl.set("highlights", highlights.clone())?;
        let syl_furi = push_list(lua)?;
        worksyl.set("furi", syl_furi.clone())?;
        for (h, hl_data) in syl.highlights.iter().enumerate() {
            let hl = push_highlight(lua, *hl_data)?;
            list_push(&highlights, Value::Table(hl.clone()))?;
            for part in &layout.kara_furi {
                if part.i != s as i32 || part.highlight != h {
                    continue;
                }
                let f = push_furi(lua, line, &worksyl, &hl, part)?;
                list_push(&furi, Value::Table(f.clone()))?;
                list_push(&syl_furi, Value::Table(f))?;
            }
            if h == 0 {
                worksyl.set("text", syl.text.as_str())?;
                worksyl.set("duration", syl.duration)?;
                worksyl.set("kdur", syl.kdur)?;
                worksyl.set("start_time", syl.start)?;
                worksyl.set("end_time", syl.end)?;
                worksyl.set("tag", syl.tag.as_str())?;
                worksyl.set("line", line.clone())?;
                worksyl.set("i", f64::from(syl.i))?;
                worksyl.set("text_stripped", syl.stripped.as_str())?;
                worksyl.set("inline_fx", syl.inline_fx.as_str())?;
                worksyl.set("text_spacestripped", syl.space_stripped.as_str())?;
                worksyl.set("prespace", syl.prespace.as_str())?;
                worksyl.set("postspace", syl.postspace.as_str())?;
            }
        }
        kara.raw_set(s as i64, worksyl)?;
        if s < last {
            kara.set("n", (s + 1) as f64)?;
        }
    }
    line.set("text_stripped", k.text_stripped.as_str())?;

    line.set("styleref", styleref.clone())?;
    line.set("extlead", k.extlead)?;
    line.set("descent", k.descent)?;
    line.set("height", k.height)?;
    line.set("width", k.width)?;
    for (s, syl) in layout.kara_syllables.iter().enumerate() {
        let worksyl: Table = kara.raw_get(s as i64)?;
        worksyl.set("style", styleref.clone())?;
        worksyl.set("height", syl.height)?;
        worksyl.set("width", syl.width)?;
        worksyl.set("prespacewidth", syl.prespace_width)?;
        worksyl.set("postspacewidth", syl.postspace_width)?;
    }
    line.set("furistyle", furistyle.clone())?;
    if k.has_furi_style {
        for (idx, part) in layout.kara_furi.iter().enumerate() {
            let f_tbl: Table = furi.raw_get((idx + 1) as i64)?;
            f_tbl.set("style", furistyle.clone())?;
            f_tbl.set("height", part.height)?;
            f_tbl.set("width", part.width)?;
            f_tbl.set("prespacewidth", 0.0f64)?;
            f_tbl.set("postspacewidth", 0.0f64)?;
        }
    }

    for (s, syl) in layout.kara_syllables.iter().enumerate() {
        let worksyl: Table = kara.raw_get(s as i64)?;
        worksyl.set("left", syl.left)?;
        worksyl.set("center", syl.center)?;
        worksyl.set("right", syl.right)?;
    }
    if k.has_furi_style {
        for (idx, part) in layout.kara_furi.iter().enumerate() {
            let f_tbl: Table = furi.raw_get((idx + 1) as i64)?;
            f_tbl.set("left", part.left)?;
            f_tbl.set("center", part.center)?;
            f_tbl.set("right", part.right)?;
        }
    }

    let margin_t: Value = line.get("margin_t")?;
    line.set("margin_v", margin_t)?;
    line.set("eff_margin_l", f64::from(k.eff_margin_l))?;
    line.set("eff_margin_r", f64::from(k.eff_margin_r))?;
    line.set("eff_margin_t", f64::from(k.eff_margin_t))?;
    line.set("eff_margin_b", f64::from(k.eff_margin_b))?;
    line.set("eff_margin_v", f64::from(k.eff_margin_v))?;
    if k.halign.is_empty() {
        return Ok(());
    }
    line.set("left", k.left)?;
    line.set("center", k.center)?;
    line.set("right", k.right)?;
    line.set("x", k.x)?;
    line.set("halign", k.halign.as_str())?;
    line.set("hcenter", k.center)?;
    if k.valign == "bottom" {
        line.set("bottom", k.bottom)?;
        line.set("middle", k.middle)?;
        line.set("top", k.top)?;
    } else {
        line.set("top", k.top)?;
        line.set("middle", k.middle)?;
        line.set("bottom", k.bottom)?;
    }
    line.set("y", k.y)?;
    line.set("valign", k.valign.as_str())?;
    line.set("vcenter", k.middle)?;
    Ok(())
}

pub(crate) fn push_karaskel_line(
    lua: &Lua,
    styles: &Table,
    line: &Table,
    layout: &Line,
) -> Result<()> {
    let style_name = string_field(line, "style")?;
    let mut styleref: Value = styles.get(style_name.as_str())?;
    if matches!(styleref, Value::Nil) {
        styleref = styles.raw_get(1i64)?;
    }
    let furi_name = format!("{style_name}-furigana");
    let mut furistyle: Value = styles.get(furi_name.as_str())?;
    if matches!(furistyle, Value::Nil) {
        furistyle = Value::Boolean(false);
    }
    fill_as_karaskel(lua, line, &styleref, &furistyle, layout)
}

fn plain_table(val: &Value) -> Option<&Table> {
    let Value::Table(tbl) = val else {
        return None;
    };
    if tbl.metatable().is_some() {
        return None;
    }
    Some(tbl)
}

fn raw_number(tbl: &Table, name: &str) -> Option<f64> {
    match tbl.raw_get::<Value>(name).ok()? {
        Value::Number(f) => Some(f),
        Value::Integer(i) => Some(i as f64),
        _ => None,
    }
}

fn raw_is_nil(tbl: &Table, name: &str) -> bool {
    matches!(tbl.raw_get::<Value>(name), Ok(Value::Nil))
}

fn is_subtitles(lua: &Lua, val: &Value) -> bool {
    let Ok(cached) = lua.named_registry_value::<Value>("__hikari_subs_ud") else {
        return false;
    };
    !matches!(cached, Value::Nil) && *val == cached
}

fn is_host_function(lua: &Lua, subtable: Option<&str>, name: &str, reg_key: &str) -> bool {
    let Ok(expected) = lua.named_registry_value::<Value>(reg_key) else {
        return false;
    };
    if matches!(expected, Value::Nil) {
        return false;
    }
    let Ok(aegisub) = lua.globals().get::<Table>("aegisub") else {
        return false;
    };
    let target = if let Some(sub) = subtable {
        let Ok(Value::Table(t)) = aegisub.raw_get::<Value>(sub) else {
            return false;
        };
        t
    } else {
        aegisub
    };
    matches!(target.raw_get::<Value>(name), Ok(actual) if actual == expected)
}

fn furigana_scale_is_number(lua: &Lua) -> bool {
    let Ok(Value::Table(k)) = lua.globals().get::<Value>("karaskel") else {
        return true;
    };
    matches!(
        k.get::<Value>("furigana_scale"),
        Ok(Value::Nil | Value::Boolean(false) | Value::Number(_) | Value::Integer(_))
    )
}

fn has_string_field(tbl: &Table, name: &str) -> bool {
    matches!(tbl.get::<Value>(name), Ok(Value::String(_)))
}

fn has_number_field(tbl: &Table, name: &str) -> bool {
    matches!(
        tbl.get::<Value>(name),
        Ok(Value::Number(_) | Value::Integer(_))
    )
}

fn push_head_rows(lua: &Lua, subs: &Value, generate_furigana: bool) -> Result<Option<Table>> {
    let rows = lua.create_table()?;
    let size = subs_len(lua, subs)?;
    let mut found_style = false;
    for i in 1..=size {
        let row_val = subs_get_row(subs, i)?;
        let Value::Table(row) = row_val else {
            return Ok(None);
        };
        rows.raw_set(i, row.clone())?;
        let kind = string_field(&row, "class")?;
        let fine = if kind == "style" {
            found_style = true;
            let mut ok = has_string_field(&row, "name");
            if ok && generate_furigana && !string_field(&row, "name")?.contains("furigana") {
                ok = has_number_field(&row, "fontsize")
                    && has_number_field(&row, "outline")
                    && has_number_field(&row, "shadow");
            }
            ok
        } else if kind == "info" {
            has_string_field(&row, "key")
        } else {
            break;
        };
        if !fine {
            return Ok(None);
        }
    }
    if found_style {
        Ok(Some(rows))
    } else {
        Ok(None)
    }
}

fn same_as_tables(line: &Table, styleref: &Table, layout: &Line) -> bool {
    let style = &layout.style;
    let d = &layout.macro_line;
    let is = |tbl: &Table, name: &str, v: f64| raw_number(tbl, name) == Some(v);
    (1..=9).contains(&style.align)
        && is(styleref, "align", f64::from(style.align))
        && is(styleref, "margin_l", f64::from(style.margin_l))
        && is(styleref, "margin_r", f64::from(style.margin_r))
        && is(styleref, "margin_t", f64::from(style.margin_v))
        && is(styleref, "margin_b", f64::from(style.margin_v))
        && is(styleref, "margin_v", f64::from(style.margin_v))
        && is(line, "margin_l", f64::from(d.margin_l))
        && is(line, "margin_r", f64::from(d.margin_r))
        && is(line, "margin_t", f64::from(d.margin_v))
        && is(line, "margin_b", f64::from(d.margin_v))
        && is(line, "start_time", d.start_ms as f64)
        && is(line, "end_time", d.end_ms as f64)
}

struct LayoutMeta {
    res_x: f64,
    res_y: f64,
    factor: f64,
}

fn prepare_line(
    shared: &SharedState,
    line_val: &Value,
    styleref_val: &Value,
    furistyle_val: &Value,
    meta: LayoutMeta,
    style_name: &str,
) -> Option<Line> {
    let Ok(Some(Entry::Dialogue(dialogue))) = lua_to_line(line_val) else {
        return None;
    };
    let mut styles = Vec::with_capacity(2);
    let Ok(Some(Entry::Style(st))) = lua_to_line(styleref_val) else {
        return None;
    };
    styles.push((style_name.to_owned(), st.fields));
    if matches!(furistyle_val, Value::Table(_)) {
        let Ok(Some(Entry::Style(fst))) = lua_to_line(furistyle_val) else {
            return None;
        };
        styles.push((format!("{style_name}-furigana"), fst.fields));
    }

    let layout = Layout::from_tables(styles, meta.res_x, meta.res_y, meta.factor);
    let source = karaoke_source(&dialogue);
    let mut measures = MeasuresList::default();
    let mut unused = Vec::new();
    layout.line(
        &source,
        0.0,
        LineOptions::default(),
        &mut measures,
        &mut unused,
    );

    let proxy = shared.current_service_proxy();
    let mut problems = Vec::new();
    for (style_fields, texts) in &measures.entries {
        let mut ask = |req: HostServiceRequest| match &proxy {
            Some(p) => p.ask_host(req),
            None => Ok(None),
        };
        let Ok(results) =
            shared
                .script
                .borrow_mut()
                .caches
                .measure_many(style_fields, texts, &mut ask)
        else {
            return None;
        };
        if results.iter().any(Option::is_none) {
            problems.push("could not measure text".to_owned());
        }
    }
    if !problems.is_empty() {
        return None;
    }

    let mut measurer = HelperLayoutMeasurer::new(shared);
    let prepared = layout.line(
        &source,
        0.0,
        LineOptions::default(),
        &mut measurer,
        &mut problems,
    );
    if measurer.failure.is_some() || !problems.is_empty() {
        return None;
    }
    Some(prepared)
}

pub(crate) fn install(lua: &Lua, shared: &SharedState, karaskel_impl: &Table) -> Result<()> {
    let raw_collect = lua.create_function(|lua, args: MultiValue| -> Result<MultiValue> {
        lift_plain(
            lua,
            (|| -> Result<MultiValue> {
                let subs = args.front().cloned().unwrap_or(Value::Nil);
                let generate = !matches!(
                    args.get(1),
                    None | Some(Value::Nil) | Some(Value::Boolean(false))
                );
                let Some(Value::Function(cancel_check)) = args.get(2).cloned() else {
                    return Ok(MultiValue::new());
                };
                if !is_subtitles(lua, &subs)
                    || !is_host_function(lua, Some("debug"), "out", REG_HOST_DEBUG_OUT)
                    || !furigana_scale_is_number(lua)
                {
                    return Ok(MultiValue::new());
                }
                let Some(rows) = push_head_rows(lua, &subs, generate)? else {
                    return Ok(MultiValue::new());
                };
                let (meta, styles, _) =
                    push_karaskel_head(lua, &subs, generate, Some(&rows), Some(&cancel_check))?;
                let mut mv = MultiValue::with_capacity(2);
                mv.push_back(Value::Table(meta));
                mv.push_back(Value::Table(styles));
                Ok(mv)
            })(),
        )
    })?;
    karaskel_impl.set("collect_head", wrap_plain(lua, raw_collect)?)?;

    let shared_preproc = shared.clone();
    let raw_preproc = lua.create_function(move |lua, args: MultiValue| -> Result<MultiValue> {
        lift_plain(
            lua,
            (|| -> Result<MultiValue> {
                let meta_val = args.get(1).cloned().unwrap_or(Value::Nil);
                let styles_val = args.get(2).cloned().unwrap_or(Value::Nil);
                let line_val = args.get(3).cloned().unwrap_or(Value::Nil);
                let (Some(meta), Some(styles), Some(line)) = (
                    plain_table(&meta_val),
                    plain_table(&styles_val),
                    plain_table(&line_val),
                ) else {
                    return Ok(MultiValue::new());
                };
                if !raw_is_nil(line, "kara")
                    || !raw_is_nil(line, "styleref")
                    || shared_preproc.script.borrow().trace_level >= 4
                    || !is_host_function(lua, None, "text_extents", REG_HOST_TEXT_EXTENTS)
                    || !is_host_function(lua, None, "parse_karaoke_data", REG_HOST_PARSE_KARAOKE)
                    || !is_host_function(lua, Some("debug"), "out", REG_HOST_DEBUG_OUT)
                {
                    return Ok(MultiValue::new());
                }
                let (Some(res_x), Some(res_y), Some(factor)) = (
                    raw_number(meta, "res_x"),
                    raw_number(meta, "res_y"),
                    raw_number(meta, "video_x_correct_factor"),
                ) else {
                    return Ok(MultiValue::new());
                };
                let Value::String(name_s) = line.raw_get::<Value>("style")? else {
                    return Ok(MultiValue::new());
                };
                let name = name_s.to_string_lossy();
                let looked: Value = styles.raw_get(name.as_str())?;
                let found = !matches!(looked, Value::Nil | Value::Boolean(false));
                let styleref = if found {
                    looked
                } else {
                    styles.raw_get::<Value>(1i64)?
                };
                let furi_name = format!("{name}-furigana");
                let furi_looked: Value = styles.raw_get(furi_name.as_str())?;
                let furistyle = if matches!(furi_looked, Value::Nil | Value::Boolean(false)) {
                    Value::Boolean(false)
                } else {
                    furi_looked
                };
                let Some(styleref_tbl) = plain_table(&styleref) else {
                    return Ok(MultiValue::new());
                };
                if !matches!(furistyle, Value::Boolean(false)) && plain_table(&furistyle).is_none()
                {
                    return Ok(MultiValue::new());
                }
                let Some(prepared) = prepare_line(
                    &shared_preproc,
                    &line_val,
                    &styleref,
                    &furistyle,
                    LayoutMeta {
                        res_x,
                        res_y,
                        factor,
                    },
                    &name,
                ) else {
                    return Ok(MultiValue::new());
                };
                if !same_as_tables(line, styleref_tbl, &prepared) {
                    return Ok(MultiValue::new());
                }
                if !found {
                    debug_out(lua, 2, &format!("WARNING: Style not found: {name}\n"))?;
                }
                fill_as_karaskel(lua, line, &styleref, &furistyle, &prepared)?;
                let mut mv = MultiValue::with_capacity(1);
                mv.push_back(Value::Boolean(true));
                Ok(mv)
            })(),
        )
    })?;
    karaskel_impl.set("preproc_line", wrap_plain(lua, raw_preproc)?)?;
    Ok(())
}
