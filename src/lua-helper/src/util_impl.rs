use hikari_luajit::mlua::{Lua, LuaString, MultiValue, Result, Table, Value};

fn is_space(b: u8) -> bool {
    b == b' ' || (b'\t'..=b'\r').contains(&b)
}

fn hex_value(b: u8) -> Option<i32> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as i32),
        b'a'..=b'f' => Some((b - b'a') as i32 + 10),
        b'A'..=b'F' => Some((b - b'A') as i32 + 10),
        _ => None,
    }
}

fn hex_pair(s: &[u8], at: usize) -> Option<i32> {
    let hi = hex_value(*s.get(at)?)?;
    let lo = hex_value(*s.get(at + 1)?)?;
    Some(hi * 16 + lo)
}

fn find_ampersand_form(s: &[u8], pairs: usize, closed: bool, out: &mut [i32; 4]) -> bool {
    let mut pos = 0;
    while pos + 2 <= s.len() {
        let Some(rel) = s[pos..].windows(2).position(|w| w == b"&H") else {
            return false;
        };
        let at = pos + rel;
        let mut ok = true;
        for (k, slot) in out.iter_mut().take(pairs).enumerate() {
            if let Some(v) = hex_pair(s, at + 2 + 2 * k) {
                *slot = v;
            } else {
                ok = false;
                break;
            }
        }
        let end = at + 2 + 2 * pairs;
        if ok && (!closed || s.get(end) == Some(&b'&')) {
            return true;
        }
        pos = at + 1;
    }
    false
}

fn find_hash_form(s: &[u8], out: &mut [f64; 4]) -> bool {
    let mut pos = 0;
    while pos < s.len() {
        let Some(rel) = s[pos..].iter().position(|&b| b == b'#') else {
            return false;
        };
        let at = pos + rel;
        let Some(first) = hex_pair(s, at + 1) else {
            pos = at + 1;
            continue;
        };
        out[0] = f64::from(first);
        let mut next = at + 3;
        for slot in out.iter_mut().skip(1) {
            let mut value = 0i32;
            let mut digits = 0;
            while digits < 2 {
                let Some(d) = s.get(next).and_then(|&b| hex_value(b)) else {
                    break;
                };
                value = value * 16 + d;
                digits += 1;
                next += 1;
            }
            *slot = f64::from(value);
        }
        return true;
    }
    false
}

fn clamp(val: f64, min: f64, max: f64) -> f64 {
    if val < min {
        min
    } else if val > max {
        max
    } else {
        val
    }
}

fn lua_mod(a: f64, b: f64) -> f64 {
    a - (a / b).floor() * b
}

fn push_four(r: f64, g: f64, b: f64, a: f64) -> MultiValue {
    let mut mv = MultiValue::with_capacity(4);
    mv.push_back(Value::Number(r));
    mv.push_back(Value::Number(g));
    mv.push_back(Value::Number(b));
    mv.push_back(Value::Number(a));
    mv
}

pub(crate) fn install(lua: &Lua, aegisub: &Table) -> Result<()> {
    let tbl = lua.create_table_with_capacity(0, 4)?;

    tbl.set(
        "extract_color",
        lua.create_function(|_, s: LuaString| {
            let bytes = s.as_bytes();
            let mut v = [0i32; 4];
            if find_ampersand_form(&bytes, 4, false, &mut v) {
                return Ok(push_four(
                    f64::from(v[3]),
                    f64::from(v[2]),
                    f64::from(v[1]),
                    f64::from(v[0]),
                ));
            }
            if find_ampersand_form(&bytes, 3, true, &mut v) {
                return Ok(push_four(
                    f64::from(v[2]),
                    f64::from(v[1]),
                    f64::from(v[0]),
                    0.0,
                ));
            }
            if find_ampersand_form(&bytes, 1, true, &mut v) {
                return Ok(push_four(0.0, 0.0, 0.0, f64::from(v[0])));
            }
            let mut hash = [0.0f64; 4];
            if find_hash_form(&bytes, &mut hash) {
                return Ok(push_four(hash[0], hash[1], hash[2], hash[3]));
            }
            Ok(MultiValue::new())
        })?,
    )?;

    tbl.set(
        "trim",
        lua.create_function(|lua, s: LuaString| {
            let bytes = s.as_bytes();
            let mut begin = 0;
            let mut end = bytes.len();
            while begin < end && is_space(bytes[begin]) {
                begin += 1;
            }
            while end > begin && is_space(bytes[end - 1]) {
                end -= 1;
            }
            Ok((lua.create_string(&bytes[begin..end])?, 1i64))
        })?,
    )?;

    tbl.set(
        "headtail",
        lua.create_function(|lua, s: LuaString| {
            let bytes = s.as_bytes();
            let mut space = 0;
            while space < bytes.len() && !is_space(bytes[space]) {
                space += 1;
            }
            if space == bytes.len() {
                drop(bytes);
                return Ok((s, lua.create_string(b"")?));
            }
            let mut tail = space;
            while tail < bytes.len() && is_space(bytes[tail]) {
                tail += 1;
            }
            let head = lua.create_string(&bytes[..space])?;
            let rest = lua.create_string(&bytes[tail..])?;
            Ok((head, rest))
        })?,
    )?;

    tbl.set(
        "HSL_to_RGB",
        lua.create_function(|_, (h, s, lum): (f64, f64, f64)| {
            let h = lua_mod(h.abs(), 360.0);
            let s = clamp(s, 0.0, 1.0);
            let lum = clamp(lum, 0.0, 1.0);
            let (mut r, mut g, mut b) = (lum, lum, lum);
            if s != 0.0 {
                let q = if lum < 0.5 {
                    lum * (1.0 + s)
                } else {
                    lum + s - (lum * s)
                };
                let p = 2.0 * lum - q;
                let hk = h / 360.0;
                let (tr, tg, tb) = if hk < 1.0 / 3.0 {
                    (hk + 1.0 / 3.0, hk, hk + 2.0 / 3.0)
                } else if hk > 2.0 / 3.0 {
                    (hk - 2.0 / 3.0, hk, hk - 1.0 / 3.0)
                } else {
                    (hk + 1.0 / 3.0, hk, hk - 1.0 / 3.0)
                };
                let component = |t: f64| {
                    if t < 1.0 / 6.0 {
                        p + ((q - p) * 6.0 * t)
                    } else if (1.0 / 6.0..1.0 / 2.0).contains(&t) {
                        q
                    } else if (1.0 / 2.0..2.0 / 3.0).contains(&t) {
                        p + ((q - p) * (2.0 / 3.0 - t) * 6.0)
                    } else {
                        p
                    }
                };
                r = component(tr);
                g = component(tg);
                b = component(tb);
            }
            Ok((
                (r * 255.0 + 0.5).floor(),
                (g * 255.0 + 0.5).floor(),
                (b * 255.0 + 0.5).floor(),
            ))
        })?,
    )?;

    aegisub.set("__util_impl", tbl)?;
    Ok(())
}
