use hikari_automation::karaoke_templates::number_text;
use hikari_lua_protocol::{DialogControl, DialogRequest, DialogValue};
use hikari_luajit::mlua::{Error, Lua, Result, Table, Value};

#[derive(Clone, Copy, Default)]
pub(crate) struct AssColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

fn parse_radix(text: &str, radix: u32) -> Option<i64> {
    if text.is_empty() {
        return None;
    }
    i64::from_str_radix(text, radix).ok()
}

fn sub_string(s: &str, from: usize, to: usize) -> &str {
    if from >= s.len() {
        return "";
    }
    let end = (to + 1).min(s.len());
    s.get(from..end).unwrap_or("")
}

// MUST KILL: a lowercase "&h" is not stripped and a malformed component stays 0
pub(crate) fn ass_color(raw: &str) -> AssColor {
    let mut c = AssColor::default();
    if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
        let v = parse_radix(raw, 10).unwrap_or(0);
        c.r = (v & 0xff) as u8;
        c.g = ((v >> 8) & 0xff) as u8;
        c.b = ((v >> 16) & 0xff) as u8;
        c.a = ((v >> 24) & 0xff) as u8;
        return c;
    }
    let html = raw.starts_with('#');
    let mut color: String = raw
        .chars()
        .filter(|&ch| ch != '&' && ch != 'H' && ch != '#')
        .collect();
    if color.len() > 7 {
        if let Some(a) = parse_radix(sub_string(&color, 0, 1), 16) {
            c.a = (a & 0xff) as u8;
        }
        color = color.get(2..).unwrap_or("").to_owned();
    }
    let mut r = sub_string(&color, 4, 5);
    let g = sub_string(&color, 2, 3);
    let mut b = sub_string(&color, 0, 1);
    if html {
        std::mem::swap(&mut r, &mut b);
    }
    if let Some(v) = parse_radix(r, 16) {
        c.r = (v & 0xff) as u8;
    }
    if let Some(v) = parse_radix(g, 16) {
        c.g = (v & 0xff) as u8;
    }
    if let Some(v) = parse_radix(b, 16) {
        c.b = (v & 0xff) as u8;
    }
    c
}

pub(crate) fn hex_of(c: AssColor, alpha: bool) -> String {
    if alpha && c.a != 0 {
        format!("#{:02X}{:02X}{:02X}{:02X}", c.a, c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    }
}

pub(crate) fn ass_of(value: &str) -> String {
    let c = ass_color(value);
    format!("&H{:02X}{:02X}{:02X}{:02X}&", c.a, c.b, c.g, c.r)
}

pub(crate) fn is_button_id(id: &str) -> bool {
    matches!(
        id,
        "ok" | "yes" | "save" | "apply" | "close" | "no" | "cancel" | "help" | "context_help"
    )
}

pub(crate) fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.to_string_lossy()),
        Value::Integer(i) => Some(format_lua_number(*i as f64)),
        Value::Number(n) => Some(format_lua_number(*n)),
        _ => None,
    }
}

pub(crate) fn format_lua_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e14 {
        format!("{v:.0}")
    } else {
        number_text(v)
    }
}

pub(crate) fn value_as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => Some(*n),
        Value::Integer(i) => Some(*i as f64),
        Value::String(s) => s.to_str().ok()?.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn field_string(tbl: &Table, name: &str, def: String) -> String {
    tbl.get::<Value>(name)
        .ok()
        .and_then(|v| value_as_string(&v))
        .unwrap_or(def)
}

fn field_int(tbl: &Table, name: &str, def: i32) -> i32 {
    tbl.get::<Value>(name)
        .ok()
        .and_then(|v| value_as_number(&v))
        .map(|n| n as i32)
        .unwrap_or(def)
}

fn field_number(tbl: &Table, name: &str, def: f64) -> f64 {
    tbl.get::<Value>(name)
        .ok()
        .and_then(|v| value_as_number(&v))
        .unwrap_or(def)
}

fn field_bool(tbl: &Table, name: &str, def: bool) -> bool {
    match tbl.get::<Value>(name).ok() {
        Some(Value::Boolean(b)) => b,
        _ => def,
    }
}

fn decode_control(value: Value) -> Result<DialogControl> {
    let Value::Table(tbl) = value else {
        return Err(Error::runtime("bad control table entry"));
    };
    let kind = field_string(&tbl, "class", String::new()).to_ascii_lowercase();
    if !matches!(
        kind.as_str(),
        "label"
            | "edit"
            | "intedit"
            | "floatedit"
            | "textbox"
            | "dropdown"
            | "checkbox"
            | "color"
            | "coloralpha"
            | "alpha"
    ) {
        return Err(Error::runtime("bad control table entry"));
    }
    let mut c = DialogControl {
        kind: kind.clone(),
        name: field_string(&tbl, "name", String::new()),
        hint: field_string(&tbl, "hint", String::new()),
        x: field_int(&tbl, "x", 0),
        y: field_int(&tbl, "y", 0),
        width: field_int(&tbl, "width", 1),
        height: field_int(&tbl, "height", 1),
        ..DialogControl::default()
    };
    if kind == "label" || kind == "checkbox" {
        c.label = field_string(&tbl, "label", String::new());
    }
    if matches!(kind.as_str(), "edit" | "textbox" | "alpha") {
        let val = field_string(&tbl, "value", String::new());
        c.text = field_string(&tbl, "text", val);
    } else if kind == "dropdown" {
        c.text = field_string(&tbl, "value", String::new());
    } else if kind == "color" || kind == "coloralpha" {
        c.text = hex_of(
            ass_color(&field_string(&tbl, "value", String::new())),
            kind == "coloralpha",
        );
    }
    if kind == "intedit" {
        c.int_value = field_int(&tbl, "value", 0);
        c.int_min = field_int(&tbl, "min", i32::MIN);
        c.int_max = field_int(&tbl, "max", i32::MAX);
        if c.int_min >= c.int_max {
            c.int_min = i32::MIN;
            c.int_max = i32::MAX;
        }
        c.int_value = c.int_value.clamp(c.int_min, c.int_max);
    } else if kind == "floatedit" {
        c.number = field_number(&tbl, "value", 0.0);
        c.number_min = field_number(&tbl, "min", -f64::MAX);
        c.number_max = field_number(&tbl, "max", f64::MAX);
        c.step = field_number(&tbl, "step", 0.0);
        if c.number_min.is_nan() || c.number_max.is_nan() || c.number_min >= c.number_max {
            c.number_min = -f64::MAX;
            c.number_max = f64::MAX;
        }
        c.number = c.number.clamp(c.number_min, c.number_max);
    } else if kind == "checkbox" {
        c.checked = field_bool(&tbl, "value", false);
    } else if kind == "dropdown"
        && let Ok(Value::Table(items)) = tbl.get::<Value>("items")
    {
        for pair in items.pairs::<Value, Value>() {
            if let Ok((_, v)) = pair
                && let Some(s) = value_as_string(&v)
            {
                c.items.push(s);
            }
        }
    }
    Ok(c)
}

pub(crate) fn dialog_of(value: Value) -> Result<DialogRequest> {
    let Value::Table(tbl) = value else {
        return Err(Error::runtime(
            "Cannot create config dialog from something non-table",
        ));
    };
    let mut request = DialogRequest::default();
    for pair in tbl.pairs::<Value, Value>() {
        let (_, entry) = pair?;
        request.controls.push(decode_control(entry)?);
    }
    Ok(request)
}

pub(crate) fn push_dialog_values(
    lua: &Lua,
    request: &DialogRequest,
    mut values: Vec<DialogValue>,
) -> Result<Table> {
    let out = lua.create_table_with_capacity(0, request.controls.len())?;
    for (i, control) in request.controls.iter().enumerate() {
        let val = values
            .get_mut(i)
            .map(|slot| std::mem::replace(slot, DialogValue::None))
            .unwrap_or(DialogValue::None);
        let lua_val = match val {
            DialogValue::Text(s) => {
                let text = if control.kind == "color" || control.kind == "coloralpha" {
                    hex_of(ass_color(&s), control.kind == "coloralpha")
                } else {
                    s
                };
                Value::String(lua.create_string(text.as_bytes())?)
            }
            DialogValue::Integer(n) => Value::Integer(i64::from(n)),
            DialogValue::Number(n) => Value::Number(n),
            DialogValue::Boolean(b) => Value::Boolean(b),
            DialogValue::None => Value::Nil,
        };
        out.set(control.name.as_str(), lua_val)?;
    }
    Ok(out)
}
