use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mlua::{Function, Lua, Table};

use crate::trampoline::{
    TrampolineCtx, TrampolineMode, register_c_error_global, register_trampoline_global,
};

struct DropGuard(Arc<AtomicUsize>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn all_case_names() -> Vec<&'static str> {
    #[allow(unused_mut)]
    let mut names = vec![
        "direct_lua_errors",
        "metamethod_errors_through_mlua_table",
        "rust_callback_err_drops",
        "reentrant_rust_lua_rust_lua_error",
        "rust_panic_in_callback",
        "coroutine_yield_and_error",
        "debug_sethook_cancel",
        "direct_c_lua_error",
        "thin_c_trampoline",
    ];
    #[cfg(has_lua_cmodules)]
    names.push("c_module_errors_lpeg_luabins");
    names
}

pub fn run_named_check(name: &str, include_rust_panic: bool) -> Result<(), String> {
    match name {
        "direct_lua_errors" => check_direct_lua_errors(),
        "metamethod_errors_through_mlua_table" => check_metamethod_errors_through_mlua_table(),
        "rust_callback_err_drops" => check_rust_callback_err_drops(),
        "reentrant_rust_lua_rust_lua_error" => check_reentrant_rust_lua_rust_lua_error(),
        "rust_panic_in_callback" => {
            if include_rust_panic {
                check_rust_panic_in_callback()
            } else {
                Ok(())
            }
        }
        "coroutine_yield_and_error" => check_coroutine_yield_and_error(),
        "debug_sethook_cancel" => check_debug_sethook_cancel(),
        "direct_c_lua_error" => check_direct_c_lua_error(),
        "thin_c_trampoline" => check_thin_c_trampoline(include_rust_panic),
        #[cfg(has_lua_cmodules)]
        "c_module_errors_lpeg_luabins" => check_c_module_errors(),
        other => Err(format!("unknown check: {other}")),
    }
}

pub fn run_all_unwind_checks(include_rust_panic: bool) -> Result<Vec<String>, String> {
    let mut passed = Vec::new();
    for name in all_case_names() {
        if name == "rust_panic_in_callback" && !include_rust_panic {
            continue;
        }
        run_named_check(name, include_rust_panic)?;
        passed.push(name.to_owned());
    }
    Ok(passed)
}

fn new_lua() -> Lua {
    // SAFETY: spike tests run trusted LuaJIT scripts and require full stdlib (debug/ffi/package).
    unsafe { Lua::unsafe_new() }
}

fn check_direct_lua_errors() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    {
        let _g = DropGuard(Arc::clone(&drops));
        let err = lua
            .load("error('boom-direct')")
            .exec()
            .expect_err("expected runtime error");
        if !err.to_string().contains("boom-direct") {
            return Err(format!("unexpected direct error: {err}"));
        }
        let syn = lua
            .load("function (")
            .exec()
            .expect_err("expected syntax error");
        if !matches!(syn, mlua::Error::SyntaxError { .. }) {
            return Err(format!("unexpected syntax error variant: {syn:?}"));
        }
        let overflow = lua
            .load("local function f(n) return 1 + f(n + 1) end return f(0)")
            .eval::<i64>()
            .expect_err("expected stack overflow");
        if !overflow
            .to_string()
            .to_lowercase()
            .contains("stack overflow")
        {
            return Err(format!("unexpected stack overflow error: {overflow}"));
        }
        let ok: i64 = lua
            .load("return 40 + 2")
            .eval()
            .map_err(|e| e.to_string())?;
        if ok != 42 {
            return Err(format!("state corrupted after errors: got {ok}"));
        }
    }
    if drops.load(Ordering::SeqCst) != 1 {
        return Err("outer DropGuard was skipped".to_owned());
    }
    Ok(())
}

fn check_metamethod_errors_through_mlua_table() -> Result<(), String> {
    let lua = new_lua();
    let tbl: Table = lua
        .load(
            r#"
            return setmetatable({}, {
                __index = function() error("mm-index-boom") end,
                __newindex = function() error("mm-newindex-boom") end,
                __len = function() error("mm-len-boom") end,
            })
            "#,
        )
        .eval()
        .map_err(|e| e.to_string())?;

    let drops = Arc::new(AtomicUsize::new(0));
    {
        let _g = DropGuard(Arc::clone(&drops));
        let e1 = tbl.get::<i64>("x").expect_err("__index must error");
        if !e1.to_string().contains("mm-index-boom") {
            return Err(format!("unexpected __index err: {e1}"));
        }
        let e2 = tbl.set("x", 1).expect_err("__newindex must error");
        if !e2.to_string().contains("mm-newindex-boom") {
            return Err(format!("unexpected __newindex err: {e2}"));
        }
        let e3 = tbl.len().expect_err("__len must error");
        if !e3.to_string().contains("mm-len-boom") {
            return Err(format!("unexpected __len err: {e3}"));
        }
    }
    if drops.load(Ordering::SeqCst) != 1 {
        return Err("DropGuard skipped across metamethod error".to_owned());
    }
    Ok(())
}

fn check_rust_callback_err_drops() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let drops_cb = Arc::clone(&drops);
    let f = lua
        .create_function(move |_, n: i64| -> mlua::Result<i64> {
            let _g1 = DropGuard(Arc::clone(&drops_cb));
            let _g2 = DropGuard(Arc::clone(&drops_cb));
            if n < 0 {
                return Err(mlua::Error::RuntimeError(format!("neg:{n}")));
            }
            Ok(n * 2)
        })
        .map_err(|e| e.to_string())?;
    lua.globals().set("rust_cb", f).map_err(|e| e.to_string())?;

    let (ok, msg): (bool, String) = lua
        .load("local ok, e = pcall(rust_cb, -7); return ok, tostring(e)")
        .eval()
        .map_err(|e| e.to_string())?;
    if ok || !msg.contains("neg:-7") {
        return Err(format!(
            "pcall did not catch rust_cb err: ok={ok} msg={msg}"
        ));
    }
    if drops.load(Ordering::SeqCst) != 2 {
        return Err(format!(
            "expected 2 drops in pcall callback err, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }

    let uncaught = lua
        .load("return rust_cb(-9)")
        .eval::<i64>()
        .expect_err("expected uncaught err");
    if !uncaught.to_string().contains("neg:-9") {
        return Err(format!("unexpected uncaught err: {uncaught}"));
    }
    if drops.load(Ordering::SeqCst) != 4 {
        return Err(format!(
            "expected 4 drops after uncaught callback err, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }

    let good: i64 = lua
        .load("return rust_cb(21)")
        .eval()
        .map_err(|e| e.to_string())?;
    if good != 42 || drops.load(Ordering::SeqCst) != 6 {
        return Err(format!("post-error call failed: good={good}"));
    }
    Ok(())
}

fn check_reentrant_rust_lua_rust_lua_error() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let drops_cb = Arc::clone(&drops);
    let reentrant = lua
        .create_function(move |lua, depth: i64| -> mlua::Result<i64> {
            let _g = DropGuard(Arc::clone(&drops_cb));
            if depth <= 0 {
                let thrower: Function = lua.globals().get("lua_throw")?;
                return thrower.call::<i64>(());
            }
            let bounce: Function = lua.globals().get("lua_bounce")?;
            bounce.call::<i64>(depth - 1)
        })
        .map_err(|e| e.to_string())?;
    lua.globals()
        .set("rust_reenter", reentrant)
        .map_err(|e| e.to_string())?;

    lua.load(
        r#"
        function lua_throw() error("deep-reentrant-boom") end
        function lua_bounce(d) return rust_reenter(d) end
        "#,
    )
    .exec()
    .map_err(|e| e.to_string())?;

    let err = lua
        .load("return lua_bounce(6)")
        .eval::<i64>()
        .expect_err("expected deep reentrant error");
    if !err.to_string().contains("deep-reentrant-boom") {
        return Err(format!("unexpected reentrant error: {err}"));
    }
    if drops.load(Ordering::SeqCst) != 7 {
        return Err(format!(
            "expected 7 Rust DropGuards across 7 reentrant frames, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }

    let (ok, msg): (bool, String) = lua
        .load("local ok, e = xpcall(function() return lua_bounce(4) end, function(e) return 'XP:' .. tostring(e) end); return ok, e")
        .eval()
        .map_err(|e| e.to_string())?;
    if ok || !msg.contains("XP:") || !msg.contains("deep-reentrant-boom") {
        return Err(format!("xpcall failed: ok={ok} msg={msg}"));
    }
    if drops.load(Ordering::SeqCst) != 12 {
        return Err(format!(
            "expected 12 total DropGuards after xpcall, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }
    Ok(())
}

fn check_rust_panic_in_callback() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let drops_cb = Arc::clone(&drops);
    let panicker = lua
        .create_function(move |_, ()| -> mlua::Result<()> {
            let _g = DropGuard(Arc::clone(&drops_cb));
            panic!("intentional rust panic in callback");
        })
        .map_err(|e| e.to_string())?;
    lua.globals()
        .set("rust_panic", panicker)
        .map_err(|e| e.to_string())?;

    let resumed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lua.load("local ok, e = pcall(rust_panic); return ok, e")
            .eval::<(bool, mlua::Value)>()
    }));
    let payload = match resumed {
        Err(p) => p,
        Ok(res) => {
            return Err(format!(
                "mlua must resume Rust panic across pcall, instead returned {res:?}"
            ));
        }
    };
    let msg = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("");
    if !msg.contains("intentional rust panic") {
        return Err(format!("unexpected resumed panic payload: {msg}"));
    }
    if drops.load(Ordering::SeqCst) != 1 {
        return Err(format!(
            "expected 1 drop during panic unwind, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }
    let alive: i64 = lua.load("return 99").eval().map_err(|e| e.to_string())?;
    if alive != 99 {
        return Err("Lua state unusable after caught Rust panic".to_owned());
    }
    Ok(())
}

fn check_coroutine_yield_and_error() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let drops_cb = Arc::clone(&drops);
    let step = lua
        .create_function(move |_, fail: bool| -> mlua::Result<i64> {
            let _g = DropGuard(Arc::clone(&drops_cb));
            if fail {
                return Err(mlua::Error::RuntimeError("co-boom".to_owned()));
            }
            Ok(7)
        })
        .map_err(|e| e.to_string())?;
    lua.globals()
        .set("co_step", step)
        .map_err(|e| e.to_string())?;

    let (ok1, v1, ok2, msg2): (bool, i64, bool, String) = lua
        .load(
            r#"
            local co = coroutine.create(function()
                local x = co_step(false)
                coroutine.yield(x)
                return co_step(true)
            end)
            local ok1, v1 = coroutine.resume(co)
            local ok2, e2 = coroutine.resume(co)
            return ok1, v1, ok2, tostring(e2)
            "#,
        )
        .eval()
        .map_err(|e| e.to_string())?;
    if !ok1 || v1 != 7 || ok2 || !msg2.contains("co-boom") {
        return Err(format!(
            "coroutine failed: ok1={ok1} v1={v1} ok2={ok2} msg2={msg2}"
        ));
    }
    if drops.load(Ordering::SeqCst) != 2 {
        return Err(format!(
            "expected 2 drops in coroutine test, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }
    Ok(())
}

fn check_debug_sethook_cancel() -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let cancel_hits = Arc::new(AtomicUsize::new(0));
    let cancel_hits_cb = Arc::clone(&cancel_hits);
    let drops_cb = Arc::clone(&drops);
    let hook = lua
        .create_function(move |_, ()| -> mlua::Result<()> {
            let _g = DropGuard(Arc::clone(&drops_cb));
            if cancel_hits_cb.fetch_add(1, Ordering::SeqCst) >= 3 {
                return Err(mlua::Error::RuntimeError("cancelled".to_owned()));
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    lua.globals()
        .set("cancel_hook", hook)
        .map_err(|e| e.to_string())?;

    let err = lua
        .load(
            r#"
            jit.off()
            debug.sethook(cancel_hook, "", 100)
            local s = 0
            for i = 1, 100000 do s = s + i end
            return s
            "#,
        )
        .eval::<i64>()
        .expect_err("expected hook cancellation");
    if !err.to_string().contains("cancelled") {
        return Err(format!("unexpected hook err: {err}"));
    }
    if drops.load(Ordering::SeqCst) != cancel_hits.load(Ordering::SeqCst) {
        return Err("DropGuard count mismatch in debug.sethook".to_owned());
    }
    Ok(())
}

fn check_direct_c_lua_error() -> Result<(), String> {
    let lua = new_lua();
    register_c_error_global(&lua, "c_direct_error").map_err(|e| e.to_string())?;
    let err = lua
        .load("return c_direct_error()")
        .eval::<i64>()
        .expect_err("expected C lua_error");
    if !err.to_string().contains("direct C lua_error") {
        return Err(format!("unexpected direct C error: {err}"));
    }
    let (ok, msg): (bool, String) = lua
        .load("local ok, e = pcall(c_direct_error); return ok, tostring(e)")
        .eval()
        .map_err(|e| e.to_string())?;
    if ok || !msg.contains("direct C lua_error") {
        return Err(format!("pcall did not catch direct C error: {msg}"));
    }
    Ok(())
}

fn check_thin_c_trampoline(include_rust_panic: bool) -> Result<(), String> {
    let lua = new_lua();
    let drops = Arc::new(AtomicUsize::new(0));
    let ctx_err = Box::new(TrampolineCtx {
        drops: Arc::clone(&drops),
        mode: TrampolineMode::ReturnError,
    });
    let ctx_ok = Box::new(TrampolineCtx {
        drops: Arc::clone(&drops),
        mode: TrampolineMode::OkPushInt(123),
    });
    let ctx_panic = Box::new(TrampolineCtx {
        drops: Arc::clone(&drops),
        mode: TrampolineMode::Panic,
    });

    // SAFETY: ctx_* Boxes stay alive until after `lua` is dropped at the end of this function.
    unsafe {
        register_trampoline_global(&lua, "tramp_err", &*ctx_err).map_err(|e| e.to_string())?;
        register_trampoline_global(&lua, "tramp_ok", &*ctx_ok).map_err(|e| e.to_string())?;
        register_trampoline_global(&lua, "tramp_panic", &*ctx_panic).map_err(|e| e.to_string())?;
    }

    let ok_val: i64 = lua
        .load("return tramp_ok()")
        .eval()
        .map_err(|e| e.to_string())?;
    if ok_val != 123 {
        return Err(format!("tramp_ok returned {ok_val}"));
    }

    let (ok, msg): (bool, String) = lua
        .load("local ok, e = pcall(tramp_err); return ok, tostring(e)")
        .eval()
        .map_err(|e| e.to_string())?;
    if ok || !msg.contains("trampoline rust error") {
        return Err(format!("tramp_err pcall mismatch: ok={ok} msg={msg}"));
    }

    let err = lua
        .load("return tramp_err()")
        .eval::<i64>()
        .expect_err("expected tramp_err error");
    if !err.to_string().contains("trampoline rust error") {
        return Err(format!("tramp_err uncaught mismatch: {err}"));
    }

    let mut expected_drops = 3;
    if include_rust_panic {
        let (pok, pmsg): (bool, String) = lua
            .load("local ok, e = pcall(tramp_panic); return ok, tostring(e)")
            .eval()
            .map_err(|e| e.to_string())?;
        if pok || !pmsg.contains("trampoline rust panic") {
            return Err(format!("tramp_panic mismatch: ok={pok} msg={pmsg}"));
        }
        expected_drops += 1;
    }

    drop(lua);
    if drops.load(Ordering::SeqCst) != expected_drops {
        return Err(format!(
            "trampoline DropGuards expected {expected_drops}, got {}",
            drops.load(Ordering::SeqCst)
        ));
    }
    Ok(())
}

#[cfg(has_lua_cmodules)]
fn check_c_module_errors() -> Result<(), String> {
    let lua = new_lua();
    crate::preload_c_modules(&lua).map_err(|e| e.to_string())?;
    let (m, ok_bad, bin_ok): (i64, bool, bool) = lua
        .load(
            r#"
            local lpeg = require("lpeg")
            local luabins = require("luabins")
            local m = lpeg.match(lpeg.P("abc"), "abcdef")
            local ok_bad = pcall(lpeg.P)
            local saved = assert(luabins.save("hi", 42, {a = true}))
            local ok_load, s, n, t = luabins.load(saved)
            local ok_corrupt = luabins.load("not-luabins")
            return m, ok_bad, (ok_load and s == "hi" and n == 42 and t.a == true and not ok_corrupt)
            "#,
        )
        .eval()
        .map_err(|e| e.to_string())?;
    if m != 4 || ok_bad || !bin_ok {
        return Err(format!(
            "c modules check failed: m={m} ok_bad={ok_bad} bin_ok={bin_ok}"
        ));
    }
    Ok(())
}
