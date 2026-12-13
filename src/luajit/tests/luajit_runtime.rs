use hikari_luajit::mlua::{Error, HookTriggers, Table, VmState};
use hikari_luajit::{new_lua, new_sandboxed_lua};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct DropGuard(Arc<AtomicUsize>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

// parity: luajit-load
#[test]
fn luajit_loads_with_64bit_ffi_and_2_1_version() {
    let lua = new_lua().expect("new_lua");
    let version: String = lua
        .load(
            r#"
            local ffi = require('ffi')
            assert(ffi.abi('64bit'))
            assert(table.pack(1, nil, 3).n == 3)
            return jit.version
            "#,
        )
        .eval()
        .expect("luajit script");
    assert!(
        version.starts_with("LuaJIT 2.1"),
        "unexpected jit.version: {version}"
    );
}

#[test]
fn lua_errors_through_callbacks_and_metamethods_drop_rust_locals_without_aborting() {
    let lua = new_lua().expect("new_lua");
    let drops = Arc::new(AtomicUsize::new(0));

    let drops_cb = Arc::clone(&drops);
    let failing = lua
        .create_function(move |_, ()| -> hikari_luajit::mlua::Result<()> {
            let _guard = DropGuard(Arc::clone(&drops_cb));
            Err(Error::runtime("callback boom"))
        })
        .expect("create_function");
    lua.globals().set("fail_cb", failing).expect("set fail_cb");

    let err = lua.load("fail_cb()").exec().unwrap_err();
    assert!(err.to_string().contains("callback boom"));
    assert_eq!(drops.load(Ordering::SeqCst), 1);

    let tbl: Table = lua
        .load(
            r#"
            return setmetatable({}, {
                __index = function() error("metamethod boom") end
            })
            "#,
        )
        .eval()
        .expect("metatable");
    {
        let _guard = DropGuard(Arc::clone(&drops));
        let err = tbl.get::<String>("missing").unwrap_err();
        assert!(err.to_string().contains("metamethod boom"));
    }
    assert_eq!(drops.load(Ordering::SeqCst), 2);

    let err = lua
        .load(
            r#"
            local co = coroutine.create(function() error("coroutine boom") end)
            local ok, msg = coroutine.resume(co)
            assert(not ok)
            error(msg)
            "#,
        )
        .exec()
        .unwrap_err();
    assert!(err.to_string().contains("coroutine boom"));

    let panicker = lua
        .create_function(|_, ()| -> hikari_luajit::mlua::Result<()> {
            panic!("rust panic through pcall");
        })
        .expect("panicker");
    lua.globals()
        .set("panicker", panicker)
        .expect("set panicker");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = lua
            .load("local ok, err = pcall(panicker); if not ok then error(err) end")
            .exec();
    }));
    assert!(caught.is_err());
    let still_ok: i64 = lua.load("return 40 + 2").eval().expect("state intact");
    assert_eq!(still_ok, 42);
}

#[test]
fn lua_hook_cancellation_interrupts_tight_loop() {
    let lua = new_lua().expect("new_lua");
    let ticks = Arc::new(AtomicUsize::new(0));
    let ticks_hook = Arc::clone(&ticks);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(256),
        move |_, _| {
            if ticks_hook.fetch_add(1, Ordering::SeqCst) >= 2 {
                return Err(Error::runtime("cancelled"));
            }
            Ok(VmState::Continue)
        },
    )
    .expect("set_hook");

    let err = lua
        .load("jit.off(); local i = 0; while true do i = i + 1 end")
        .exec()
        .unwrap_err();
    assert!(err.to_string().contains("cancelled"));
}

#[test]
fn lpeg_luabins_unicode_and_lfs_preloads_work() {
    let lua = new_lua().expect("new_lua");
    let result: (i64, String, String, String, String) = lua
        .load(
            r#"
            local lpeg = require('lpeg')
            local luabins = require('luabins')
            local ffi = require('ffi')
            ffi.cdef[[ void free(void *); ]]

            local pos = lpeg.match(lpeg.P("abc"), "abcdef")
            local blob = assert(luabins.save({ a = 1, b = "ok" }))
            local ok, loaded = luabins.load(blob)
            assert(ok and loaded.a == 1 and loaded.b == "ok")

            local uni = require('aegisub.__unicode_impl')
            local err = ffi.new('char *[1]')
            local up_ptr = uni.to_upper_case("straße", err)
            local up = ffi.string(up_ptr)
            ffi.C.free(up_ptr)
            local fold_ptr = uni.to_fold_case("Straße", err)
            local fold = ffi.string(fold_ptr)
            ffi.C.free(fold_ptr)

            local lfs = require('aegisub.__lfs_impl')
            local cwd_ptr = lfs.currentdir(err)
            local cwd = ffi.string(cwd_ptr)
            ffi.C.free(cwd_ptr)
            local mode_ptr = lfs.get_mode(cwd, err)
            local mode = ffi.string(mode_ptr)
            ffi.C.free(mode_ptr)

            return pos, loaded.b, up, fold, mode
            "#,
        )
        .eval()
        .expect("preloads");
    assert_eq!(result.0, 4);
    assert_eq!(result.1, "ok");
    assert_eq!(result.2, "STRASSE");
    assert_eq!(result.3, "strasse");
    assert_eq!(result.4, "directory");
}

#[test]
fn sandboxed_lua_locks_string_metatable_and_excludes_unsafe_libs() {
    let lua = new_sandboxed_lua().expect("sandboxed lua");
    let ok: bool = lua
        .load(
            r#"
            assert(io == nil and os == nil and package == nil and debug == nil and require == nil)
            assert(getmetatable("") == false)
            assert(bit.band(0xFF, 0x0F) == 0x0F)
            assert(math.floor(3.9) == 3)
            return true
            "#,
        )
        .eval()
        .expect("sandbox check");
    assert!(ok);
}
