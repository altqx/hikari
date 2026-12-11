use hikari_luajit::mlua::{Function, Lua, MultiValue, Result, Table, Value};
use hikari_shape::{
    CombineOp, JoinType, combine as shape_combine, offset as shape_offset, read_drawing,
    write_drawing, yutils,
};

fn answer_no() -> MultiValue {
    let mut mv = MultiValue::with_capacity(1);
    mv.push_back(Value::Boolean(false));
    mv
}

fn string_arg(args: &MultiValue, index: usize) -> Option<String> {
    match args.get(index) {
        Some(Value::String(s)) => s.to_str().ok().map(|v| v.to_owned()),
        _ => None,
    }
}

fn number_arg(args: &MultiValue, index: usize) -> Option<f64> {
    match args.get(index) {
        Some(Value::Number(n)) => Some(*n),
        Some(Value::Integer(i)) => Some(*i as f64),
        _ => None,
    }
}

fn is_none_or_nil(args: &MultiValue, index: usize) -> bool {
    matches!(args.get(index), None | Some(Value::Nil))
}

fn answer_text(lua: &Lua, text: Option<String>) -> Result<MultiValue> {
    let Some(s) = text else {
        return Ok(answer_no());
    };
    let mut mv = MultiValue::with_capacity(2);
    mv.push_back(Value::Boolean(true));
    mv.push_back(Value::String(lua.create_string(s.as_bytes())?));
    Ok(mv)
}

pub fn install(lua: &Lua, aegisub: &Table, text_outline: Function) -> Result<()> {
    let tbl = lua.create_table_with_capacity(0, 10)?;

    tbl.set(
        "bounding",
        lua.create_function(|_, args: MultiValue| {
            let Some(s) = string_arg(&args, 0) else {
                return Ok(answer_no());
            };
            let Some(b) = yutils::bounding(&s) else {
                return Ok(answer_no());
            };
            let mut mv = MultiValue::with_capacity(5);
            mv.push_back(Value::Boolean(true));
            if let Some(bounds) = b.bounds {
                mv.push_back(Value::Number(bounds.x0));
                mv.push_back(Value::Number(bounds.y0));
                mv.push_back(Value::Number(bounds.x1));
                mv.push_back(Value::Number(bounds.y1));
            }
            Ok(mv)
        })?,
    )?;

    tbl.set(
        "flatten",
        lua.create_function(|lua, args: MultiValue| {
            let Some(s) = string_arg(&args, 0) else {
                return Ok(answer_no());
            };
            let tolerance = if is_none_or_nil(&args, 1) {
                Some(1.0)
            } else {
                number_arg(&args, 1)
            };
            let Some(tol) = tolerance else {
                return Ok(answer_no());
            };
            answer_text(lua, yutils::flatten(&s, tol))
        })?,
    )?;

    tbl.set(
        "move",
        lua.create_function(|lua, args: MultiValue| {
            let (Some(s), Some(x), Some(y)) = (
                string_arg(&args, 0),
                number_arg(&args, 1),
                number_arg(&args, 2),
            ) else {
                return Ok(answer_no());
            };
            answer_text(lua, yutils::move_shape(&s, x, y))
        })?,
    )?;

    tbl.set(
        "transform",
        lua.create_function(|lua, args: MultiValue| {
            let Some(s) = string_arg(&args, 0) else {
                return Ok(answer_no());
            };
            let Some(Value::Table(mat_tbl)) = args.get(1) else {
                return Ok(answer_no());
            };
            if mat_tbl.raw_len() != 16 {
                return Ok(answer_no());
            }
            let mut m = [0.0f64; 16];
            for (i, slot) in m.iter_mut().enumerate() {
                let v: Value = mat_tbl.raw_get((i + 1) as i64)?;
                match v {
                    Value::Number(n) => *slot = n,
                    Value::Integer(n) => *slot = n as f64,
                    _ => return Ok(answer_no()),
                }
            }
            answer_text(lua, yutils::transform(&s, &m))
        })?,
    )?;

    tbl.set(
        "to_outline",
        lua.create_function(|lua, args: MultiValue| {
            let (Some(s), Some(width)) = (string_arg(&args, 0), number_arg(&args, 1)) else {
                return Ok(answer_no());
            };
            let width_y = if is_none_or_nil(&args, 2) {
                None
            } else {
                let Some(wy) = number_arg(&args, 2) else {
                    return Ok(answer_no());
                };
                Some(wy)
            };
            let mode = if is_none_or_nil(&args, 3) {
                yutils::OutlineMode::Round
            } else {
                match string_arg(&args, 3).as_deref() {
                    Some("bevel") => yutils::OutlineMode::Bevel,
                    Some("miter") => yutils::OutlineMode::Miter,
                    Some("round") => yutils::OutlineMode::Round,
                    _ => return Ok(answer_no()),
                }
            };
            answer_text(lua, yutils::to_outline(&s, width, width_y, mode))
        })?,
    )?;

    tbl.set(
        "to_pixels",
        lua.create_function(|lua, args: MultiValue| {
            let Some(s) = string_arg(&args, 0) else {
                return Ok(answer_no());
            };
            let Some(pixels) = yutils::to_pixels(&s) else {
                return Ok(answer_no());
            };
            let out = lua.create_table_with_capacity(pixels.len(), 0)?;
            for (idx, p) in pixels.iter().enumerate() {
                let row = lua.create_table_with_capacity(0, 3)?;
                row.raw_set("alpha", p.alpha)?;
                row.raw_set("x", p.x)?;
                row.raw_set("y", p.y)?;
                out.raw_set((idx + 1) as i64, row)?;
            }
            let mut mv = MultiValue::with_capacity(2);
            mv.push_back(Value::Boolean(true));
            mv.push_back(Value::Table(out));
            Ok(mv)
        })?,
    )?;

    tbl.set(
        "combine",
        lua.create_function(|lua, args: MultiValue| {
            let (Some(a), Some(b), Some(name)) = (
                string_arg(&args, 0),
                string_arg(&args, 1),
                string_arg(&args, 2),
            ) else {
                return Ok(answer_no());
            };
            let op = match name.as_str() {
                "unite" => CombineOp::Unite,
                "subtract" => CombineOp::Subtract,
                "intersect" => CombineOp::Intersect,
                "exclude" => CombineOp::Exclude,
                _ => return Ok(answer_no()),
            };
            let combined = shape_combine(
                &read_drawing(a.as_bytes(), 0.25),
                &read_drawing(b.as_bytes(), 0.25),
                op,
            );
            answer_text(lua, Some(write_drawing(&combined, 3)))
        })?,
    )?;

    tbl.set(
        "offset",
        lua.create_function(|lua, args: MultiValue| {
            let (Some(s), Some(delta)) = (string_arg(&args, 0), number_arg(&args, 1)) else {
                return Ok(answer_no());
            };
            let join = if is_none_or_nil(&args, 2) {
                JoinType::Round
            } else {
                match string_arg(&args, 2).as_deref() {
                    Some("miter") => JoinType::Miter,
                    Some("square") => JoinType::Square,
                    Some("round") => JoinType::Round,
                    _ => return Ok(answer_no()),
                }
            };
            let result = shape_offset(&read_drawing(s.as_bytes(), 0.25), delta, join, 2.0);
            answer_text(lua, Some(write_drawing(&result, 3)))
        })?,
    )?;

    tbl.set("text_outline", text_outline)?;
    aegisub.set("__shape_impl", tbl)?;
    Ok(())
}
