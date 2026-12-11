use hikari_lua_protocol::{
    NodeCall, NodeColour, NodePoint, NodePortSpec, NodePortType, NodeRows, NodeTags, NodeValue,
    encode_node_rows,
};
use hikari_luajit::mlua::{Function, Lua, Result, Table, Value};

fn clamp_channel(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}

fn colour_text(colour: NodeColour) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        clamp_channel(colour.r),
        clamp_channel(colour.g),
        clamp_channel(colour.b)
    )
}

fn hex_byte(bytes: &[u8]) -> Option<i32> {
    let hi = (bytes[0] as char).to_digit(16)?;
    let lo = (bytes[1] as char).to_digit(16)?;
    Some((hi * 16 + lo) as i32)
}

fn colour_of(text: &str) -> Option<NodeColour> {
    let bytes = text.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return None;
    }
    Some(NodeColour {
        r: hex_byte(&bytes[1..3])?,
        g: hex_byte(&bytes[3..5])?,
        b: hex_byte(&bytes[5..7])?,
    })
}

fn push_value(lua: &Lua, value: &NodeValue) -> Result<Value> {
    match value {
        NodeValue::Number(v) => Ok(Value::Number(*v)),
        NodeValue::Bool(v) => Ok(Value::Boolean(*v)),
        NodeValue::Text(v) => Ok(Value::String(lua.create_string(v.as_bytes())?)),
        NodeValue::Tags(v) => Ok(Value::String(lua.create_string(v.text.as_bytes())?)),
        NodeValue::Colour(c) => Ok(Value::String(
            lua.create_string(colour_text(*c).as_bytes())?,
        )),
        NodeValue::Point(p) => {
            let tbl = lua.create_table_with_capacity(0, 2)?;
            tbl.set("x", p.x)?;
            tbl.set("y", p.y)?;
            Ok(Value::Table(tbl))
        }
        NodeValue::Drawing(_) => Ok(Value::Nil),
    }
}

fn value_of(value: Value, port: &NodePortSpec) -> std::result::Result<NodeValue, String> {
    let what = format!("output \"{}\"", port.name);
    if matches!(value, Value::Nil) {
        return Err(format!("did not set its {what}"));
    }
    let wrong = || {
        format!(
            "{what} is a {}, not a {}",
            value.type_name(),
            port.port_type.name()
        )
    };
    match port.port_type {
        NodePortType::Text | NodePortType::Tags => {
            let text = match value {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(i) => i.to_string(),
                Value::Number(n) => n.to_string(),
                _ => return Err(wrong()),
            };
            if port.port_type == NodePortType::Tags {
                Ok(NodeValue::Tags(NodeTags { text }))
            } else {
                Ok(NodeValue::Text(text))
            }
        }
        NodePortType::Bool => match value {
            Value::Boolean(b) => Ok(NodeValue::Bool(b)),
            _ => Err(wrong()),
        },
        NodePortType::Colour => {
            let text = match value {
                Value::String(s) => s.to_string_lossy(),
                _ => return Err(format!("{what} is not a colour written #RRGGBB")),
            };
            let Some(c) = colour_of(&text) else {
                return Err(format!("{what} is not a colour written #RRGGBB"));
            };
            Ok(NodeValue::Colour(c))
        }
        NodePortType::Point => {
            let Value::Table(tbl) = value else {
                return Err(wrong());
            };
            let x = tbl.get::<Value>("x").unwrap_or(Value::Nil);
            let y = tbl.get::<Value>("y").unwrap_or(Value::Nil);
            let (Some(x), Some(y)) = (as_number(&x), as_number(&y)) else {
                return Err(format!("{what} is not a point {{x = …, y = …}}"));
            };
            Ok(NodeValue::Point(NodePoint { x, y }))
        }
        _ => {
            let Some(n) = as_number(&value) else {
                return Err(wrong());
            };
            Ok(NodeValue::Number(n))
        }
    }
}

fn as_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => Some(*n),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn copy_lib(lua: &Lua, src: &Table, name: &str, omit: &[&str]) -> Result<Table> {
    let lib: Table = src.get(name)?;
    let copy = lua.create_table_with_capacity(0, 32)?;
    for pair in lib.pairs::<Value, Value>() {
        let (k, v) = pair?;
        if let Value::String(ks) = &k
            && omit.contains(&ks.to_string_lossy().as_str())
        {
            continue;
        }
        copy.set(k, v)?;
    }
    Ok(copy)
}

fn make_row_env(lua: &Lua) -> Result<Table> {
    let globals = lua.globals();
    let env = lua.create_table_with_capacity(0, 24)?;
    for name in [
        "assert",
        "error",
        "ipairs",
        "next",
        "pairs",
        "pcall",
        "rawequal",
        "rawget",
        "rawset",
        "select",
        "tonumber",
        "tostring",
        "type",
        "unpack",
        "getmetatable",
        "setmetatable",
        "xpcall",
        "_VERSION",
    ] {
        let val: Value = globals.get(name)?;
        env.set(name, val)?;
    }
    env.set(
        "math",
        copy_lib(lua, &globals, "math", &["random", "randomseed"])?,
    )?;
    env.set("string", copy_lib(lua, &globals, "string", &["dump"])?)?;
    env.set("table", copy_lib(lua, &globals, "table", &[])?)?;
    env.set("bit", copy_lib(lua, &globals, "bit", &[])?)?;
    env.set("_G", env.clone())?;
    Ok(env)
}

fn format_lua_error(err: &hikari_luajit::mlua::Error) -> String {
    match err {
        hikari_luajit::mlua::Error::RuntimeError(s)
        | hikari_luajit::mlua::Error::SyntaxError { message: s, .. } => {
            s.lines().next().unwrap_or(s).to_owned()
        }
        other => other.to_string(),
    }
}

pub(crate) fn eval_node_call(lua: &Lua, call: &NodeCall) -> std::result::Result<Vec<u8>, String> {
    if call.code.as_bytes().starts_with(b"\x1b") {
        return Err("cannot load incompatible bytecode".to_owned());
    }
    let func: Function = lua
        .load(call.code.as_bytes())
        .set_name("=code")
        .into_function()
        .map_err(|err| format_lua_error(&err))?;

    let mut out_rows: NodeRows = Vec::with_capacity(call.rows.len());
    for row in &call.rows {
        let env = make_row_env(lua).map_err(|err| format_lua_error(&err))?;
        for (port, val) in call.inputs.iter().zip(row.iter()) {
            push_value(lua, val)
                .and_then(|lv| env.set(port.name.as_str(), lv))
                .map_err(|err| format_lua_error(&err))?;
        }
        func.set_environment(env.clone())
            .map_err(|err| format_lua_error(&err))?;
        func.call::<()>(()).map_err(|err| format_lua_error(&err))?;
        let mut out_row = Vec::with_capacity(call.outputs.len());
        for port in &call.outputs {
            let val = env.get::<Value>(port.name.as_str()).unwrap_or(Value::Nil);
            out_row.push(value_of(val, port)?);
        }
        out_rows.push(out_row);
    }

    Ok(encode_node_rows(&out_rows, &call.outputs))
}
