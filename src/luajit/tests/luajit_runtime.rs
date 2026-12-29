use hikari_cmath_sys as cmath;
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

#[cfg(unix)]
const CHILD: &str = "HIKARI_LUAJIT_TEST_CHILD";

#[cfg(unix)]
fn run_in_child(test: &str, shell_setup: &str) -> std::process::Output {
    std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{shell_setup} exec \"$0\" --exact {test}"))
        .arg(std::env::current_exe().expect("this test binary"))
        .env(CHILD, "1")
        .output()
        .expect("run the child")
}

#[cfg(unix)]
#[test]
fn a_program_a_script_starts_does_not_hold_the_protocol_pipe() {
    use std::io::Write;
    use std::os::fd::AsRawFd;

    if std::env::var_os(CHILD).is_some() {
        let mut protocol = hikari_luajit::protect_protocol_stdout().expect("protocol channel");
        let fd = protocol.as_raw_fd();
        let lua = new_lua().expect("new_lua");
        lua.load(format!("os.execute('echo leaked >&{fd}')"))
            .exec()
            .expect("os.execute");
        protocol.write_all(b"a frame").expect("write the protocol");
        return;
    }
    let child = run_in_child(
        "a_program_a_script_starts_does_not_hold_the_protocol_pipe",
        "",
    );
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(child.status.success(), "{stdout}");
    assert!(stdout.contains("a frame"), "{stdout}");
    assert!(!stdout.contains("leaked"), "{stdout}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_memory_limit_holds_under_a_finite_hard_limit() {
    if std::env::var_os(CHILD).is_some() {
        hikari_luajit::limit_memory(4 << 30);
        let limits = std::fs::read_to_string("/proc/self/limits").expect("limits");
        let data = limits
            .lines()
            .find_map(|line| line.strip_prefix("Max data size"))
            .expect("the data limit");
        let data: Vec<&str> = data.split_whitespace().take(2).collect();
        assert_eq!(data, ["4294967296", "8589934592"]);
        return;
    }
    let child = run_in_child(
        "the_memory_limit_holds_under_a_finite_hard_limit",
        "ulimit -d 8388608 &&",
    );
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
}

#[cfg(windows)]
#[test]
fn file_calls_take_utf8_paths() {
    let folder = std::env::temp_dir().join(format!("hikari-luajit-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("folder");
    let (made, renamed) = (folder.join("ไทย.txt"), folder.join("日本語.txt"));
    let lua = new_lua().expect("new_lua");
    let run = |code: &str| {
        lua.load(code)
            .call::<()>((made.to_str().unwrap(), renamed.to_str().unwrap()))
            .expect(code);
    };
    run("local f = assert(io.open(..., 'wb')) f:write('text') f:close()");
    assert_eq!(std::fs::read(&made).expect("the made file"), b"text");
    run("assert(os.rename(...))");
    assert_eq!(std::fs::read(&renamed).expect("the renamed file"), b"text");
    run("assert(os.remove((select(2, ...))))");
    assert!(!renamed.exists());
    std::fs::remove_dir_all(&folder).expect("remove the folder");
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

type Exact<'a> = &'a dyn Fn(f64, f64) -> f64;

#[test]
fn maths_gives_the_exact_library_bits_interpreted_folded_and_compiled() {
    let exact_log = |x: f64, base: f64| cmath::log2(x) * (1.0 / cmath::log2(base));
    let cases: [(&str, Exact); 17] = [
        ("math.sin(x)", &|x, _| cmath::sin(x)),
        ("math.cos(x)", &|x, _| cmath::cos(x)),
        ("math.tan(x)", &|x, _| cmath::tan(x)),
        ("math.asin(x / 1000)", &|x, _| cmath::asin(x / 1000.0)),
        ("math.acos(x / 1000)", &|x, _| cmath::acos(x / 1000.0)),
        ("math.atan(x)", &|x, _| cmath::atan(x)),
        ("math.sinh(x)", &|x, _| cmath::sinh(x)),
        ("math.cosh(x)", &|x, _| cmath::cosh(x)),
        ("math.tanh(x)", &|x, _| cmath::tanh(x)),
        ("math.exp(x)", &|x, _| cmath::exp(x)),
        ("math.log(x)", &|x, _| cmath::log(x)),
        ("math.log(x, y)", &exact_log),
        ("math.log10(x)", &|x, _| cmath::log10(x)),
        ("math.atan2(y, x)", &|x, y| cmath::atan2(y, x)),
        ("math.pow(x, y)", &|x, y| cmath::pow(x, y)),
        ("x ^ y", &|x, y| cmath::pow(x, y)),
        ("x ^ 0.5", &|x, _| cmath::pow(x, 0.5)),
    ];
    let lua = new_lua().expect("new_lua");
    for (expression, exact) in cases {
        for compiled in [false, true] {
            let results: Vec<f64> = lua
                .load(format!(
                    "jit.flush() jit[{compiled} and 'on' or 'off']()
                    local results = {{}}
                    for i = 1, 20000 do
                        local x, y = i * 0.0371, i * 0.00013 + 0.7
                        results[i] = {expression}
                    end
                    for _ = 1, 200 do
                        local x, y = 0.7331, 1.7
                        results[20001] = {expression}
                    end
                    local traced = require('jit.util').traceinfo(1) ~= nil
                    assert(traced == {compiled}, 'compiled: ' .. tostring(traced))
                    return results"
                ))
                .eval()
                .expect(expression);
            for (i, found) in results.into_iter().enumerate() {
                let i = (i + 1) as f64;
                let (x, y) = if i > 20000.0 {
                    (0.7331, 1.7)
                } else {
                    (i * 0.0371, i * 0.00013 + 0.7)
                };
                let expected = exact(x, y);
                assert!(
                    found.to_bits() == expected.to_bits(),
                    "{expression}, x = {x:?}, y = {y:?}, compiled {compiled}: {found:?}, not {expected:?}"
                );
            }
        }
    }
}

#[test]
fn pairs_visits_string_keys_in_one_order_in_every_process() {
    for other_strings in [0, 3, 1000] {
        let lua = new_lua().expect("new_lua");
        let order: String = lua
            .load(format!(
                "local other = {{}} for i = 1, {other_strings} do other[i] = 'other' .. i end
                local line = {{
                    style = 1, text = 1, start_time = 1, end_time = 1, layer = 1, effect = 1,
                    actor = 1, class = 1, comment = 1, margin_l = 1, margin_r = 1, margin_t = 1,
                    ['a key long enough for the second half of the hash'] = 1,
                }}
                local order = {{}} for key in pairs(line) do order[#order + 1] = key end
                return table.concat(order, ' ')"
            ))
            .eval()
            .expect("order");
        assert_eq!(
            order,
            "start_time end_time comment actor margin_r text margin_t margin_l a key long enough for the second half of the hash effect layer style class"
        );
    }
}
