use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mlua::Lua;

#[repr(C)]
pub struct HikariTrampolineResult {
    pub nresults: i32,
    pub is_error: i32,
    pub err_ptr: *const u8,
    pub err_len: usize,
    pub err_drop: Option<unsafe extern "C" fn(*const u8, usize)>,
}

type HikariRustCallback =
    unsafe extern "C" fn(*mut mlua::ffi::lua_State, *mut c_void) -> HikariTrampolineResult;

unsafe extern "C" {
    fn hikari_push_trampoline(
        state: *mut mlua::ffi::lua_State,
        cb: HikariRustCallback,
        ctx: *mut c_void,
    );
    fn hikari_push_c_error_fn(state: *mut mlua::ffi::lua_State);
}

unsafe extern "C" fn drop_boxed_str(ptr: *const u8, len: usize) {
    // SAFETY: ptr/len came from Box::into_raw(msg.into_boxed_str()) in make_error.
    let slice = unsafe { std::slice::from_raw_parts_mut(ptr.cast_mut(), len) };
    // SAFETY: original allocation was a Box<str>.
    let _ = unsafe { Box::from_raw(slice as *mut [u8] as *mut str) };
}

fn make_error(msg: String) -> HikariTrampolineResult {
    let boxed: Box<str> = msg.into_boxed_str();
    let len = boxed.len();
    let ptr = Box::into_raw(boxed) as *const u8;
    HikariTrampolineResult {
        nresults: 0,
        is_error: 1,
        err_ptr: ptr,
        err_len: len,
        err_drop: Some(drop_boxed_str),
    }
}

pub struct TrampolineCtx {
    pub drops: Arc<AtomicUsize>,
    pub mode: TrampolineMode,
}

#[derive(Clone, Copy)]
pub enum TrampolineMode {
    ReturnError,
    Panic,
    OkPushInt(i64),
}

struct DropCounter(Arc<AtomicUsize>);

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

unsafe extern "C" fn rust_trampoline_entry(
    state: *mut mlua::ffi::lua_State,
    ctx_ptr: *mut c_void,
) -> HikariTrampolineResult {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: ctx_ptr points to a live TrampolineCtx kept alive for the test's Lua state.
        let ctx = unsafe { &*(ctx_ptr as *const TrampolineCtx) };
        let _guard = DropCounter(Arc::clone(&ctx.drops));
        match ctx.mode {
            TrampolineMode::ReturnError => make_error("trampoline rust error".to_owned()),
            TrampolineMode::Panic => panic!("trampoline rust panic"),
            TrampolineMode::OkPushInt(v) => {
                // SAFETY: state is the active LuaJIT state passed by hikari_c_trampoline.
                unsafe { mlua::ffi::lua_pushinteger(state, v as mlua::ffi::lua_Integer) };
                HikariTrampolineResult {
                    nresults: 1,
                    is_error: 0,
                    err_ptr: std::ptr::null(),
                    err_len: 0,
                    err_drop: None,
                }
            }
        }
    }));
    match result {
        Ok(res) => res,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("unknown rust panic");
            make_error(format!("caught panic: {msg}"))
        }
    }
}

/// Registers a global Lua function backed by the C error trampoline.
///
/// # Safety
/// `ctx` must stay pinned and alive at the same address for as long as Lua may call `global_name`.
pub unsafe fn register_trampoline_global(
    lua: &Lua,
    global_name: &str,
    ctx: *const TrampolineCtx,
) -> mlua::Result<()> {
    let cname = std::ffi::CString::new(global_name)
        .map_err(|e| mlua::Error::RuntimeError(e.to_string()))?;
    // SAFETY: mlua executes the closure with the active Lua state and balanced stack.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            hikari_push_trampoline(state, rust_trampoline_entry, ctx as *mut c_void);
            mlua::ffi::lua_setglobal(state, cname.as_ptr());
        })
    }
}

pub fn register_c_error_global(lua: &Lua, global_name: &str) -> mlua::Result<()> {
    let cname = std::ffi::CString::new(global_name)
        .map_err(|e| mlua::Error::RuntimeError(e.to_string()))?;
    // SAFETY: mlua executes the closure with the active Lua state and balanced stack.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            hikari_push_c_error_fn(state);
            mlua::ffi::lua_setglobal(state, cname.as_ptr());
        })
    }
}
