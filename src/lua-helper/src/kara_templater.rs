use crate::karaskel_tables::{
    Head, HelperLayoutMeasurer, drop_added_furigana, lay_line, push_karaskel_head,
    push_karaskel_line, staged_layout,
};
use crate::runtime::{SharedState, lift_plain, wrap_plain};
use crate::subs::{
    CANCEL_MARKER, Entry, SLOW_MARKER, cancel_error, is_cancel_error, is_slow_error, lua_to_line,
    slow_error,
};
use hikari_automation::karaoke_layout::{
    CharSplit, KaraOkUnits, KaraUnit, Layout, chars_of, is_blank_text,
};
use hikari_automation::karaoke_templates::{
    At, DEFAULT_LUA_TIMEOUT, Evaluated, EvaluatedKind, LUA_TIMEOUT_MS_KEY, MAX_LUA_TIMEOUT,
    MIN_LUA_TIMEOUT, MODE_KEY, Mode, Part, SubsEntry, Template, TemplateRef, Templates, Unit,
    Value as KtValue, Variables, Where, format_timeout_seconds, headtail, lower, mode_of,
    number_text, parse_templates, run_text_template, template_random_seed, too_many_lines_error,
};
use hikari_helper_framing::MAX_PAYLOAD;
use hikari_lua_protocol::{MacroDialogueLine, MadeAt};
use hikari_luajit::limit_memory;
use hikari_luajit::mlua::{
    Error, Function, HookTriggers, IntoLuaMulti, Lua, MultiValue, ObjectLike as _, RegistryKey,
    Result, Table, Value, VmState,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How often all templates of a `.hss` together may run, loops counted.
const MAX_PASSES: usize = 500_000;
const MAX_MEMORY: u64 = 4 << 30;

const K_RETIME_UNDO: &str = "hikari.kara_templater.k_retime";

fn wrap_plain_fn<F, R>(lua: &Lua, f: F) -> Result<Function>
where
    F: Fn(&Lua, MultiValue) -> Result<R> + 'static,
    R: IntoLuaMulti,
{
    let raw = lua.create_function(move |lua, args: MultiValue| {
        let res = f(lua, args).and_then(|v| v.into_lua_multi(lua));
        lift_plain(lua, res)
    })?;
    wrap_plain(lua, raw)
}

fn lua_error_text(err: &Error) -> String {
    match err {
        Error::RuntimeError(s) => s.split("\nstack traceback:").next().unwrap_or(s).to_owned(),
        Error::SyntaxError { message, .. } => message.clone(),
        Error::CallbackError { cause, .. } => lua_error_text(cause),
        other => other.to_string(),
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

fn value_as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(f) => Some(number_text(*f)),
        _ => None,
    }
}

fn field_number(table: &Table, name: &str) -> Result<f64> {
    let v: Value = table.get(name)?;
    value_as_number(&v).ok_or_else(|| {
        Error::runtime(format!(
            "attempt to perform arithmetic on field '{}' (a {} value)",
            name,
            v.type_name()
        ))
    })
}

fn field_kt_value(table: &Table, name: &str) -> Result<Option<KtValue>> {
    let v: Value = table.get(name)?;
    Ok(match v {
        Value::Integer(i) => Some(KtValue::Number(i as f64)),
        Value::Number(f) => Some(KtValue::Number(f)),
        Value::String(s) => Some(KtValue::Text(s.to_string_lossy())),
        _ => None,
    })
}

fn field_concatenated(table: &Table, name: &str) -> Result<String> {
    let v: Value = table.get(name)?;
    value_as_string(&v).ok_or_else(|| {
        Error::runtime(format!(
            "attempt to concatenate field '{}' (a {} value)",
            name,
            v.type_name()
        ))
    })
}

fn field_string(table: &Table, name: &str) -> Result<String> {
    let v: Value = table.get(name)?;
    Ok(value_as_string(&v).unwrap_or_default())
}

fn copy_table(lua: &Lua, source: &Table) -> Result<Table> {
    let out = lua.create_table()?;
    for pair in source.pairs::<Value, Value>() {
        let (k, v) = pair?;
        out.set(k, v)?;
    }
    Ok(out)
}

fn lua_tostring(lua: &Lua, v: &Value) -> Result<String> {
    let tostring: Function = lua.globals().get("tostring")?;
    let res: Value = tostring.call(v.clone())?;
    Ok(value_as_string(&res).unwrap_or_default())
}

fn gettext(lua: &Lua, text: &str) -> Result<String> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let f: Function = aegisub.get("gettext")?;
    let res: Value = f.call(text)?;
    Ok(value_as_string(&res).unwrap_or_else(|| text.to_owned()))
}

fn debug_out(lua: &Lua, level: i32, text: &str) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let debug: Table = aegisub.get("debug")?;
    let out: Function = debug.get("out")?;
    out.call::<()>((i64::from(level), text))
}

fn progress_set(lua: &Lua, percent: f64) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let progress: Table = aegisub.get("progress")?;
    let set: Function = progress.get("set")?;
    set.call::<()>(percent)
}

fn progress_task(lua: &Lua, task: &str) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let progress: Table = aegisub.get("progress")?;
    let f: Function = progress.get("task")?;
    f.call::<()>(task)
}

fn cancelled(lua: &Lua) -> Result<bool> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let progress: Table = aegisub.get("progress")?;
    let f: Function = progress.get("is_cancelled")?;
    f.call::<bool>(())
}

fn set_undo_point(lua: &Lua) -> Result<()> {
    let aegisub: Table = lua.globals().get("aegisub")?;
    let f: Function = aegisub.get("set_undo_point")?;
    f.call::<()>("apply karaoke template")
}

fn subs_method(subs: &Value, name: &str) -> Result<Function> {
    match subs {
        Value::UserData(ud) => ud.get::<Function>(name),
        Value::Table(tbl) => tbl.get::<Function>(name),
        _ => Err(Error::runtime("invalid subtitles object")),
    }
}

fn subs_get_line(subs: &Value, index: i64) -> Result<Table> {
    let v: Value = match subs {
        Value::UserData(ud) => ud.get(index)?,
        Value::Table(tbl) => tbl.get(index)?,
        _ => return Err(Error::runtime("invalid subtitles object")),
    };
    match v {
        Value::Table(t) => Ok(t),
        _ => Err(Error::runtime("subtitles line is not a table")),
    }
}

fn subs_set_line(subs: &Value, index: i64, line: Table) -> Result<()> {
    match subs {
        Value::UserData(ud) => ud.set(index, line),
        Value::Table(tbl) => tbl.set(index, line),
        _ => Err(Error::runtime("invalid subtitles object")),
    }
}

fn is_karaoke(l: &MacroDialogueLine) -> bool {
    (l.effect.is_empty() && !l.comment)
        || l.effect.contains("Karaoke")
        || l.effect.contains("karaoke")
}

fn is_generated(l: &MacroDialogueLine) -> bool {
    l.effect == "fx" && !l.comment
}

fn decorated_name(lua: &Lua, name: &Value, decorator: &Value) -> Result<Value> {
    if matches!(decorator, Value::Nil | Value::Boolean(false)) {
        return Ok(name.clone());
    }
    let Value::Function(func) = decorator else {
        return Err(Error::runtime(format!(
            "attempt to call a {} value",
            decorator.type_name()
        )));
    };
    let text = lua_tostring(lua, name)?;
    func.call::<Value>(text)
}

fn remember_impl(
    lua: &Lua,
    tenv: &Table,
    name: Value,
    val: Value,
    decorator: Value,
) -> Result<Value> {
    let recall: Table = tenv.get("recall")?;
    let mt = recall
        .metatable()
        .ok_or_else(|| Error::runtime("recall lacks metatable"))?;
    let decorators: Table = mt.get("decorators")?;
    decorators.set(name.clone(), decorator.clone())?;
    let key = decorated_name(lua, &name, &decorator)?;
    recall.set(key, val.clone())?;
    Ok(val)
}

fn build_tenv(lua: &Lua, subs: &Value, meta: &Table, styles: &Table, mode: Mode) -> Result<Table> {
    let tenv = lua.create_table()?;
    tenv.set("meta", meta.clone())?;
    tenv.set("string", lua.globals().get::<Value>("string")?)?;
    tenv.set("math", lua.globals().get::<Value>("math")?)?;
    tenv.set("_G", lua.globals())?;
    tenv.set("tenv", tenv.clone())?;

    {
        let tenv_ref = tenv.clone();
        let retime = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<&'static str> {
            let line: Table = tenv_ref.get("line")?;
            let syl: Value = tenv_ref.get("syl")?;
            let mode_s = args.front().and_then(value_as_string).unwrap_or_default();
            let arg = |idx: usize, label: &str| -> Result<f64> {
                match args.get(idx) {
                    None | Some(Value::Nil) | Some(Value::Boolean(false)) => Ok(0.0),
                    Some(v) => value_as_number(v).ok_or_else(|| {
                        Error::runtime(format!(
                            "attempt to perform arithmetic on local 'add{label}' (a {} value)",
                            v.type_name()
                        ))
                    }),
                }
            };
            let addstart = arg(1, "start")?;
            let addend = arg(2, "end")?;
            let syl_field = |f: &str| -> Result<f64> {
                let Value::Table(ref st) = syl else {
                    return Err(Error::runtime(format!(
                        "attempt to index field 'syl' (a {} value)",
                        syl.type_name()
                    )));
                };
                field_number(st, f)
            };
            let (newstart, newend) = match mode_s.as_str() {
                "syl" => (
                    field_number(&line, "start_time")? + syl_field("start_time")? + addstart,
                    field_number(&line, "start_time")? + syl_field("end_time")? + addend,
                ),
                "presyl" => (
                    field_number(&line, "start_time")? + syl_field("start_time")? + addstart,
                    field_number(&line, "start_time")? + syl_field("start_time")? + addend,
                ),
                "postsyl" => (
                    field_number(&line, "start_time")? + syl_field("end_time")? + addstart,
                    field_number(&line, "start_time")? + syl_field("end_time")? + addend,
                ),
                "line" => (
                    field_number(&line, "start_time")? + addstart,
                    field_number(&line, "end_time")? + addend,
                ),
                "preline" => (
                    field_number(&line, "start_time")? + addstart,
                    field_number(&line, "start_time")? + addend,
                ),
                "postline" => (
                    field_number(&line, "end_time")? + addstart,
                    field_number(&line, "end_time")? + addend,
                ),
                "start2syl" => (
                    field_number(&line, "start_time")? + addstart,
                    field_number(&line, "start_time")? + syl_field("start_time")? + addend,
                ),
                "syl2end" => (
                    field_number(&line, "start_time")? + syl_field("end_time")? + addstart,
                    field_number(&line, "end_time")? + addend,
                ),
                "set" | "abs" => (addstart, addend),
                "sylpct" => (
                    field_number(&line, "start_time")?
                        + syl_field("start_time")?
                        + addstart * syl_field("duration")? / 100.0,
                    field_number(&line, "start_time")?
                        + syl_field("start_time")?
                        + addend * syl_field("duration")? / 100.0,
                ),
                _ => (
                    field_number(&line, "start_time")?,
                    field_number(&line, "end_time")?,
                ),
            };
            line.set("start_time", newstart)?;
            line.set("end_time", newend)?;
            line.set("duration", newend - newstart)?;
            Ok("")
        })?;
        tenv.set("retime", retime)?;
    }

    tenv.set("fxgroup", lua.create_table()?)?;

    {
        let tenv_ref = tenv.clone();
        let relayer = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<&'static str> {
            let line: Table = tenv_ref.get("line")?;
            let layer = args.front().cloned().unwrap_or(Value::Nil);
            line.set("layer", layer)?;
            Ok("")
        })?;
        tenv.set("relayer", relayer)?;
    }

    {
        let tenv_ref = tenv.clone();
        let styles_ref = styles.clone();
        let restyle = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<&'static str> {
            let line: Table = tenv_ref.get("line")?;
            let style = args.front().cloned().unwrap_or(Value::Nil);
            line.set("style", style.clone())?;
            let styleref: Value = styles_ref.get(style)?;
            line.set("styleref", styleref)?;
            Ok("")
        })?;
        tenv.set("restyle", restyle)?;
    }

    {
        let tenv_ref = tenv.clone();
        let wrapped = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<&'static str> {
            let n = args.front().cloned().unwrap_or(Value::Nil);
            tenv_ref.set("maxj", n)?;
            Ok("")
        })?;
        tenv.set("maxloop", wrapped.clone())?;
        tenv.set("maxloops", wrapped)?;
    }

    {
        let tenv_ref = tenv.clone();
        let loopctl = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<&'static str> {
            let j = args.front().cloned().unwrap_or(Value::Nil);
            let maxj = args.get(1).cloned().unwrap_or(Value::Nil);
            tenv_ref.set("j", j)?;
            tenv_ref.set("maxj", maxj)?;
            Ok("")
        })?;
        tenv.set("loopctl", loopctl)?;
    }

    {
        let tenv_ref = tenv.clone();
        let k_retime = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<&'static str> {
            let line: Table = tenv_ref.get("line")?;
            let syl: Table = tenv_ref.get("syl")?;
            let oldstart = field_number(&line, "start_time")?;
            let retime_fn: Function = tenv_ref.get("retime")?;
            let mut call_args = MultiValue::with_capacity(3);
            for i in 0..3 {
                call_args.push_back(args.get(i).cloned().unwrap_or(Value::Nil));
            }
            retime_fn.call::<()>(call_args)?;
            let shift = oldstart - field_number(&line, "start_time")?;
            let undo: Table = lua.named_registry_value(K_RETIME_UNDO)?;
            let existing: Value = undo.raw_get(syl.clone())?;
            if matches!(existing, Value::Nil) {
                let saved = lua.create_table_with_capacity(2, 0)?;
                saved.raw_set(1i64, syl.get::<Value>("start_time")?)?;
                saved.raw_set(2i64, syl.get::<Value>("end_time")?)?;
                undo.raw_set(syl.clone(), saved)?;
            }
            syl.set("start_time", field_number(&syl, "start_time")? + shift)?;
            syl.set("end_time", field_number(&syl, "end_time")? + shift)?;
            Ok("")
        })?;
        tenv.set("k_retime", k_retime)?;
    }

    for lib in ["table", "ipairs", "pairs", "tonumber", "tostring", "type"] {
        tenv.set(lib, lua.globals().get::<Value>(lib)?)?;
    }
    if mode == Mode::KaraOK {
        tenv.set("subs", subs.clone())?;
    }
    lua.set_named_registry_value(K_RETIME_UNDO, lua.create_table()?)?;

    let recall = lua.create_table()?;
    let recall_mt = lua.create_table()?;
    recall_mt.set("decorators", lua.create_table()?)?;
    let recall_call = wrap_plain_fn(lua, |lua, args: MultiValue| -> Result<Value> {
        let Some(Value::Table(self_tbl)) = args.front().cloned() else {
            return Ok(Value::Nil);
        };
        let name = args.get(1).cloned().unwrap_or(Value::Nil);
        let default_val = args.get(2).cloned().unwrap_or(Value::Nil);
        let mt = self_tbl
            .metatable()
            .ok_or_else(|| Error::runtime("recall lacks metatable"))?;
        let decorators: Table = mt.get("decorators")?;
        let decorator: Value = decorators.get(name.clone())?;
        let key = decorated_name(lua, &name, &decorator)?;
        let val: Value = self_tbl.get(key)?;
        if matches!(val, Value::Nil | Value::Boolean(false)) {
            Ok(default_val)
        } else {
            Ok(val)
        }
    })?;
    recall_mt.set("__call", recall_call)?;

    for (dec_name, field_name) in [
        ("decorator_line", "orgline"),
        ("decorator_syl", "syl"),
        ("decorator_basesyl", "basesyl"),
    ] {
        let tenv_ref = tenv.clone();
        let dec = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<String> {
            let name = args.front().cloned().unwrap_or(Value::Nil);
            let target: Value = tenv_ref.get(field_name)?;
            let prefix = lua_tostring(lua, &target)?;
            let suffix = value_as_string(&name)
                .map(Ok)
                .unwrap_or_else(|| lua_tostring(lua, &name))?;
            Ok(format!("_{prefix}_{suffix}"))
        })?;
        recall_mt.set(dec_name, dec)?;
    }
    recall.set_metatable(Some(recall_mt))?;
    tenv.set("recall", recall)?;

    {
        let tenv_ref = tenv.clone();
        let remember = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<Value> {
            let name = args.front().cloned().unwrap_or(Value::Nil);
            let val = args.get(1).cloned().unwrap_or(Value::Nil);
            let dec = args.get(2).cloned().unwrap_or(Value::Nil);
            remember_impl(lua, &tenv_ref, name, val, dec)
        })?;
        tenv.set("remember", remember)?;
    }
    for (fn_name, dec_key) in [
        ("remember_line", "decorator_line"),
        ("remember_syl", "decorator_syl"),
        ("remember_basesyl", "decorator_basesyl"),
    ] {
        let tenv_ref = tenv.clone();
        let f = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<Value> {
            let name = args.front().cloned().unwrap_or(Value::Nil);
            let val = args.get(1).cloned().unwrap_or(Value::Nil);
            let recall: Table = tenv_ref.get("recall")?;
            let mt = recall
                .metatable()
                .ok_or_else(|| Error::runtime("recall lacks metatable"))?;
            let dec: Value = mt.get(dec_key)?;
            remember_impl(lua, &tenv_ref, name, val, dec)
        })?;
        tenv.set(fn_name, f)?;
    }
    {
        let tenv_ref = tenv.clone();
        let remember_if = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<Value> {
            let name = args.front().cloned().unwrap_or(Value::Nil);
            let val = args.get(1).cloned().unwrap_or(Value::Nil);
            let cond = args.get(2).cloned().unwrap_or(Value::Nil);
            let dec = args.get(3).cloned().unwrap_or(Value::Nil);
            if !matches!(cond, Value::Nil | Value::Boolean(false)) {
                remember_impl(lua, &tenv_ref, name, val, dec)
            } else {
                Ok(val)
            }
        })?;
        tenv.set("remember_if", remember_if)?;
    }

    Ok(tenv)
}

fn syl_variables(v: &mut Variables, line: &Table, syl: &Table, mode: Mode) -> Result<()> {
    let round = |x: f64| {
        if mode == Mode::KaraOK {
            (x * 10.0 + 0.5).floor() / 10.0
        } else {
            (x + 0.5).floor()
        }
    };
    let put = |v: &mut Variables, name: &str, val: Option<KtValue>| {
        if let Some(val) = val {
            v.insert(name.to_owned(), val);
        } else {
            v.remove(name);
        }
    };
    let get = |v: &Variables, name: &str| v.get(name).cloned();
    let number_of = |v: &Variables, name: &str| -> Result<f64> {
        match v.get(name) {
            Some(KtValue::Number(d)) => Ok(*d),
            _ => Err(Error::runtime(format!(
                "attempt to perform arithmetic on field '{name}'"
            ))),
        }
    };

    put(v, "sstart", field_kt_value(syl, "start_time")?);
    put(v, "send", field_kt_value(syl, "end_time")?);
    put(v, "sdur", field_kt_value(syl, "duration")?);
    put(
        v,
        "skdur",
        Some(KtValue::Number(field_number(syl, "duration")? / 10.0)),
    );
    put(
        v,
        "smid",
        Some(KtValue::Number(
            field_number(syl, "start_time")? + field_number(syl, "duration")? / 2.0,
        )),
    );
    let sstart = get(v, "sstart");
    let send = get(v, "send");
    let sdur = get(v, "sdur");
    let skdur = get(v, "skdur");
    let smid = get(v, "smid");
    put(v, "start", sstart);
    put(v, "end", send);
    put(v, "dur", sdur);
    put(v, "kdur", skdur);
    put(v, "mid", smid);
    put(v, "si", field_kt_value(syl, "i")?);
    let si = get(v, "si");
    put(v, "i", si);

    let left = field_number(line, "left")?;
    put(
        v,
        "sleft",
        Some(KtValue::Number(round(left + field_number(syl, "left")?))),
    );
    put(
        v,
        "scenter",
        Some(KtValue::Number(round(left + field_number(syl, "center")?))),
    );
    put(
        v,
        "sright",
        Some(KtValue::Number(round(left + field_number(syl, "right")?))),
    );
    put(
        v,
        "swidth",
        Some(KtValue::Number(round(field_number(syl, "width")?))),
    );
    let isfuri: Value = syl.get("isfuri")?;
    let furi = !matches!(isfuri, Value::Nil | Value::Boolean(false));
    if furi {
        let ltop = get(v, "ltop");
        let ltop_num = number_of(v, "ltop")?;
        let sheight = field_number(syl, "height")?;
        put(v, "sbottom", ltop);
        put(v, "stop", Some(KtValue::Number(round(ltop_num - sheight))));
        put(
            v,
            "smiddle",
            Some(KtValue::Number(round(ltop_num - sheight / 2.0))),
        );
    } else {
        let ltop = get(v, "ltop");
        let lmiddle = get(v, "lmiddle");
        let lbottom = get(v, "lbottom");
        put(v, "stop", ltop);
        put(v, "smiddle", lmiddle);
        put(v, "sbottom", lbottom);
    }
    put(v, "sheight", field_kt_value(syl, "height")?);

    let halign = field_string(line, "halign")?;
    let valign = field_string(line, "valign")?;
    if halign == "left" {
        put(
            v,
            "sx",
            Some(KtValue::Number(round(left + field_number(syl, "left")?))),
        );
    } else if halign == "center" {
        put(
            v,
            "sx",
            Some(KtValue::Number(round(left + field_number(syl, "center")?))),
        );
    } else if halign == "right" {
        put(
            v,
            "sx",
            Some(KtValue::Number(round(left + field_number(syl, "right")?))),
        );
    }
    if valign == "top" {
        let stop = get(v, "stop");
        put(v, "sy", stop);
    } else if valign == "middle" {
        let smiddle = get(v, "smiddle");
        put(v, "sy", smiddle);
    } else if valign == "bottom" {
        let sbottom = get(v, "sbottom");
        put(v, "sy", sbottom);
    }

    if mode == Mode::KaraOK {
        put(v, "ci", field_kt_value(syl, "ci")?);
        put(v, "slen", field_kt_value(syl, "length")?);
    }
    for (src, dst) in [
        ("sleft", "left"),
        ("scenter", "center"),
        ("sright", "right"),
        ("swidth", "width"),
        ("stop", "top"),
        ("smiddle", "middle"),
        ("sbottom", "bottom"),
        ("sheight", "height"),
        ("sx", "x"),
        ("sy", "y"),
    ] {
        let val = get(v, src);
        put(v, dst, val);
    }
    if mode == Mode::KaraOK {
        let slen = get(v, "slen");
        put(v, "len", slen);
    }
    Ok(())
}

fn syl_blank(syl: &Table, mode: Mode) -> Result<bool> {
    if mode == Mode::Stock && field_number(syl, "duration")? <= 0.0 {
        return Ok(true);
    }
    let t = field_concatenated(syl, "text_stripped")?;
    Ok(is_blank_text(&t))
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_number(x: f64) -> String {
    let mut out = format!("{x:.6}");
    while out.ends_with('0') {
        out.pop();
    }
    if out.ends_with('.') {
        out.pop();
    }
    out
}

fn trim_ascii_whitespace(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len() && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &s[start..end]
}

fn line_key(l: &MacroDialogueLine) -> String {
    format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        if l.comment { "1" } else { "0" },
        l.layer,
        l.start_ms,
        l.end_ms,
        l.style,
        trim_ascii_whitespace(&l.actor),
        l.margin_l,
        l.margin_r,
        l.margin_v,
        trim_ascii_whitespace(&l.effect),
        trim_ascii_whitespace(&l.text),
        trim_ascii_whitespace(&l.translation),
    )
}

fn count_below(list: &[i32], x: i32) -> i32 {
    list.partition_point(|&v| v < x) as i32
}

struct Issue {
    where_at: Where,
    at: Option<At>,
    message: String,
}

struct Deferred {
    level: i32,
    where_at: Option<Where>,
    message: String,
}

struct Stats {
    started: Instant,
    prepare: f64,
    lines: i32,
    problems: i32,
    issues: Vec<Issue>,
    issue_keys: BTreeSet<String>,
}

#[derive(Default, Clone, Copy)]
struct Spent {
    seconds: f64,
    generated: i32,
}

enum CompiledChunk {
    Ok(RegistryKey),
    Err(String),
}

struct Run<'a> {
    lua: &'a Lua,
    shared: &'a SharedState,
    subs: Value,
    tenv: Option<Table>,
    meta: Option<Table>,
    styles: Option<Table>,
    templates: Templates,
    mode: Mode,
    owned: BTreeSet<String>,
    problem_lines: BTreeSet<i32>,
    deferred: Option<Vec<Deferred>>,
    quiet: bool,
    stats: Option<Stats>,
    spent: HashMap<usize, Spent>,
    current_source: i32,
    collecting: bool,
    head: Head,
    furigana_off: bool,
    layout: Option<Layout>,
    collected: BTreeMap<i32, Vec<RegistryKey>>,
    chunks: HashMap<String, CompiledChunk>,
    random: Option<SeededRandom>,
    template: i32,
    passes: usize,
    made_bytes: usize,
    unit: MadeAt,
    timeout: Option<Duration>,
    timed_out: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

const GUARD_WRAP_LUA: &str = r#"
return function(orig_pcall, orig_xpcall, check_abort, slow_marker, cancel_marker)
    local orig_error = error
    local orig_type = type
    local str_find = string.find
    local function rethrow_if_abort(ok, ...)
        local abort = check_abort()
        if abort then
            orig_error(abort, 0)
        end
        if not ok then
            local err = ...
            if orig_type(err) == "string" and (str_find(err, slow_marker, 1, true) or str_find(err, cancel_marker, 1, true)) then
                orig_error(err, 0)
            end
        end
        return ok, ...
    end
    local function wrapped_pcall(...)
        local abort = check_abort()
        if abort then
            orig_error(abort, 0)
        end
        return rethrow_if_abort(orig_pcall(...))
    end
    local function wrapped_xpcall(f, errh, ...)
        local abort = check_abort()
        if abort then
            orig_error(abort, 0)
        end
        local function guarded_errh(err)
            local a = check_abort()
            if a then
                return a
            end
            if orig_type(err) == "string" and (str_find(err, slow_marker, 1, true) or str_find(err, cancel_marker, 1, true)) then
                return err
            end
            if orig_type(errh) == "function" then
                return errh(err)
            end
            return err
        end
        return rethrow_if_abort(orig_xpcall(f, guarded_errh, ...))
    end
    return wrapped_pcall, wrapped_xpcall
end
"#;

struct ExecutionGuard<'a> {
    lua: &'a Lua,
    jit_was_on: bool,
    hook_installed: bool,
    saved_pcall: Option<RegistryKey>,
    saved_xpcall: Option<RegistryKey>,
    saved_jit_on: Option<RegistryKey>,
}

impl<'a> ExecutionGuard<'a> {
    fn install(
        lua: &'a Lua,
        shared: &SharedState,
        timeout: Option<Duration>,
        timed_out: Arc<AtomicBool>,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        timed_out.store(false, Ordering::Relaxed);
        cancelled.store(false, Ordering::Relaxed);
        let proxy = shared.current_service_proxy();
        if proxy.is_none() && timeout.is_none() {
            return Self {
                lua,
                jit_was_on: false,
                hook_installed: false,
                saved_pcall: None,
                saved_xpcall: None,
                saved_jit_on: None,
            };
        }
        let globals = lua.globals();
        let saved_pcall = globals
            .get::<Value>("pcall")
            .ok()
            .and_then(|v| lua.create_registry_value(v).ok());
        let saved_xpcall = globals
            .get::<Value>("xpcall")
            .ok()
            .and_then(|v| lua.create_registry_value(v).ok());
        let mut saved_jit_on = None;

        // LuaJIT bypasses LUA_MASKCOUNT hooks inside JIT-compiled traces, so disable JIT and lock jit.on.
        let jit_was_on = if timeout.is_some() {
            let was_on = lua
                .load(
                    "local on = jit and jit.status and jit.status(); if jit then jit.flush(); jit.off() end; return on == true",
                )
                .eval()
                .unwrap_or(false);
            if let Ok(Value::Table(jit_tbl)) = globals.get::<Value>("jit") {
                saved_jit_on = jit_tbl
                    .get::<Value>("on")
                    .ok()
                    .and_then(|v| lua.create_registry_value(v).ok());
                if let Ok(noop) = lua.load("return function() end").eval::<Function>() {
                    let _ = jit_tbl.set("on", noop);
                }
            }
            was_on
        } else {
            false
        };

        if let (Some(pcall_key), Some(xpcall_key)) = (&saved_pcall, &saved_xpcall)
            && let (Ok(orig_pcall), Ok(orig_xpcall)) = (
                lua.registry_value::<Value>(pcall_key),
                lua.registry_value::<Value>(xpcall_key),
            )
        {
            let abort_timed_out = Arc::clone(&timed_out);
            let abort_cancelled = Arc::clone(&cancelled);
            if let Ok(check_abort) = lua.create_function(move |_, ()| {
                if abort_cancelled.load(Ordering::Relaxed) {
                    Ok(Some(CANCEL_MARKER))
                } else if abort_timed_out.load(Ordering::Relaxed) {
                    Ok(Some(SLOW_MARKER))
                } else {
                    Ok(None)
                }
            }) && let Ok(factory) = lua.load(GUARD_WRAP_LUA).eval::<Function>()
                && let Ok((wpcall, wxpcall)) = factory.call::<(Function, Function)>((
                    orig_pcall,
                    orig_xpcall,
                    check_abort,
                    SLOW_MARKER,
                    CANCEL_MARKER,
                ))
            {
                let _ = globals.set("pcall", wpcall);
                let _ = globals.set("xpcall", wxpcall);
            }
        }

        let deadline = timeout.and_then(|limit| {
            Instant::now().checked_add(limit.clamp(MIN_LUA_TIMEOUT, MAX_LUA_TIMEOUT))
        });
        let _ = lua.set_hook(
            HookTriggers::new().every_nth_instruction(4096),
            move |_, _| {
                if proxy.as_ref().is_some_and(|p| p.cancelled()) {
                    cancelled.store(true, Ordering::Relaxed);
                    return Err(cancel_error());
                }
                if deadline.is_some_and(|limit| Instant::now() >= limit) {
                    timed_out.store(true, Ordering::Relaxed);
                    return Err(slow_error());
                }
                Ok(VmState::Continue)
            },
        );
        Self {
            lua,
            jit_was_on,
            hook_installed: true,
            saved_pcall,
            saved_xpcall,
            saved_jit_on,
        }
    }
}

impl Drop for ExecutionGuard<'_> {
    fn drop(&mut self) {
        if self.hook_installed {
            self.lua.remove_hook();
        }
        let globals = self.lua.globals();
        if let Some(key) = self.saved_pcall.take() {
            if let Ok(val) = self.lua.registry_value::<Value>(&key) {
                let _ = globals.set("pcall", val);
            }
            let _ = self.lua.remove_registry_value(key);
        }
        if let Some(key) = self.saved_xpcall.take() {
            if let Ok(val) = self.lua.registry_value::<Value>(&key) {
                let _ = globals.set("xpcall", val);
            }
            let _ = self.lua.remove_registry_value(key);
        }
        if let Some(key) = self.saved_jit_on.take() {
            if let (Ok(Value::Table(jit_tbl)), Ok(val)) = (
                globals.get::<Value>("jit"),
                self.lua.registry_value::<Value>(&key),
            ) {
                let _ = jit_tbl.set("on", val);
            }
            let _ = self.lua.remove_registry_value(key);
        }
        if self.jit_was_on {
            let _ = self.lua.load("if jit then jit.on() end").exec();
        }
    }
}

/// Gives each template its own `math.random` on each karaoke Line, so one Line's effect never
/// depends on another's.
struct SeededRandom {
    seed: Function,
    blocks: Vec<String>,
    line: String,
    units: HashMap<usize, u32>,
}

impl SeededRandom {
    fn new(lua: &Lua, shared: &SharedState) -> Result<Option<Self>> {
        let blocks = shared.subs.staged.borrow().lists.random_seeds.clone();
        if blocks.is_empty() {
            return Ok(None);
        }
        let math: Table = lua.globals().get("math")?;
        Ok(Some(Self {
            seed: math.get("randomseed")?,
            blocks,
            line: String::new(),
            units: HashMap::new(),
        }))
    }

    fn block(&self, number: i32) -> &str {
        let at = usize::try_from(number - 1).ok();
        at.and_then(|at| self.blocks.get(at)).map_or("", |s| s)
    }

    fn start_line(&mut self, number: i32) {
        self.line = self.block(number).to_owned();
        self.units.clear();
    }

    fn start_template(&mut self, t: &TemplateRef) -> Result<()> {
        let unit = self.units.entry(Rc::as_ptr(t) as usize).or_default();
        let at = *unit;
        *unit += 1;
        let number = t.where_at.as_ref().map_or(0, |w| w.number);
        let seed = template_random_seed(self.block(number), &self.line, at);
        self.seed.call::<()>(seed as f64)
    }
}

impl<'a> Run<'a> {
    fn new(lua: &'a Lua, shared: &'a SharedState, subs: Value) -> Self {
        Self {
            lua,
            shared,
            subs,
            tenv: None,
            meta: None,
            styles: None,
            templates: Templates::default(),
            mode: Mode::Stock,
            owned: BTreeSet::new(),
            problem_lines: BTreeSet::new(),
            deferred: None,
            quiet: false,
            stats: Some(Stats {
                started: Instant::now(),
                prepare: 0.0,
                lines: 0,
                problems: 0,
                issues: Vec::new(),
                issue_keys: BTreeSet::new(),
            }),
            spent: HashMap::new(),
            current_source: 0,
            collecting: false,
            head: Head::default(),
            furigana_off: false,
            layout: None,
            collected: BTreeMap::new(),
            chunks: HashMap::new(),
            random: None,
            template: 0,
            passes: 0,
            made_bytes: 0,
            unit: MadeAt::default(),
            timeout: None,
            timed_out: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    fn check_aborted(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(cancel_error());
        }
        if self.timed_out.load(Ordering::Relaxed) {
            return Err(slow_error());
        }
        Ok(())
    }

    fn take_timeout(&self) -> Option<Duration> {
        let mut staged = self.shared.subs.staged.borrow_mut();
        let mut explicit = None;
        staged.lists.info.retain(|info| {
            if info.key == LUA_TIMEOUT_MS_KEY {
                if let Ok(ms) = info.value.trim().parse::<u64>()
                    && ms > 0
                {
                    explicit =
                        Some(Duration::from_millis(ms).clamp(MIN_LUA_TIMEOUT, MAX_LUA_TIMEOUT));
                }
                false
            } else {
                true
            }
        });
        explicit.or_else(|| (!staged.lists.random_seeds.is_empty()).then_some(DEFAULT_LUA_TIMEOUT))
    }

    fn seed_random(&mut self, t: &TemplateRef) -> Result<()> {
        self.template = t.where_at.as_ref().map_or(0, |w| w.number);
        self.random
            .as_mut()
            .map_or(Ok(()), |random| random.start_template(t))
    }

    fn number_at(&self, index: i32) -> i32 {
        let staged = self.shared.subs.staged.borrow();
        index - (staged.lists.info.len() + staged.lists.styles.len()) as i32
    }

    fn problem(
        &mut self,
        level: i32,
        where_at: Option<Where>,
        at: Option<At>,
        message: String,
    ) -> Result<()> {
        if self.quiet {
            return Ok(());
        }
        if let Some(ref w) = where_at {
            self.problem_lines.insert(w.index);
        }
        if let Some(ref mut stats) = self.stats {
            stats.problems += 1;
            if let Some(ref w) = where_at {
                let key = format!(
                    "{}:{}:{}:{}",
                    w.index,
                    at.map_or(0, |a| a.start),
                    at.map_or(0, |a| a.length),
                    if at.is_some() { "" } else { &message }
                );
                if !stats.issue_keys.contains(&key) && stats.issues.len() < 100 {
                    stats.issue_keys.insert(key);
                    stats.issues.push(Issue {
                        where_at: w.clone(),
                        at,
                        message: message.clone(),
                    });
                }
            }
        }
        if let Some(ref mut deferred) = self.deferred {
            deferred.push(Deferred {
                level,
                where_at,
                message,
            });
            Ok(())
        } else {
            let number = where_at.as_ref().map_or(0, |w| w.number);
            self.report(level, where_at.as_ref(), message, number)
        }
    }

    fn report(
        &self,
        level: i32,
        where_at: Option<&Where>,
        mut message: String,
        number: i32,
    ) -> Result<()> {
        if let Some(w) = where_at {
            let kind = if w.kind == "code" { "Code" } else { "Template" };
            let _ = writeln!(message, "{kind} Line: {number}");
        }
        message.push('\n');
        debug_out(self.lua, level, &message)
    }

    fn spend(&mut self, t: &TemplateRef, since: Instant, generated: i32) {
        if self.stats.is_some() && !self.quiet {
            let key = Rc::as_ptr(t) as usize;
            let entry = self.spent.entry(key).or_default();
            entry.seconds += since.elapsed().as_secs_f64();
            entry.generated += generated;
        }
    }

    fn size(&self) -> i32 {
        self.shared.subs.staged.borrow().size() as i32
    }

    fn dialogue_at(&self, index: i32) -> Option<MacroDialogueLine> {
        let staged = self.shared.subs.staged.borrow();
        let first = (staged.lists.info.len() + staged.lists.styles.len()) as i32 + 1;
        if index < first || index >= first + staged.dialogue_len() as i32 {
            return None;
        }
        Some(staged.dialogue((index - first) as usize).clone())
    }

    fn is_karaoke_at(&self, index: i32) -> bool {
        let staged = self.shared.subs.staged.borrow();
        let first = (staged.lists.info.len() + staged.lists.styles.len()) as i32 + 1;
        if index < first || index >= first + staged.dialogue_len() as i32 {
            return false;
        }
        is_karaoke(staged.dialogue((index - first) as usize))
    }

    fn is_generated_at(&self, index: i32) -> bool {
        let staged = self.shared.subs.staged.borrow();
        let first = (staged.lists.info.len() + staged.lists.styles.len()) as i32 + 1;
        if index < first || index >= first + staged.dialogue_len() as i32 {
            return false;
        }
        is_generated(staged.dialogue((index - first) as usize))
    }

    fn collect_head(&mut self) -> Result<()> {
        progress_task(self.lua, "Collecting header data...")?;
        let (meta, styles, head) = push_karaskel_head(self.lua, &self.subs, true, None, None)?;
        self.meta = Some(meta);
        self.styles = Some(styles);
        self.head = head;
        Ok(())
    }

    fn parse(&mut self, keep_fx: bool) -> Result<()> {
        progress_task(self.lua, "Parsing templates...")?;
        let (entries, mode_line) = {
            let staged = self.shared.subs.staged.borrow();
            let prefix = staged.lists.info.len() + staged.lists.styles.len();
            let mut entries = vec![SubsEntry::default(); prefix];
            entries.reserve(staged.dialogue_len());
            for i in 0..staged.dialogue_len() {
                let d = staged.dialogue(i);
                entries.push(SubsEntry {
                    dialogue: true,
                    comment: d.comment,
                    layer: d.layer,
                    effect: d.effect.clone(),
                    text: d.text.clone(),
                    style: d.style.clone(),
                });
            }
            let mode_line = staged
                .lists
                .info
                .iter()
                .rev()
                .find(|info| info.key == MODE_KEY)
                .map(|info| info.value.clone());
            (entries, mode_line)
        };

        let tonumber_fn: Function = self.lua.globals().get("tonumber")?;
        let to_number = |text: &str| -> Option<f64> {
            match tonumber_fn.call::<Value>(text).ok()? {
                Value::Number(f) => Some(f),
                Value::Integer(i) => Some(i as f64),
                _ => None,
            }
        };

        self.mode = mode_of(mode_line.as_deref(), &entries);
        let parsed = parse_templates(&entries, keep_fx, to_number, self.mode);
        for p in parsed.problems {
            self.problem(p.level, p.where_at, p.at, p.message)?;
        }
        if !parsed.removed.is_empty() {
            let delete = subs_method(&self.subs, "delete")?;
            let mut args = MultiValue::with_capacity(parsed.removed.len());
            for i in parsed.removed {
                args.push_back(Value::Integer(i64::from(i)));
            }
            delete.call::<()>(args)?;
        }
        progress_set(self.lua, 100.0)?;
        self.templates = parsed.templates;
        Ok(())
    }

    fn make_tenv(&mut self) -> Result<()> {
        let meta = self.meta.as_ref().expect("meta collected");
        let styles = self.styles.as_ref().expect("styles collected");
        let tenv = build_tenv(self.lua, &self.subs, meta, styles, self.mode)?;
        self.tenv = Some(tenv);
        Ok(())
    }

    fn compile_chunk(
        &mut self,
        source: &str,
        name: &str,
    ) -> Result<std::result::Result<Function, String>> {
        let mut key = String::with_capacity(name.len() + 1 + source.len());
        key.push_str(name);
        key.push('\0');
        key.push_str(source);
        if let Some(existing) = self.chunks.get(&key) {
            return match existing {
                CompiledChunk::Ok(reg) => Ok(Ok(self.lua.registry_value::<Function>(reg)?)),
                CompiledChunk::Err(err) => Ok(Err(err.clone())),
            };
        }
        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        match self
            .lua
            .load(source)
            .set_name(name)
            .set_environment(tenv)
            .into_function()
        {
            Ok(func) => {
                let reg = self.lua.create_registry_value(func.clone())?;
                self.chunks.insert(key, CompiledChunk::Ok(reg));
                Ok(Ok(func))
            }
            Err(err) => {
                let msg = lua_error_text(&err);
                self.chunks.insert(key, CompiledChunk::Err(msg.clone()));
                Ok(Err(msg))
            }
        }
    }

    fn undo_k_retime(&self) -> Result<()> {
        let undo: Table = self.lua.named_registry_value(K_RETIME_UNDO)?;
        let mut any = false;
        for pair in undo.pairs::<Table, Table>() {
            any = true;
            let (syl, saved) = pair?;
            syl.set("start_time", saved.raw_get::<Value>(1i64)?)?;
            syl.set("end_time", saved.raw_get::<Value>(2i64)?)?;
        }
        if any {
            self.lua
                .set_named_registry_value(K_RETIME_UNDO, self.lua.create_table()?)?;
        }
        Ok(())
    }

    fn run_loop<F>(&mut self, init_maxj: f64, mut body: F) -> Result<()>
    where
        F: FnMut(&mut Self) -> Result<()>,
    {
        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        tenv.set("maxj", init_maxj)?;
        tenv.set("j", 0.0f64)?;
        loop {
            let j_val: Value = tenv.get("j")?;
            let maxj_val: Value = tenv.get("maxj")?;
            let (j, maxj) = match (&j_val, &maxj_val) {
                (Value::Number(a), Value::Number(b)) => (*a, *b),
                (Value::Integer(a), Value::Number(b)) => (*a as f64, *b),
                (Value::Number(a), Value::Integer(b)) => (*a, *b as f64),
                (Value::Integer(a), Value::Integer(b)) => (*a as f64, *b as f64),
                _ => {
                    return Err(Error::runtime(format!(
                        "attempt to compare {} with {}",
                        maxj_val.type_name(),
                        j_val.type_name()
                    )));
                }
            };
            if j >= maxj || cancelled(self.lua)? {
                break;
            }
            tenv.set("j", j + 1.0)?;
            self.passes += 1;
            self.stay_within_limits()?;
            body(self)?;
            self.undo_k_retime()?;
        }
        Ok(())
    }

    fn stay_within_limits(&self) -> Result<()> {
        let too_many = self.passes > MAX_PASSES || self.made_bytes > MAX_PAYLOAD;
        if self.random.is_some() && too_many {
            return Err(Error::runtime(too_many_lines_error(self.template)));
        }
        Ok(())
    }

    fn within_maxloop(&self) -> Result<bool> {
        if self.mode != Mode::KaraOK {
            return Ok(true);
        }
        let tenv = self.tenv.as_ref().expect("tenv created");
        let j = field_number(tenv, "j")?;
        let maxj = field_number(tenv, "maxj")?;
        Ok(j <= maxj)
    }

    fn set_name(&mut self, field: &str, val: Option<Value>) -> Result<()> {
        let tenv = self.tenv.as_ref().expect("tenv created");
        if self.mode == Mode::Stock && !self.owned.contains(field) {
            if val.is_none() {
                return Ok(());
            }
            let existing: Value = tenv.get(field)?;
            if !matches!(existing, Value::Nil) {
                return Ok(());
            }
            self.owned.insert(field.to_owned());
        }
        tenv.set(field, val.unwrap_or(Value::Nil))?;
        Ok(())
    }

    fn run_code(&mut self, t: &Template) -> Result<()> {
        let compiled = self.compile_chunk(&t.text, "template code")?;
        let func = match compiled {
            Ok(f) => f,
            Err(err) => {
                self.problem(
                    2,
                    t.where_at.clone(),
                    None,
                    format!(
                        "Failed to parse Lua code: {err}\nCode that failed to parse: {}\n",
                        t.text
                    ),
                )?;
                return Ok(());
            }
        };
        let loops = t.loops;
        let where_at = t.where_at.clone();
        let text = t.text.clone();
        self.run_loop(loops, |this| {
            if let Err(err) = func.call::<()>(()) {
                this.check_aborted()?;
                if is_cancel_error(&err) || is_slow_error(&err) {
                    return Err(err);
                }
                let msg = lua_error_text(&err);
                this.problem(
                    2,
                    where_at.clone(),
                    None,
                    format!(
                        "Runtime error in template code: {msg}\nCode producing error: {text}\n"
                    ),
                )?;
            }
            this.check_aborted()?;
            Ok(())
        })
    }

    fn evaluate(&mut self, expression: &str) -> Result<Evaluated> {
        let source = format!("return ({expression})");
        let func = match self.compile_chunk(&source, &source)? {
            Ok(f) => f,
            Err(err) => {
                return Ok(Evaluated {
                    kind: EvaluatedKind::ParseError,
                    text: err,
                });
            }
        };
        let val = match func.call::<Value>(()) {
            Ok(v) => {
                self.check_aborted()?;
                v
            }
            Err(err) => {
                self.check_aborted()?;
                if is_cancel_error(&err) || is_slow_error(&err) {
                    return Err(err);
                }
                return Ok(Evaluated {
                    kind: EvaluatedKind::RuntimeError,
                    text: lua_error_text(&err),
                });
            }
        };
        match val {
            Value::String(s) => Ok(Evaluated {
                kind: EvaluatedKind::Text,
                text: s.to_string_lossy(),
            }),
            Value::Number(f) => Ok(Evaluated {
                kind: EvaluatedKind::Text,
                text: number_text(f),
            }),
            Value::Integer(i) => Ok(Evaluated {
                kind: EvaluatedKind::Text,
                text: i.to_string(),
            }),
            Value::Nil | Value::Boolean(false) => Ok(Evaluated::default()),
            other => Err(Error::runtime(format!(
                "invalid replacement value (a {})",
                other.type_name()
            ))),
        }
    }

    fn run_text(
        &mut self,
        text: &str,
        vars: Option<&Variables>,
        where_at: Option<&Where>,
        parts: Option<&[Part]>,
    ) -> Result<String> {
        let pending_err: RefCell<Option<Error>> = RefCell::new(None);
        type PendingProblem = (i32, Option<Where>, Option<At>, String);
        let pending_problems: RefCell<Vec<PendingProblem>> = RefCell::new(Vec::new());
        let out = {
            let mut eval = |expr: &str| -> Evaluated {
                if pending_err.borrow().is_some() {
                    return Evaluated::default();
                }
                match self.evaluate(expr) {
                    Ok(ev) => ev,
                    Err(err) => {
                        *pending_err.borrow_mut() = Some(err);
                        Evaluated::default()
                    }
                }
            };
            let mut report = |level: i32, w: Option<Where>, at: Option<At>, msg: String| {
                pending_problems.borrow_mut().push((level, w, at, msg));
            };
            run_text_template(text, vars, where_at, parts, &mut eval, &mut report)
        };
        if let Some(err) = pending_err.into_inner() {
            return Err(err);
        }
        for (level, w, at, msg) in pending_problems.into_inner() {
            self.problem(level, w, at, msg)?;
        }
        Ok(out)
    }

    fn matches(&self, t: &Template, line: &Table) -> Result<bool> {
        if let Some(ref style) = t.style {
            let v: Value = line.get("style")?;
            let same = matches!(v, Value::String(ref s) if s.to_string_lossy() == style.as_str());
            if !same {
                return Ok(false);
            }
        }
        if let Some(ref group) = t.stylegroup
            && !field_string(line, "style")?.contains(group.as_str())
        {
            return Ok(false);
        }
        let Some(ref fxgroup) = t.fxgroup else {
            return Ok(true);
        };
        let tenv = self.tenv.as_ref().expect("tenv created");
        let fxg: Table = tenv.get("fxgroup")?;
        let v: Value = fxg.get(fxgroup.as_str())?;
        Ok(!matches!(v, Value::Boolean(false)))
    }

    fn emit(&mut self, newline: &Table) -> Result<()> {
        if self.collecting {
            let key = self.lua.create_registry_value(newline.clone())?;
            self.collected
                .entry(self.current_source)
                .or_default()
                .push(key);
            return Ok(());
        }
        let append = subs_method(&self.subs, "append")?;
        append.call::<()>(newline.clone())?;
        let added = i64::from(self.size());
        let subs = &self.shared.subs;
        let _ = subs.hikari_set_source(added, i64::from(self.current_source));
        if self.random.is_some() {
            self.made_bytes += subs.set_made_at(added, self.made_at()?);
        }
        Ok(())
    }

    fn made_at(&self) -> Result<MadeAt> {
        let tenv = self.tenv.as_ref().expect("tenv created");
        let (pass, passes) = (field_number(tenv, "j")?, field_number(tenv, "maxj")?);
        let mut made_at = self.unit.clone();
        if pass > 1.0 || passes > 1.0 {
            made_at.parts.push(("loop".to_owned(), pass as i32));
        }
        Ok(made_at)
    }

    /// The number of the first highlight of `line`'s syllable `syl`, from 0.
    fn highlights_before(&self, line: &Table, syl: i32) -> Result<i32> {
        let kara: Table = line.get("kara")?;
        let mut count = 0;
        for i in 1..syl {
            if let Value::Table(before) = kara.raw_get::<Value>(i)?
                && let Value::Table(highlights) = before.get::<Value>("highlights")?
            {
                count += field_number(&highlights, "n")? as i32;
            }
        }
        Ok(count)
    }

    fn needs_units(&self) -> bool {
        if self.mode == Mode::KaraOK
            || !self.templates.word.is_empty()
            || !self.templates.furichar.is_empty()
            || !self.templates.chr.is_empty()
        {
            return true;
        }
        self.templates
            .line
            .iter()
            .any(|t| matches!(t.unit, Unit::Word | Unit::Char))
    }

    fn push_units(&self, line: &Table, u: &KaraOkUnits) -> Result<()> {
        let kara: Table = line.get("kara")?;
        let furi: Table = line.get("furi")?;
        let styleref: Value = line.get("styleref")?;
        let furistyle: Value = line.get("furistyle")?;
        line.set("length", f64::from(u.length))?;

        for (i, &ci) in u.syl_ci.iter().enumerate() {
            if let Ok(Value::Table(syl)) = kara.raw_get::<Value>(i as i64) {
                if i > 0 {
                    syl.set("ci", f64::from(ci))?;
                }
                let chars_tbl = self
                    .lua
                    .create_table_with_capacity(u.syl_chars[i].len(), 1)?;
                chars_tbl.set("n", 0.0f64)?;
                syl.set("chars", chars_tbl)?;
            }
        }

        let make_list = |n: usize| -> Result<Table> {
            let t = self.lua.create_table_with_capacity(n, 1)?;
            t.set("n", n as f64)?;
            Ok(t)
        };
        let append_item = |owner: &Table, field: &str, item: &Table| -> Result<()> {
            let t: Table = owner.get(field)?;
            let n = field_number(&t, "n")? as i64 + 1;
            t.raw_set(n, item.clone())?;
            t.set("n", n as f64)?;
            Ok(())
        };
        let set_fields = |t: &Table, k: &KaraUnit| -> Result<()> {
            t.set("tags", k.tags.as_str())?;
            t.set("text", k.text.as_str())?;
            t.set("text_stripped", k.stripped.as_str())?;
            t.set("text_spacestripped", k.space_stripped.as_str())?;
            t.set("prespace", k.prespace.as_str())?;
            t.set("postspace", k.postspace.as_str())?;
            t.set("width", k.width)?;
            t.set("left", k.left)?;
            t.set("center", k.center)?;
            t.set("right", k.right)?;
            t.set("prespacewidth", k.prespace_width)?;
            t.set("postspacewidth", k.postspace_width)?;
            t.set("length", f64::from(k.length))?;
            if k.timed {
                t.set("start_time", k.start)?;
                t.set("end_time", k.end)?;
                t.set("duration", k.duration)?;
            } else {
                for f in ["start_time", "end_time", "duration"] {
                    t.set(f, line.get::<Value>(f)?)?;
                }
            }
            Ok(())
        };

        let words = make_list(u.words.len())?;
        for (w_idx, k) in u.words.iter().enumerate() {
            let t = self.lua.create_table()?;
            t.set("i", f64::from(k.i))?;
            t.set("ci", f64::from(k.ci))?;
            set_fields(&t, k)?;
            t.set("chars", make_list(0)?)?;
            let wkara = make_list(k.kara.len())?;
            for (j, &s_idx) in k.kara.iter().enumerate() {
                wkara.raw_set((j + 1) as i64, kara.raw_get::<Value>(i64::from(s_idx))?)?;
            }
            t.set("kara", wkara)?;
            t.set("style", styleref.clone())?;
            if k.timed {
                let hls = make_list(k.highlights.len())?;
                for (h_idx, h) in k.highlights.iter().enumerate() {
                    let ht = self.lua.create_table_with_capacity(0, 3)?;
                    ht.set("duration", h.duration)?;
                    ht.set("start_time", h.start)?;
                    ht.set("end_time", h.end)?;
                    hls.raw_set((h_idx + 1) as i64, ht)?;
                }
                t.set("highlights", hls)?;
                let first_syl: Table = kara.raw_get(i64::from(k.kara[0]))?;
                t.set("si", first_syl.get::<Value>("i")?)?;
                t.set("inline_fx", first_syl.get::<Value>("inline_fx")?)?;
            }
            words.raw_set((w_idx + 1) as i64, t)?;
        }
        for (i, &wi) in u.syl_word.iter().enumerate().skip(1) {
            if wi == 0 {
                continue;
            }
            let syl: Table = kara.raw_get(i as i64)?;
            let word: Value = words.raw_get(i64::from(wi))?;
            syl.set("word", word)?;
            syl.set("wi", f64::from(wi))?;
        }

        let chars = make_list(u.chars.len())?;
        for (c_idx, k) in u.chars.iter().enumerate() {
            let t = self.lua.create_table()?;
            t.set("i", f64::from(k.i))?;
            t.set("ci", f64::from(k.ci))?;
            set_fields(&t, k)?;
            t.set("style", styleref.clone())?;
            if k.word > 0 {
                let word: Table = words.raw_get(i64::from(k.word))?;
                t.set("word", word.clone())?;
                t.set("wi", f64::from(k.word))?;
                append_item(&word, "chars", &t)?;
            }
            if k.timed {
                let syll: Table = kara.raw_get(i64::from(k.syl))?;
                t.set("syll", syll.clone())?;
                t.set("si", f64::from(k.syl))?;
                t.set("highlights", syll.get::<Value>("highlights")?)?;
                t.set("inline_fx", syll.get::<Value>("inline_fx")?)?;
                append_item(&syll, "chars", &t)?;
            }
            chars.raw_set((c_idx + 1) as i64, t)?;
        }

        let fchars = make_list(u.fchars.len())?;
        for (c_idx, k) in u.fchars.iter().enumerate() {
            let t = self.lua.create_table()?;
            set_fields(&t, k)?;
            t.set("style", furistyle.clone())?;
            let part: Table = furi.raw_get(i64::from(k.syl + 1))?;
            t.set("syll", part.clone())?;
            t.set("si", f64::from(k.syl + 1))?;
            t.set("isfuri", true)?;
            t.set("height", part.get::<Value>("height")?)?;
            t.set("highlights", part.get::<Value>("highlights")?)?;
            t.set("inline_fx", part.get::<Value>("inline_fx")?)?;
            fchars.raw_set((c_idx + 1) as i64, t)?;
        }

        line.set("words", words)?;
        line.set("chars", chars)?;
        line.set("fchars", fchars)?;
        Ok(())
    }

    fn apply_one(
        &mut self,
        syl: &Table,
        line: &Table,
        t: &Template,
        vars: &mut Variables,
        skip_perchar: bool,
        skip_multi: bool,
    ) -> Result<i32> {
        if cancelled(self.lua)? {
            return Ok(0);
        }
        let mut applied = 0;
        if let Some(ref fx) = t.fx {
            let v: Value = syl.get("inline_fx")?;
            let same = matches!(v, Value::String(ref s) if s.to_string_lossy() == fx.as_str());
            if !same {
                return Ok(0);
            }
        }
        if t.noblank && syl_blank(syl, self.mode)? {
            return Ok(0);
        }
        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        if !skip_perchar && t.perchar {
            let charsyl = copy_table(self.lua, syl)?;
            tenv.set("syl", charsyl.clone())?;
            let graph_val: Value = tenv.get("graphemes")?;
            let graphemes = !matches!(graph_val, Value::Boolean(false));
            let style: Value = syl.get("style")?;
            let mut left = field_number(syl, "left")?;
            let text = field_concatenated(syl, "text_stripped")?;
            let split = if graphemes {
                CharSplit::Graphemes
            } else {
                CharSplit::CodePoints
            };
            let aegisub: Table = self.lua.globals().get("aegisub")?;
            let text_extents: Function = aegisub.get("text_extents")?;
            for (at, c) in chars_of(&text, split).into_iter().enumerate() {
                for f in ["text", "text_stripped", "text_spacestripped"] {
                    charsyl.set(f, c.as_str())?;
                }
                charsyl.set("prespace", "")?;
                charsyl.set("postspace", "")?;
                let width = if matches!(c.as_str(), "\\N" | "\\n") {
                    0.0
                } else {
                    let w_val: Value = text_extents.call((style.clone(), c.as_str()))?;
                    value_as_number(&w_val).ok_or_else(|| {
                        Error::runtime(format!(
                            "attempt to perform arithmetic on local 'width' (a {} value)",
                            w_val.type_name()
                        ))
                    })?
                };
                charsyl.set("left", left)?;
                charsyl.set("center", left + width / 2.0)?;
                charsyl.set("right", left + width)?;
                charsyl.set("prespacewidth", 0.0f64)?;
                charsyl.set("postspacewidth", 0.0f64)?;
                left += width;
                syl_variables(vars, line, &charsyl, self.mode)?;
                let unit = self.unit.clone();
                self.unit.parts.push(("char".to_owned(), at as i32 + 1));
                applied += self.apply_one(&charsyl, line, t, vars, true, false)?;
                self.unit = unit;
            }
            return Ok(applied);
        }
        if !skip_multi && t.multi {
            let hlsyl = copy_table(self.lua, syl)?;
            tenv.set("syl", hlsyl.clone())?;
            let highlights: Table = syl.get("highlights")?;
            let n = field_number(&highlights, "n")? as i64;
            let unit = self.unit.clone();
            let before = match unit.parts.first() {
                Some((word, syl)) if word == "syl" && *syl > 0 && self.random.is_some() => {
                    Some(self.highlights_before(line, *syl)?)
                }
                _ => None,
            };
            for hl in 1..=n {
                if let Some(before) = before {
                    self.unit.parts[0] = ("highlight".to_owned(), before + hl as i32);
                }
                let h_tbl: Table = highlights.raw_get(hl)?;
                for f in ["start_time", "end_time", "duration"] {
                    hlsyl.set(f, h_tbl.get::<Value>(f)?)?;
                }
                syl_variables(vars, line, &hlsyl, self.mode)?;
                applied += self.apply_one(&hlsyl, line, t, vars, true, true)?;
            }
            self.unit = unit;
            return Ok(applied);
        }
        if t.code {
            tenv.set("line", line.clone())?;
            self.run_code(t)?;
        } else {
            let loops = t.loops;
            let layer = f64::from(t.layer);
            let t_text = t.text.clone();
            let t_where = t.where_at.clone();
            let keeptags = t.keeptags;
            let addtext = t.addtext;
            self.run_loop(loops, |this| {
                let newline = copy_table(this.lua, line)?;
                let style_val: Value = syl.get("style")?;
                newline.set("styleref", style_val.clone())?;
                let Value::Table(style_tbl) = style_val else {
                    return Err(Error::runtime(format!(
                        "attempt to index field 'style' (a {} value)",
                        style_val.type_name()
                    )));
                };
                newline.set("style", style_tbl.get::<Value>("name")?)?;
                newline.set("layer", layer)?;
                tenv.set("line", newline.clone())?;
                let mut text = this.run_text(&t_text, Some(vars), t_where.as_ref(), None)?;
                if keeptags {
                    text.push_str(&field_concatenated(syl, "text")?);
                } else if addtext {
                    text.push_str(&field_concatenated(syl, "text_stripped")?);
                }
                newline.set("text", text)?;
                newline.set("effect", "fx")?;
                if this.within_maxloop()? {
                    this.emit(&newline)?;
                    applied += 1;
                }
                Ok(())
            })?;
        }
        Ok(applied)
    }

    fn apply_syllable_templates(
        &mut self,
        syl: &Table,
        line: &Table,
        list: &[TemplateRef],
        vars: &mut Variables,
    ) -> Result<bool> {
        let mut applied = 0;
        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        for t in list {
            if !self.matches(t, line)? {
                continue;
            }
            if cancelled(self.lua)? {
                break;
            }
            tenv.set("syl", syl.clone())?;
            tenv.set("basesyl", syl.clone())?;
            syl_variables(vars, line, syl, self.mode)?;
            self.seed_random(t)?;
            self.unit.template = t.where_at.as_ref().map_or(0, |at| at.number);
            let since = Instant::now();
            let generated = self.apply_one(syl, line, t, vars, false, false)?;
            self.spend(t, since, generated);
            applied += generated;
        }
        Ok(applied > 0)
    }

    fn apply_units<F>(
        &mut self,
        line: &Table,
        list_name: &str,
        templates: &[TemplateRef],
        vars: &mut Variables,
        from: i64,
        mut set_unit_names: Option<F>,
    ) -> Result<bool>
    where
        F: FnMut(&mut Self, &Table) -> Result<()>,
    {
        if templates.is_empty() {
            return Ok(false);
        }
        let mut applied = false;
        let units_val: Value = line.get(list_name)?;
        let n = match &units_val {
            Value::Table(t) => field_number(t, "n")? as i64,
            _ => 0,
        };
        let Value::Table(units) = units_val else {
            return Ok(false);
        };
        for i in from..=n {
            if cancelled(self.lua)? {
                break;
            }
            let unit: Table = units.raw_get(i)?;
            if self.random.is_some() {
                let word = match list_name {
                    "kara" => "syl",
                    "words" => "word",
                    "furi" => "furi",
                    _ => "char",
                };
                self.unit.parts = vec![(word.to_owned(), i as i32)];
                self.unit.unit = Some(field_concatenated(&unit, "text_stripped")?);
            }
            if let Some(ref mut f) = set_unit_names {
                f(self, &unit)?;
            }
            if self.apply_syllable_templates(&unit, line, templates, vars)? {
                applied = true;
            }
        }
        Ok(applied)
    }

    fn apply_line(&mut self, line: &Table) -> Result<bool> {
        let kara_ok = self.mode == Mode::KaraOK;
        let mut applied = false;
        let mut v = Variables::new();
        let put = |v: &mut Variables, name: &str, val: Option<KtValue>| {
            if let Some(val) = val {
                v.insert(name.to_owned(), val);
            }
        };
        let styleref: Value = line.get("styleref")?;
        let margin = |own: &str, styled: &str| -> Result<Option<KtValue>> {
            if field_number(line, own)? > 0.0 {
                return field_kt_value(line, own);
            }
            let Value::Table(ref st) = styleref else {
                return Err(Error::runtime(format!(
                    "attempt to index field 'styleref' (a {} value)",
                    styleref.type_name()
                )));
            };
            field_kt_value(st, styled)
        };
        put(&mut v, "layer", field_kt_value(line, "layer")?);
        put(&mut v, "lstart", field_kt_value(line, "start_time")?);
        put(&mut v, "lend", field_kt_value(line, "end_time")?);
        put(&mut v, "ldur", field_kt_value(line, "duration")?);
        put(
            &mut v,
            "lmid",
            Some(KtValue::Number(
                field_number(line, "start_time")? + field_number(line, "duration")? / 2.0,
            )),
        );
        put(&mut v, "style", field_kt_value(line, "style")?);
        put(&mut v, "actor", field_kt_value(line, "actor")?);
        put(&mut v, "margin_l", margin("margin_l", "margin_l")?);
        put(&mut v, "margin_r", margin("margin_r", "margin_r")?);
        put(&mut v, "margin_t", margin("margin_t", "margin_t")?);
        put(&mut v, "margin_b", margin("margin_b", "margin_b")?);
        put(&mut v, "margin_v", margin("margin_t", "margin_t")?);

        let kara: Table = line.get("kara")?;
        let _syln = field_number(&kara, "n")? as i32;
        put(&mut v, "syln", field_kt_value(&kara, "n")?);
        put(&mut v, "li", field_kt_value(line, "i")?);
        let left = field_number(line, "left")?;
        let width = field_number(line, "width")?;
        let tenths = |x: f64| (x * 10.0 + 0.5).floor() / 10.0;
        if kara_ok {
            put(&mut v, "lleft", Some(KtValue::Number(tenths(left))));
            put(
                &mut v,
                "lcenter",
                Some(KtValue::Number(
                    (left * 10.0 + width * 5.0 + 0.5).floor() / 10.0,
                )),
            );
            put(
                &mut v,
                "lright",
                Some(KtValue::Number(
                    (left * 10.0 + width * 10.0 + 0.5).floor() / 10.0,
                )),
            );
            put(&mut v, "lwidth", Some(KtValue::Number(tenths(width))));
            put(
                &mut v,
                "ltop",
                Some(KtValue::Number(tenths(field_number(line, "top")?))),
            );
            put(
                &mut v,
                "lmiddle",
                Some(KtValue::Number(tenths(field_number(line, "middle")?))),
            );
            put(
                &mut v,
                "lbottom",
                Some(KtValue::Number(tenths(field_number(line, "bottom")?))),
            );
            put(
                &mut v,
                "lheight",
                Some(KtValue::Number(tenths(field_number(line, "height")?))),
            );
            put(
                &mut v,
                "lx",
                Some(KtValue::Number(tenths(field_number(line, "x")?))),
            );
            put(
                &mut v,
                "ly",
                Some(KtValue::Number(tenths(field_number(line, "y")?))),
            );
            put(&mut v, "llen", field_kt_value(line, "length")?);
        } else {
            put(&mut v, "lleft", Some(KtValue::Number((left + 0.5).floor())));
            put(
                &mut v,
                "lcenter",
                Some(KtValue::Number((left + width / 2.0 + 0.5).floor())),
            );
            put(
                &mut v,
                "lright",
                Some(KtValue::Number((left + width + 0.5).floor())),
            );
            put(
                &mut v,
                "lwidth",
                Some(KtValue::Number((width + 0.5).floor())),
            );
            put(
                &mut v,
                "ltop",
                Some(KtValue::Number((field_number(line, "top")? + 0.5).floor())),
            );
            put(
                &mut v,
                "lmiddle",
                Some(KtValue::Number(
                    (field_number(line, "middle")? + 0.5).floor(),
                )),
            );
            put(
                &mut v,
                "lbottom",
                Some(KtValue::Number(
                    (field_number(line, "bottom")? + 0.5).floor(),
                )),
            );
            put(
                &mut v,
                "lheight",
                Some(KtValue::Number(
                    (field_number(line, "height")? + 0.5).floor(),
                )),
            );
            put(
                &mut v,
                "lx",
                Some(KtValue::Number((field_number(line, "x")? + 0.5).floor())),
            );
            put(
                &mut v,
                "ly",
                Some(KtValue::Number((field_number(line, "y")? + 0.5).floor())),
            );
        }

        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        tenv.set("orgline", line.clone())?;
        for f in ["line", "syl", "basesyl"] {
            tenv.set(f, Value::Nil)?;
        }
        for f in ["word", "baseword", "syll", "basesyll", "char", "basechar"] {
            self.set_name(f, None)?;
        }

        let copy_var = |v: &mut Variables, from: &str, to: &str| {
            if let Some(val) = v.get(from).cloned() {
                v.insert(to.to_owned(), val);
            } else {
                v.remove(to);
            }
        };

        let line_templates = self.templates.line.clone();
        for t in &line_templates {
            if !self.matches(t, line)? {
                continue;
            }
            if cancelled(self.lua)? {
                break;
            }
            copy_var(&mut v, "lstart", "start");
            copy_var(&mut v, "lend", "end");
            copy_var(&mut v, "ldur", "dur");
            if let Some(KtValue::Number(dur)) = v.get("dur") {
                v.insert("kdur".to_owned(), KtValue::Number((dur / 10.0).floor()));
            } else {
                return Err(Error::runtime(
                    "attempt to perform arithmetic on field 'dur'",
                ));
            }
            for (from, to) in [
                ("lmid", "mid"),
                ("li", "i"),
                ("lleft", "left"),
                ("lcenter", "center"),
                ("lright", "right"),
                ("lwidth", "width"),
                ("ltop", "top"),
                ("lmiddle", "middle"),
                ("lbottom", "bottom"),
                ("lheight", "height"),
                ("lx", "x"),
                ("ly", "y"),
            ] {
                copy_var(&mut v, from, to);
            }
            if kara_ok {
                copy_var(&mut v, "llen", "len");
            }

            self.seed_random(t)?;
            self.unit = MadeAt {
                template: t.where_at.as_ref().map_or(0, |at| at.number),
                ..MadeAt::default()
            };
            let since = Instant::now();
            let mut generated = 0;
            let loops = t.loops;
            self.run_loop(loops, |this| {
                if t.code {
                    tenv.set("line", line.clone())?;
                    return this.run_code(t);
                }
                applied = true;
                let newline = copy_table(this.lua, line)?;
                tenv.set("line", newline.clone())?;
                newline.set("layer", f64::from(t.layer))?;
                let mut buffer = String::new();
                if !kara_ok {
                    newline.set("text", "")?;
                }
                let append_piece =
                    |newline: &Table, buffer: &mut String, piece: String| -> Result<()> {
                        if kara_ok {
                            buffer.push_str(&piece);
                        } else {
                            let before = field_concatenated(newline, "text")?;
                            newline.set("text", format!("{before}{piece}"))?;
                        }
                        Ok(())
                    };
                if !t.pre.is_empty() {
                    let s =
                        this.run_text(&t.pre, Some(&v), t.pre_where.as_ref(), Some(&t.pre_parts))?;
                    append_piece(&newline, &mut buffer, s)?;
                }
                if !t.text.is_empty() {
                    let units_val: Value = match t.unit {
                        Unit::Word => line.get("words")?,
                        Unit::Char => line.get("chars")?,
                        _ => Value::Table(kara.clone()),
                    };
                    if let Value::Table(units) = units_val {
                        let n = field_number(&units, "n")? as i64;
                        for i in 1..=n {
                            let unit: Table = units.raw_get(i)?;
                            tenv.set("syl", unit.clone())?;
                            tenv.set("basesyl", unit.clone())?;
                            if t.unit == Unit::Word {
                                this.set_name("word", Some(Value::Table(unit.clone())))?;
                                this.set_name("baseword", Some(Value::Table(unit.clone())))?;
                            } else if t.unit == Unit::Char || kara_ok {
                                let w: Value = unit.get("word")?;
                                this.set_name("word", Some(w.clone()))?;
                                this.set_name("baseword", Some(w))?;
                                let syll_val: Value = if t.unit == Unit::Char {
                                    unit.get("syll")?
                                } else {
                                    Value::Table(unit.clone())
                                };
                                this.set_name("syll", Some(syll_val.clone()))?;
                                this.set_name("basesyll", Some(syll_val))?;
                                if t.unit == Unit::Char {
                                    this.set_name("char", Some(Value::Table(unit.clone())))?;
                                    this.set_name("basechar", Some(Value::Table(unit.clone())))?;
                                }
                            }
                            syl_variables(&mut v, line, &unit, this.mode)?;
                            let s = this.run_text(
                                &t.text,
                                Some(&v),
                                t.text_where.as_ref(),
                                Some(&t.text_parts),
                            )?;
                            append_piece(&newline, &mut buffer, s)?;
                            if t.addtext {
                                let piece = field_concatenated(
                                    &unit,
                                    if t.keeptags { "text" } else { "text_stripped" },
                                )?;
                                append_piece(&newline, &mut buffer, piece)?;
                            }
                        }
                    }
                } else if !kara_ok || t.addtext {
                    let piece = field_concatenated(
                        line,
                        if t.keeptags { "text" } else { "text_stripped" },
                    )?;
                    append_piece(&newline, &mut buffer, piece)?;
                }
                if kara_ok {
                    newline.set("text", buffer)?;
                }
                newline.set("effect", "fx")?;
                if this.within_maxloop()? {
                    this.emit(&newline)?;
                    generated += 1;
                }
                Ok(())
            })?;
            self.spend(t, since, generated);
        }

        let furi_t = self.templates.furi.clone();
        let furichar_t = self.templates.furichar.clone();
        let word_t = self.templates.word.clone();
        let syl_t = self.templates.syl.clone();
        let chr_t = self.templates.chr.clone();

        let set_word_of = |this: &mut Self, unit: &Table| -> Result<()> {
            let w: Value = unit.get("word")?;
            this.set_name("word", Some(w.clone()))?;
            this.set_name("baseword", Some(w))?;
            Ok(())
        };
        let set_char_of = |this: &mut Self, unit: &Table| -> Result<()> {
            set_word_of(this, unit)?;
            let s: Value = unit.get("syll")?;
            this.set_name("syll", Some(s.clone()))?;
            this.set_name("basesyll", Some(s))?;
            this.set_name("char", Some(Value::Table(unit.clone())))?;
            this.set_name("basechar", Some(Value::Table(unit.clone())))?;
            Ok(())
        };
        let set_word_self = |this: &mut Self, unit: &Table| -> Result<()> {
            this.set_name("word", Some(Value::Table(unit.clone())))?;
            this.set_name("baseword", Some(Value::Table(unit.clone())))?;
            Ok(())
        };
        let set_syl_karaok = |this: &mut Self, unit: &Table| -> Result<()> {
            set_word_of(this, unit)?;
            this.set_name("syll", Some(Value::Table(unit.clone())))?;
            this.set_name("basesyll", Some(Value::Table(unit.clone())))?;
            Ok(())
        };

        type NoNames = fn(&mut Run<'_>, &Table) -> Result<()>;
        if kara_ok {
            if self.apply_units(line, "furi", &furi_t, &mut v, 1, None::<NoNames>)? {
                applied = true;
            }
            if self.apply_units(line, "fchars", &furichar_t, &mut v, 1, None::<NoNames>)? {
                applied = true;
            }
            if self.apply_units(line, "words", &word_t, &mut v, 1, Some(set_word_self))? {
                applied = true;
            }
            if self.apply_units(line, "kara", &syl_t, &mut v, 1, Some(set_syl_karaok))? {
                applied = true;
            }
            if self.apply_units(line, "chars", &chr_t, &mut v, 1, Some(set_char_of))? {
                applied = true;
            }
        } else {
            if self.apply_units(line, "kara", &syl_t, &mut v, 0, None::<NoNames>)? {
                applied = true;
            }
            if self.apply_units(line, "furi", &furi_t, &mut v, 1, None::<NoNames>)? {
                applied = true;
            }
            if self.apply_units(line, "fchars", &furichar_t, &mut v, 1, None::<NoNames>)? {
                applied = true;
            }
            if self.apply_units(line, "words", &word_t, &mut v, 1, Some(set_word_self))? {
                applied = true;
            }
            if self.apply_units(line, "chars", &chr_t, &mut v, 1, Some(set_char_of))? {
                applied = true;
            }
        }
        Ok(applied)
    }

    fn apply_templates(
        &mut self,
        sources: Option<&[i32]>,
        chosen: Option<&BTreeSet<i32>>,
    ) -> Result<()> {
        let _guard = ExecutionGuard::install(
            self.lua,
            self.shared,
            self.timeout,
            Arc::clone(&self.timed_out),
            Arc::clone(&self.cancelled),
        );
        let result = self
            .apply_templates_inner(sources, chosen)
            .and_then(|()| self.check_aborted());
        result.map_err(|err| {
            if self.timed_out.load(Ordering::Relaxed) || is_slow_error(&err) {
                let limit = self.timeout.unwrap_or(DEFAULT_LUA_TIMEOUT);
                Error::runtime(format!(
                    "Lua template execution timed out after {}",
                    format_timeout_seconds(limit)
                ))
            } else {
                err
            }
        })
    }

    fn apply_templates_inner(
        &mut self,
        sources: Option<&[i32]>,
        chosen: Option<&BTreeSet<i32>>,
    ) -> Result<()> {
        self.make_tenv()?;
        self.random = SeededRandom::new(self.lua, self.shared)?;
        if self.random.is_some() {
            limit_memory(MAX_MEMORY);
        }
        self.layout = Some(staged_layout(self.shared, self.head.video));
        let once = self.templates.once.clone();
        for t in &once {
            self.seed_random(t)?;
            let since = Instant::now();
            self.run_code(t)?;
            self.spend(t, since, 0);
        }
        let tenv = self.tenv.as_ref().expect("tenv created").clone();
        let furi_flag: Value = tenv.get("furigana_styles")?;
        self.furigana_off =
            matches!(furi_flag, Value::Boolean(false)) && !self.head.furigana_added.is_empty();
        if self.furigana_off {
            if let Some(ref styles) = self.styles {
                drop_added_furigana(styles, &self.head)?;
            }
            if let Some(ref mut layout) = self.layout {
                layout.without_added_styles();
            }
        }
        let li_shift = if self.furigana_off {
            self.head.furigana_added.len() as i32
        } else {
            0
        };
        let n = sources.map_or_else(|| self.size(), |s| s.len() as i32);
        let styles = self.styles.as_ref().expect("styles collected").clone();
        for k in 1..=n {
            progress_set(self.lua, f64::from(k - 1) / f64::from(n) * 100.0)?;
            let i = sources.map_or(k, |s| s[(k - 1) as usize]);
            if !self.is_karaoke_at(i) {
                continue;
            }
            self.current_source = i;
            let number = self.number_at(i);
            if let Some(ref mut random) = self.random {
                random.start_line(number);
            }
            self.quiet = chosen.is_some_and(|c| !c.contains(&i));
            let l = subs_get_line(&self.subs, i64::from(i))?;
            l.set("i", f64::from(i))?;
            l.set("comment", false)?;
            let since = Instant::now();
            let dialogue = self
                .dialogue_at(i)
                .ok_or_else(|| Error::runtime("karaoke line missing"))?;
            let mut unmeasured = Vec::new();
            let layout_line = lay_line(
                self.shared,
                self.layout.as_ref().expect("layout created"),
                &dialogue,
                f64::from(i - li_shift),
                &mut unmeasured,
            )?;
            push_karaskel_line(self.lua, &styles, &l, &layout_line)?;
            if self.needs_units() {
                let graph_val: Value = tenv.get("graphemes")?;
                let split = if matches!(graph_val, Value::Boolean(false)) {
                    CharSplit::CodePoints
                } else {
                    CharSplit::Graphemes
                };
                let mut measurer = HelperLayoutMeasurer::new(self.shared);
                let units = self.layout.as_ref().expect("layout created").kara_ok_units(
                    &layout_line,
                    split,
                    &mut measurer,
                    &mut unmeasured,
                );
                measurer.check_failure()?;
                self.push_units(&l, &units)?;
            }
            for failure in unmeasured {
                self.problem(2, None, None, format!("{failure}; it counts as 0 wide.\n"))?;
            }
            if let Some(ref mut stats) = self.stats
                && !self.quiet
            {
                stats.prepare += since.elapsed().as_secs_f64();
                stats.lines += 1;
            }
            if self.apply_line(&l)? {
                l.set("comment", true)?;
                l.set("effect", "karaoke")?;
                if chosen.is_none_or(|c| c.contains(&i)) {
                    subs_set_line(&self.subs, i64::from(i), l)?;
                }
            }
        }
        Ok(())
    }

    fn delete_added_furigana(&mut self) -> Result<()> {
        if !self.furigana_off {
            return Ok(());
        }
        let k = self.head.furigana_added.len() as i64;
        let delete = subs_method(&self.subs, "delete")?;
        let mut args = MultiValue::with_capacity(k as usize);
        for j in 0..k {
            args.push_back(Value::Integer(self.head.first_style + j));
        }
        delete.call::<()>(args)?;
        let threshold = (self.head.first_style + k) as i32;
        let k32 = k as i32;
        let moved: BTreeSet<i32> = self
            .problem_lines
            .iter()
            .map(|&index| {
                if index >= threshold {
                    index - k32
                } else {
                    index
                }
            })
            .collect();
        self.problem_lines = moved;
        Ok(())
    }

    fn report_run<F>(&self, mode: &str, generated: i32, number_of: F) -> Result<()>
    where
        F: Fn(&Where) -> i32,
    {
        let Some(ref stats) = self.stats else {
            return Ok(());
        };
        let mut list: Vec<&TemplateRef> = Vec::new();
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        for klass in [
            &self.templates.once,
            &self.templates.line,
            &self.templates.syl,
            &self.templates.furi,
            &self.templates.word,
            &self.templates.chr,
            &self.templates.furichar,
        ] {
            for t in klass {
                let ptr = Rc::as_ptr(t) as usize;
                if t.where_at.is_some() && seen.insert(ptr) {
                    list.push(t);
                }
            }
        }
        list.sort_by_key(|t| t.where_at.as_ref().map_or(0, |w| w.index));

        let mut entries = String::new();
        for t in list {
            let w = t.where_at.as_ref().expect("filtered above");
            let s = self
                .spent
                .get(&(Rc::as_ptr(t) as usize))
                .copied()
                .unwrap_or_default();
            if !entries.is_empty() {
                entries.push(',');
            }
            let _ = write!(
                entries,
                "{{\"line\":{},\"effect\":{},\"style\":{},\"seconds\":{},\"generated\":{}}}",
                number_of(w),
                json_string(&w.effect),
                json_string(&w.style),
                json_number(s.seconds),
                s.generated
            );
        }

        let mut issues = String::new();
        for p in &stats.issues {
            let message = p.message.trim_end_matches('\n');
            if !issues.is_empty() {
                issues.push(',');
            }
            let kind = if p.where_at.kind == "code" {
                "code"
            } else {
                "template"
            };
            let _ = write!(
                issues,
                "{{\"line\":{},\"kind\":{},\"message\":{},\"start\":{},\"length\":{}}}",
                number_of(&p.where_at),
                json_string(kind),
                json_string(message),
                p.at.map_or(0, |a| a.start),
                p.at.map_or(0, |a| a.length)
            );
        }

        let text = format!(
            "{{\"report\":\"karaoke-templater\",\"version\":1,\"mode\":{},\"seconds\":{},\"prepare_seconds\":{},\"karaoke_lines\":{},\"generated\":{},\"problems\":{},\"templates\":[{}],\"issues\":[{}]}}",
            json_string(mode),
            json_number(stats.started.elapsed().as_secs_f64()),
            json_number(stats.prepare),
            stats.lines,
            generated,
            stats.problems,
            entries,
            issues
        );
        self.shared.subs.hikari_report(text)?;
        Ok(())
    }

    fn problem_selection(&self) -> Result<MultiValue> {
        if self.problem_lines.is_empty() {
            return Ok(MultiValue::new());
        }
        let tbl = self
            .lua
            .create_table_with_capacity(self.problem_lines.len(), 0)?;
        for (idx, &line_i) in self.problem_lines.iter().enumerate() {
            tbl.raw_set((idx + 1) as i64, i64::from(line_i))?;
        }
        let first = *self.problem_lines.iter().next().unwrap();
        let mut mv = MultiValue::with_capacity(2);
        mv.push_back(Value::Table(tbl));
        mv.push_back(Value::Integer(i64::from(first)));
        Ok(mv)
    }

    fn whole_run(&mut self) -> Result<MultiValue> {
        self.timeout = self.take_timeout();
        self.collect_head()?;
        self.parse(false)?;
        progress_task(self.lua, "Applying templates...")?;
        self.apply_templates(None, None)?;
        let mut generated = 0;
        let sz = self.size();
        for i in 1..=sz {
            if self.is_generated_at(i) {
                generated += 1;
            }
        }
        self.report_run("all", generated, |w| w.number)?;
        self.delete_added_furigana()?;
        self.problem_selection()
    }

    fn selected_run(&mut self, selection: &Table) -> Result<MultiValue> {
        let count = self.size();
        self.timeout = self.take_timeout();
        self.collect_head()?;
        let shift = self.size() - count;
        self.deferred = Some(Vec::new());
        self.parse(true)?;

        let mut generated_from: BTreeMap<i32, i32> = BTreeMap::new();
        let sources_tbl = self.shared.subs.hikari_sources(self.lua)?;
        for pair in sources_tbl.pairs::<i64, i64>() {
            let (k, v) = pair?;
            generated_from.insert(k as i32, v as i32);
        }

        let mut chosen: BTreeSet<i32> = BTreeSet::new();
        let sel_len = selection.raw_len();
        for k in 1..=sel_len {
            let raw_i = selection.raw_get::<i64>(k as i64).unwrap_or(0) as i32;
            let i = raw_i + shift;
            if self.is_karaoke_at(i) {
                chosen.insert(i);
            } else if self.is_generated_at(i)
                && let Some(&src) = generated_from.get(&i)
                && self.is_karaoke_at(src)
            {
                chosen.insert(src);
            }
        }
        let sources: Vec<i32> = chosen.iter().copied().collect();
        let refuse = |msg: &str| -> Result<MultiValue> {
            let translated = gettext(self.lua, msg)?;
            debug_out(self.lua, 2, &format!("{translated}\n"))?;
            Err(cancel_error())
        };
        if sources.is_empty() {
            return refuse(
                "Select karaoke lines, or lines generated from them, to apply the template to.",
            );
        }

        let mut unknown = Vec::new();
        let sz = self.size();
        for i in 1..=sz {
            if self.is_generated_at(i) && !generated_from.contains_key(&i) {
                unknown.push(i);
            }
        }
        progress_task(self.lua, "Applying templates...")?;

        let last = if !unknown.is_empty() {
            sz
        } else {
            *sources.last().unwrap()
        };
        let mut order = Vec::new();
        for i in 1..=last {
            if self.is_karaoke_at(i) {
                order.push(i);
            }
        }
        self.collecting = true;
        self.apply_templates(Some(&order), Some(&chosen))?;
        self.collecting = false;
        self.quiet = false;

        let mut old: Vec<i32> = Vec::new();
        let mut known: BTreeSet<i32> = BTreeSet::new();
        for i in 1..=sz {
            if let Some(&src) = generated_from.get(&i)
                && self.is_generated_at(i)
            {
                known.insert(src);
                if chosen.contains(&src) {
                    old.push(i);
                }
            }
        }
        let mut first_unknown: Option<i32> = None;
        let mut found = true;
        if !unknown.is_empty() {
            struct Pool {
                at: Vec<i32>,
                next: usize,
            }
            let mut pool: BTreeMap<String, Pool> = BTreeMap::new();
            let mut taken: BTreeSet<i32> = BTreeSet::new();
            for &i in &unknown {
                if let Some(d) = self.dialogue_at(i) {
                    pool.entry(line_key(&d))
                        .or_insert_with(|| Pool {
                            at: Vec::new(),
                            next: 0,
                        })
                        .at
                        .push(i);
                }
            }
            let others: Vec<i32> = self
                .collected
                .keys()
                .copied()
                .filter(|s| !chosen.contains(s) && !known.contains(s))
                .collect();
            struct Span {
                from: i32,
                to: i32,
            }
            let mut spans: BTreeMap<i32, Span> = BTreeMap::new();
            for &source in &others {
                if let Some(keys) = self.collected.get(&source) {
                    for reg in keys {
                        let val: Value = self.lua.registry_value(reg)?;
                        let k = match lua_to_line(&val)? {
                            Some(Entry::Dialogue(d)) => line_key(&d),
                            _ => String::new(),
                        };
                        let Some(p) = pool.get_mut(&k) else {
                            found = false;
                            break;
                        };
                        if p.next >= p.at.len() {
                            found = false;
                            break;
                        }
                        let at = p.at[p.next];
                        p.next += 1;
                        taken.insert(at);
                        spans
                            .entry(source)
                            .and_modify(|sp| {
                                sp.from = sp.from.min(at);
                                sp.to = sp.to.max(at);
                            })
                            .or_insert(Span { from: at, to: at });
                    }
                }
                if !found {
                    break;
                }
            }
            if found {
                let mut ordered = true;
                let mut last_to = 0;
                for &source in &others {
                    if let Some(sp) = spans.get(&source) {
                        ordered = ordered && sp.from > last_to;
                        last_to = sp.to;
                    }
                }
                struct Owner {
                    styles: BTreeSet<String>,
                    after: f64,
                    before: f64,
                }
                let mut owners = Vec::new();
                for &source in &sources {
                    let mut owner = Owner {
                        styles: BTreeSet::new(),
                        after: 0.0,
                        before: f64::INFINITY,
                    };
                    if let Some(keys) = self.collected.get(&source) {
                        for reg in keys {
                            let tbl: Table = self.lua.registry_value(reg)?;
                            owner.styles.insert(field_string(&tbl, "style")?);
                        }
                    }
                    if ordered {
                        for &other in &others {
                            if let Some(sp) = spans.get(&other) {
                                if other < source {
                                    owner.after = owner.after.max(f64::from(sp.to));
                                } else if other > source {
                                    owner.before = owner.before.min(f64::from(sp.from));
                                }
                            }
                        }
                    }
                    owners.push(owner);
                }
                for &i in &unknown {
                    if taken.contains(&i) {
                        continue;
                    }
                    let style = self.dialogue_at(i).map(|d| d.style).unwrap_or_default();
                    let owned = owners.iter().any(|o| {
                        o.styles.contains(&style)
                            && f64::from(i) > o.after
                            && f64::from(i) < o.before
                    });
                    if !owned {
                        found = false;
                        break;
                    }
                    old.push(i);
                    first_unknown = Some(first_unknown.map_or(i, |prev| prev.min(i)));
                }
                old.sort_unstable();
            }
        }
        if !found {
            return refuse(
                "Cannot tell which generated lines came from the selected lines: the other karaoke lines' generated lines are not what the template gives them now (the template or those lines changed, or the template uses random values). Apply the template to the whole file once; after that, selected lines can be applied to on their own.",
            );
        }

        let mut first_of: BTreeMap<i32, i32> = BTreeMap::new();
        for &i in &old {
            if let Some(&src) = generated_from.get(&i) {
                first_of.entry(src).or_insert(i);
            }
        }
        struct EntryItem {
            tbl: Table,
            source: i32,
        }
        let mut at: BTreeMap<i32, Vec<EntryItem>> = BTreeMap::new();
        let mut anchors: Vec<i32> = Vec::new();
        let mut appended: Vec<EntryItem> = Vec::new();
        for &source in &sources {
            let anchor = first_of.get(&source).copied().or(first_unknown);
            let mut items = Vec::new();
            if let Some(keys) = self.collected.get(&source) {
                for reg in keys {
                    items.push(EntryItem {
                        tbl: self.lua.registry_value(reg)?,
                        source,
                    });
                }
            }
            if let Some(anc) = anchor {
                if !at.contains_key(&anc) {
                    anchors.push(anc);
                }
                at.entry(anc).or_default().extend(items);
            } else {
                appended.extend(items);
            }
        }
        anchors.sort_unstable();
        let mut inserted_below: BTreeMap<i32, i32> = BTreeMap::new();
        let mut total = 0i32;
        for &anchor in &anchors {
            inserted_below.insert(anchor, total);
            total += at[&anchor].len() as i32;
        }
        let now = |i: i32| -> i32 {
            let k = count_below(&anchors, i);
            let before = if k > 0 {
                let prev = anchors[(k - 1) as usize];
                inserted_below[&prev] + at[&prev].len() as i32
            } else {
                0
            };
            i - count_below(&old, i) + before
        };

        let deleterange = subs_method(&self.subs, "deleterange")?;
        let insert = subs_method(&self.subs, "insert")?;
        let append = subs_method(&self.subs, "append")?;

        let mut hi: Option<i32> = None;
        for k in (0..old.len()).rev() {
            let i = old[k];
            if hi.is_none() {
                hi = Some(i);
            }
            if at.contains_key(&i) || k == 0 || old[k - 1] != i - 1 {
                deleterange.call::<()>((i64::from(i), i64::from(hi.unwrap())))?;
                if let Some(list) = at.get(&i) {
                    let mut from = 0;
                    while from < list.len() {
                        let end = (from + 200).min(list.len());
                        let mut args = MultiValue::with_capacity(end - from + 1);
                        args.push_back(Value::Integer(i64::from(i) + from as i64));
                        for item in &list[from..end] {
                            args.push_back(Value::Table(item.tbl.clone()));
                        }
                        insert.call::<()>(args)?;
                        from = end;
                    }
                }
                hi = None;
            }
        }
        for e in &appended {
            append.call::<()>(e.tbl.clone())?;
        }
        for &anchor in &anchors {
            let first = anchor - count_below(&old, anchor) + inserted_below[&anchor];
            let list = &at[&anchor];
            for (j, item) in list.iter().enumerate() {
                let _ = self
                    .shared
                    .subs
                    .hikari_set_source(i64::from(first) + j as i64, i64::from(now(item.source)));
            }
        }
        let final_size = self.size();
        for (j, item) in appended.iter().enumerate() {
            let line_i = final_size - appended.len() as i32 + j as i32 + 1;
            let _ = self
                .shared
                .subs
                .hikari_set_source(i64::from(line_i), i64::from(now(item.source)));
        }

        let problems = self.deferred.take().unwrap_or_default();
        for p in problems {
            let num = p
                .where_at
                .as_ref()
                .map_or(0, |w| now(w.index) - (w.index - w.number));
            self.report(p.level, p.where_at.as_ref(), p.message, num)?;
        }
        let moved: BTreeSet<i32> = self.problem_lines.iter().map(|&idx| now(idx)).collect();
        self.problem_lines = moved;

        let mut generated = 0i32;
        for &source in &sources {
            if let Some(list) = self.collected.get(&source) {
                generated += list.len() as i32;
            }
        }
        self.report_run("selected", generated, |w| {
            now(w.index) - (w.index - w.number)
        })?;
        self.delete_added_furigana()?;
        set_undo_point(self.lua)?;
        self.problem_selection()
    }
}

fn can_template(shared: &SharedState) -> bool {
    let staged = shared.subs.staged.borrow();
    let runs_code_alone = !staged.lists.random_seeds.is_empty();
    (0..staged.dialogue_len()).any(|i| {
        let kind = lower(headtail(&staged.dialogue(i).effect).0);
        kind == "template" || (runs_code_alone && kind == "code")
    })
}

pub(crate) fn load(lua: &Lua, shared: &SharedState) -> Result<()> {
    let include: Function = lua.globals().get("include")?;
    include.call::<()>("karaskel.lua")?;
    lua.globals()
        .set("script_name", gettext(lua, "Karaoke Templater")?)?;
    lua.globals().set(
        "script_description",
        gettext(
            lua,
            "Macro to apply karaoke effects using the template language",
        )?,
    )?;
    lua.globals().set("script_author", "Niels Martin Hansen")?;
    lua.globals().set("script_version", "2.1.7")?;

    let shared_all = shared.clone();
    let apply_all = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<MultiValue> {
        let subs = args.front().cloned().unwrap_or(Value::Nil);
        let selection = Run::new(lua, &shared_all, subs).whole_run()?;
        set_undo_point(lua)?;
        Ok(selection)
    })?;

    let shared_export = shared.clone();
    let apply_on_export = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<()> {
        let subs = args.front().cloned().unwrap_or(Value::Nil);
        Run::new(lua, &shared_export, subs).whole_run()?;
        Ok(())
    })?;

    let shared_val_all = shared.clone();
    let validate_all = wrap_plain_fn(lua, move |_, _: MultiValue| -> Result<bool> {
        Ok(can_template(&shared_val_all))
    })?;

    let shared_sel = shared.clone();
    let apply_selected = wrap_plain_fn(lua, move |lua, args: MultiValue| -> Result<MultiValue> {
        let subs = args.front().cloned().unwrap_or(Value::Nil);
        let Some(Value::Table(sel)) = args.get(1).cloned() else {
            return Err(Error::runtime("selection table expected"));
        };
        let mut run = Run::new(lua, &shared_sel, subs);
        run.selected_run(&sel)
    })?;

    let shared_val_sel = shared.clone();
    let validate_selected = wrap_plain_fn(lua, move |_, args: MultiValue| -> Result<bool> {
        if !can_template(&shared_val_sel) {
            return Ok(false);
        }
        let Some(Value::Table(sel)) = args.get(1) else {
            return Ok(false);
        };
        let staged = shared_val_sel.subs.staged.borrow();
        let first = (staged.lists.info.len() + staged.lists.styles.len()) as i64 + 1;
        let n = sel.raw_len();
        for k in 1..=n {
            let raw = sel.raw_get::<i64>(k as i64).unwrap_or(0);
            let i = raw - first;
            if i < 0 || i >= staged.dialogue_len() as i64 {
                continue;
            }
            let l = staged.dialogue(i as usize);
            if is_karaoke(l) || is_generated(l) {
                return Ok(true);
            }
        }
        Ok(false)
    })?;

    shared.register_builtin_macro(
        lua,
        gettext(lua, "Apply karaoke template")?,
        gettext(lua, "Applies karaoke effects from templates")?,
        apply_all,
        Some(validate_all),
    )?;
    shared.register_builtin_macro(
        lua,
        gettext(lua, "Apply karaoke template to selected lines")?,
        gettext(
            lua,
            "Applies karaoke effects from templates to the selected lines only, replacing their earlier generated lines",
        )?,
        apply_selected,
        Some(validate_selected),
    )?;
    // MUST KILL: the name stays English so Export as and Export Filters lines find it in every language.
    shared.register_builtin_filter(
        lua,
        "Karaoke template".to_owned(),
        gettext(
            lua,
            "Apply karaoke effect templates to the subtitles.\n\nSee the help file for information on how to use this.",
        )?,
        2000,
        apply_on_export,
    )?;
    Ok(())
}
