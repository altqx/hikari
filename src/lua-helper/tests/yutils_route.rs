mod common;

use common::{include_dir, repo_root};
use hikari_lua_helper::install_shape_tables;
use hikari_luajit::mlua::{Lua, MultiValue, Table, Value};
use hikari_luajit::new_lua;
use std::sync::{Arc, Mutex};

const COUNT_ANSWERS: &str = r#"
answers = {native = 0, lua = 0}
for name, fn in pairs(aegisub.__shape_impl) do
    aegisub.__shape_impl[name] = function(...)
        local ok = fn(...)
        answers[ok and "native" or "lua"] = answers[ok and "native" or "lua"] + 1
        return fn(...)
    end
end
"#;

fn setup() -> (Lua, Arc<Mutex<String>>) {
    let lua = new_lua().expect("lua");
    let written = Arc::new(Mutex::new(String::new()));
    let aegisub = lua.create_table().unwrap();
    let no_font = lua.create_function(|_, _: MultiValue| Ok(false)).unwrap();
    install_shape_tables(&lua, &aegisub, no_font).unwrap();
    lua.globals().set("aegisub", aegisub).unwrap();

    let pkg: Table = lua.globals().get("package").unwrap();
    pkg.set("path", format!("{}/?.lua", include_dir())).unwrap();

    let io: Table = lua.globals().get("io").unwrap();
    let buf = Arc::clone(&written);
    io.set(
        "write",
        lua.create_function(move |_, args: MultiValue| {
            let mut out = buf.lock().unwrap();
            for v in args {
                if let Value::String(s) = v {
                    out.push_str(&s.to_string_lossy());
                } else if let Value::Number(n) = v {
                    out.push_str(&n.to_string());
                } else if let Value::Integer(i) = v {
                    out.push_str(&i.to_string());
                }
            }
            Ok(())
        })
        .unwrap(),
    )
    .unwrap();
    (lua, written)
}

fn answers(lua: &Lua, kind: &str) -> i64 {
    let tbl: Table = lua.globals().get("answers").unwrap();
    tbl.get(kind).unwrap()
}

// parity: YutilsRoute.ThePatchedYutilsStillGivesTheGoldens
#[test]
fn the_patched_yutils_still_gives_the_goldens() {
    let (lua, written) = setup();
    lua.load(COUNT_ANSWERS).exec().unwrap();
    let script = repo_root().join("tests/fixtures/shape-kernel/make_goldens.lua");
    let goldens = repo_root().join("tests/fixtures/shape-kernel/yutils-goldens.txt");
    let src = std::fs::read(&script).unwrap();
    lua.load(&src)
        .set_name(script.to_string_lossy().as_ref())
        .exec()
        .unwrap();
    let expected = std::fs::read_to_string(&goldens).unwrap();
    assert_eq!(*written.lock().unwrap(), expected);
    assert!(answers(&lua, "native") > 500);
    assert!(answers(&lua, "lua") < 20);
}

// parity: YutilsRoute.TransformRoutesOnlyYutilsMatrices
#[test]
fn transform_routes_only_yutils_matrices() {
    let (lua, _) = setup();
    lua.load(COUNT_ANSWERS).exec().unwrap();
    lua.load(
        r#"
        local Y = require("Yutils")
        local m = Y.math.create_matrix().translate(5, 0, 0)
        mine = Y.shape.transform("m 0 0 l 1 1", m)
        local other = {transform = function(x, y, z, w) return x * 2, y * 2, z, w or 1 end}
        theirs = Y.shape.transform("m 0 0 l 1 1", other)
        "#,
    )
    .exec()
    .unwrap();
    let mine: String = lua.globals().get("mine").unwrap();
    let theirs: String = lua.globals().get("theirs").unwrap();
    assert_eq!(mine, "m 5 0 l 6 1");
    assert_eq!(theirs, "m 0 0 l 2 2");
    assert_eq!(answers(&lua, "native"), 1);
}

// parity: YutilsRoute.BadArgumentsStillRaiseYutilsErrors
#[test]
fn bad_arguments_still_raise_yutils_errors() {
    let (lua, _) = setup();
    let err1 = lua
        .load(r#"require("Yutils").shape.to_outline("m 0 0 l 5 0 5 5", 0)"#)
        .exec()
        .unwrap_err()
        .to_string();
    assert!(err1.contains("one width must be >0"), "{err1}");
    let err2 = lua
        .load(r#"require("Yutils").shape.flatten(5)"#)
        .exec()
        .unwrap_err()
        .to_string();
    assert!(err2.contains("shape expected"), "{err2}");
}
