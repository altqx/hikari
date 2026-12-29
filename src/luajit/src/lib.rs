//! L1 LuaJIT FFI runtime, C modules (`lpeg`, `luabins`), and Aegisub native FFI preloads.

#[cfg(panic = "abort")]
compile_error!(
    "hikari-luajit requires panic = \"unwind\": LuaJIT errors unwind across mlua Rust frames and abort under panic = \"abort\" (see docs/rewrite/spikes/lua.md)"
);

#[cfg(feature = "vcpkg")]
use mlua_sys as _;

#[cfg(feature = "vcpkg")]
mod c_alloc;
#[cfg(feature = "vcpkg")]
mod lfs_impl;
mod re_impl;
#[cfg(feature = "vcpkg")]
mod subs_ffi;
mod unicode_impl;

pub use re_impl::{RegexBackend, RegexCompiled, install_regex_backend, re_flags};
pub use unicode_impl::{fold_case_str, grapheme_end_bytes};

/// Process-wide clipboard callbacks wired into `aegisub.__init_clipboard`.
pub trait ClipboardBackend: Send + Sync + 'static {
    fn get(&self) -> Option<String>;
    fn set(&self, text: &str) -> bool;
}

static CLIPBOARD_BACKEND: std::sync::RwLock<Option<std::sync::Arc<dyn ClipboardBackend>>> =
    std::sync::RwLock::new(None);

/// Installs the clipboard backend backing `aegisub.__init_clipboard`.
pub fn install_clipboard_backend(backend: Option<std::sync::Arc<dyn ClipboardBackend>>) {
    if let Ok(mut guard) = CLIPBOARD_BACKEND.write() {
        *guard = backend;
    }
}

#[cfg(feature = "vcpkg")]
mod runtime {
    use crate::{lfs_impl, re_impl, unicode_impl};
    use mlua::ffi::{self, lua_State};
    use mlua::{Function, LightUserData, Lua, LuaOptions, Result, StdLib, Table};
    use std::ffi::{c_int, c_void};

    pub use mlua;

    unsafe extern "C-unwind" {
        fn luaopen_lpeg(state: *mut lua_State) -> c_int;
        fn luaopen_luabins(state: *mut lua_State) -> c_int;
    }

    unsafe extern "C" {
        #[cfg(unix)]
        fn hk_lua_protect_stdout() -> i32;
        #[cfg(windows)]
        fn hk_lua_protect_stdout_handle() -> *mut c_void;
    }

    /// Duplicates stdout for the HKRI protocol and redirects fd 1 to stderr so Lua `print`/`io.write`
    /// goes to helper diagnostics rather than corrupting the protocol stream.
    pub fn protect_protocol_stdout() -> Option<std::fs::File> {
        #[cfg(unix)]
        {
            use std::os::fd::FromRawFd;
            // SAFETY: `hk_lua_protect_stdout` returns an owned dup'd descriptor or -1.
            let fd = unsafe { hk_lua_protect_stdout() };
            // SAFETY: `fd >= 0` is a valid, exclusively owned duplicate of descriptor 1.
            (fd >= 0).then(|| unsafe { std::fs::File::from_raw_fd(fd) })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::FromRawHandle;
            // SAFETY: `hk_lua_protect_stdout_handle` returns an owned duplicated HANDLE or null.
            let handle = unsafe { hk_lua_protect_stdout_handle() };
            // SAFETY: Non-null handle is exclusively owned from `DuplicateHandle`.
            (!handle.is_null()).then(|| unsafe { std::fs::File::from_raw_handle(handle) })
        }
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDllDirectoryW(folder: *const u16) -> i32;
    }

    /// Takes the current folder out of Windows' search for a library that is named without a path.
    pub fn leave_current_folder_out_of_library_search() -> bool {
        #[cfg(windows)]
        {
            // SAFETY: the argument is an empty NUL-terminated UTF-16 string.
            unsafe { SetDllDirectoryW([0].as_ptr()) != 0 }
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    /// Lets this process use at most `bytes` of memory from now on. Best effort.
    pub fn limit_memory(bytes: u64) {
        #[cfg(target_os = "linux")]
        {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `limit` is a valid `rlimit` that outlives both calls.
            unsafe {
                if libc::getrlimit(libc::RLIMIT_DATA, &raw mut limit) == 0 {
                    limit.rlim_cur = limit.rlim_cur.min(bytes);
                    libc::setrlimit(libc::RLIMIT_DATA, &raw const limit);
                }
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            };
            use windows_sys::Win32::System::Threading::GetCurrentProcess;

            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            limits.ProcessMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
            // SAFETY: `limits` is the structure this information class takes and outlives the
            // calls; the job stays open, so its limit holds until the process ends.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if !job.is_null() {
                    SetInformationJobObject(
                        job,
                        JobObjectExtendedLimitInformation,
                        (&raw const limits).cast(),
                        std::mem::size_of_val(&limits) as u32,
                    );
                    AssignProcessToJobObject(job, GetCurrentProcess());
                }
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = bytes;
    }

    fn begin_ffi_cast(lua: &Lua, opaque_types: &[&str]) -> Result<Function> {
        let require: Function = lua.globals().get("require")?;
        let ffi: Table = require.call("ffi")?;
        let cdef: Function = ffi.get("cdef")?;
        for ty in opaque_types {
            cdef.call::<()>(format!("typedef struct {ty} {ty};"))?;
        }
        ffi.get("cast")
    }

    fn bind_ffi_fn(
        cast: &Function,
        table: &Table,
        name: &str,
        ctype: &str,
        ptr: *mut c_void,
    ) -> Result<()> {
        let value: mlua::Value = cast.call((ctype, LightUserData(ptr)))?;
        table.set(name, value)
    }

    fn open_unicode(lua: &Lua, (): ()) -> Result<Table> {
        let cast = begin_ffi_cast(lua, &[])?;
        let table = lua.create_table_with_capacity(0, 4)?;
        bind_ffi_fn(
            &cast,
            &table,
            "grapheme_end",
            "int (*)(const char *, int, int)",
            unicode_impl::grapheme_end_utf8 as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "to_upper_case",
            "char * (*)(const char *, char **)",
            unicode_impl::to_upper as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "to_lower_case",
            "char * (*)(const char *, char **)",
            unicode_impl::to_lower as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "to_fold_case",
            "char * (*)(const char *, char **)",
            unicode_impl::to_fold_case as *mut c_void,
        )?;
        Ok(table)
    }

    fn open_re(lua: &Lua, (): ()) -> Result<Table> {
        let cast = begin_ffi_cast(lua, &["agi_re_match", "u32regex"])?;
        let table = lua.create_table_with_capacity(0, 9)?;
        bind_ffi_fn(
            &cast,
            &table,
            "search",
            "int * (*)(u32regex&, const char *, size_t, size_t)",
            re_impl::regex_search as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "search_buf",
            "int (*)(u32regex&, const char *, size_t, size_t, int *)",
            re_impl::regex_search_buf as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "match",
            "agi_re_match * (*)(u32regex&, const char *, size_t, int)",
            re_impl::regex_match as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "get_match",
            "int * (*)(agi_re_match&, size_t)",
            re_impl::regex_get_match as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "replace",
            "char * (*)(u32regex&, const char *, const char *, size_t, int)",
            re_impl::regex_replace as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "replace_buf",
            "const char * (*)(u32regex&, const char *, const char *, size_t, int, size_t *)",
            re_impl::regex_replace_buf as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "compile",
            "u32regex * (*)(const char *, int, char **)",
            re_impl::regex_compile as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "get_flags",
            "const agi_re_flag * (*)()",
            re_impl::regex_flags as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "match_free",
            "void (*)(agi_re_match *)",
            re_impl::match_free as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "regex_free",
            "void (*)(u32regex *)",
            re_impl::regex_free as *mut c_void,
        )?;
        Ok(table)
    }

    fn open_lfs(lua: &Lua, (): ()) -> Result<Table> {
        let cast = begin_ffi_cast(lua, &["DirectoryIterator"])?;
        let table = lua.create_table_with_capacity(0, 12)?;
        bind_ffi_fn(
            &cast,
            &table,
            "chdir",
            "bool (*)(const char *, char **)",
            lfs_impl::lfs_chdir as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "currentdir",
            "char * (*)(char **)",
            lfs_impl::lfs_currentdir as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "mkdir",
            "bool (*)(const char *, char **)",
            lfs_impl::lfs_mkdir as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "rmdir",
            "bool (*)(const char *, char **)",
            lfs_impl::lfs_rmdir as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "touch",
            "bool (*)(const char *, char **)",
            lfs_impl::lfs_touch as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "get_mtime",
            "long long (*)(const char *, char **)",
            lfs_impl::lfs_get_mtime as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "get_mode",
            "char * (*)(const char *, char **)",
            lfs_impl::lfs_get_mode as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "get_size",
            "unsigned long long (*)(const char *, char **)",
            lfs_impl::lfs_get_size as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "dir_new",
            "DirectoryIterator * (*)(const char *, char **)",
            lfs_impl::lfs_dir_new as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "dir_free",
            "void (*)(DirectoryIterator *)",
            lfs_impl::lfs_dir_free as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "dir_next",
            "char * (*)(DirectoryIterator &, char **)",
            lfs_impl::lfs_dir_next as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "dir_close",
            "void (*)(DirectoryIterator &)",
            lfs_impl::lfs_dir_close as *mut c_void,
        )?;
        Ok(table)
    }

    /// Registers `aegisub.__re_impl`, `aegisub.__unicode_impl`, `aegisub.__lfs_impl`, `lpeg`, and `luabins`
    /// in `package.preload`.
    pub fn preload_natives(lua: &Lua) -> Result<()> {
        let package: Table = lua.globals().get("package")?;
        let preload: Table = package.get("preload")?;
        preload.set("aegisub.__re_impl", lua.create_function(open_re)?)?;
        preload.set("aegisub.__unicode_impl", lua.create_function(open_unicode)?)?;
        preload.set("aegisub.__lfs_impl", lua.create_function(open_lfs)?)?;
        // SAFETY: `luaopen_lpeg` and `luaopen_luabins` follow the standard Lua 5.1 C module ABI.
        let lpeg = unsafe { lua.create_c_function(luaopen_lpeg as ffi::lua_CFunction) }?;
        // SAFETY: `luaopen_luabins` follows the standard Lua 5.1 C module ABI.
        let luabins = unsafe { lua.create_c_function(luaopen_luabins as ffi::lua_CFunction) }?;
        preload.set("lpeg", lpeg)?;
        preload.set("luabins", luabins)?;
        Ok(())
    }

    fn take_utf8_paths_on_windows(lua: &Lua) -> Result<()> {
        const NAME: &str = "unicode-monkeypatch";
        lua.load(include_str!(
            "../../../Automation/automation/Include/unicode-monkeypatch.lua"
        ))
        .set_name(format!("={NAME}.lua"))
        .exec()?;
        let package: Table = lua.globals().get("package")?;
        let loaded: Table = package.get("loaded")?;
        loaded.set(NAME, true)
    }

    /// Creates a full LuaJIT state with all standard libraries (including `ffi` and `debug`)
    /// and Aegisub native preloads installed. On Windows, `io.open`, `os.rename`, `os.remove` and
    /// `os.execute` take UTF-8.
    pub fn new_lua() -> Result<Lua> {
        // SAFETY: Aegisub automation scripts require `ffi` and `debug` inside the isolated helper subprocess.
        let lua = unsafe { Lua::unsafe_new_with(StdLib::ALL, LuaOptions::default()) };
        preload_natives(&lua)?;
        if cfg!(windows) {
            take_utf8_paths_on_windows(&lua)?;
        }
        Ok(lua)
    }

    /// Creates a sandboxed LuaJIT state for `RunNodes` with only `base`, `string`, `table`, `math`, and `bit`
    /// and a locked string metatable so scripts cannot reach the shared string library through `getmetatable("")`.
    pub fn new_sandboxed_lua() -> Result<Lua> {
        let libs = StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::BIT;
        let lua = Lua::new_with(libs, LuaOptions::default())?;
        // SAFETY: Sets `getmetatable("").__metatable = false` directly on LuaJIT's string metatable.
        unsafe {
            lua.exec_raw::<()>((), |state| {
                ffi::lua_pushlstring(state, c"".as_ptr(), 0);
                if ffi::lua_getmetatable(state, -1) != 0 {
                    ffi::lua_pushboolean(state, 0);
                    ffi::lua_setfield(state, -2, c"__metatable".as_ptr());
                    ffi::lua_pop(state, 1);
                }
                ffi::lua_pop(state, 1);
            })?;
        }
        Ok(lua)
    }

    unsafe extern "C" fn clipboard_get() -> *mut std::ffi::c_char {
        let backend = crate::CLIPBOARD_BACKEND.read().ok().and_then(|g| g.clone());
        let Some(backend) = backend else {
            return std::ptr::null_mut();
        };
        let Some(text) = backend.get() else {
            return std::ptr::null_mut();
        };
        if text.is_empty() {
            return std::ptr::null_mut();
        }
        crate::c_alloc::dup_str(&text)
    }

    unsafe extern "C" fn clipboard_set(ptr: *const std::ffi::c_char) -> bool {
        let backend = crate::CLIPBOARD_BACKEND.read().ok().and_then(|g| g.clone());
        let Some(backend) = backend else {
            return false;
        };
        let text = if ptr.is_null() {
            std::borrow::Cow::Borrowed("")
        } else {
            // SAFETY: Lua's `aegisub.clipboard.set` passes a NUL-terminated UTF-8 C string.
            unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy()
        };
        backend.set(&text)
    }

    /// Creates the `{ get, set }` FFI table returned by `aegisub.__init_clipboard()`.
    pub fn create_clipboard_table(lua: &Lua) -> Result<Table> {
        let cast = begin_ffi_cast(lua, &[])?;
        let table = lua.create_table_with_capacity(0, 2)?;
        bind_ffi_fn(
            &cast,
            &table,
            "get",
            "char *(*)()",
            clipboard_get as *mut c_void,
        )?;
        bind_ffi_fn(
            &cast,
            &table,
            "set",
            "bool (*)(const char *)",
            clipboard_set as *mut c_void,
        )?;
        Ok(table)
    }

    unsafe extern "C" fn atomic_load_u32(ptr: *const c_void) -> u32 {
        if ptr.is_null() {
            return 0;
        }
        // SAFETY: Caller passes a live, aligned `AtomicU32::as_ptr()` valid for the call.
        unsafe { std::sync::atomic::AtomicU32::from_ptr(ptr.cast_mut().cast::<u32>()) }
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Returns an `extern "C"` function pointer (`uint32_t (*)(const void *)`) that atomically
    /// loads a `u32` from an `AtomicU32` pointer with `Acquire` ordering.
    pub fn atomic_load_u32_ptr() -> *mut c_void {
        atomic_load_u32 as *mut c_void
    }

    /// Returns a formatted stack traceback using LuaJIT's `debug.traceback` (or `luaL_traceback` equivalent).
    pub fn traceback_string(lua: &Lua, message: &str, level: i32) -> String {
        if let Ok(debug) = lua.globals().get::<Table>("debug")
            && let Ok(tb) = debug.get::<Function>("traceback")
            && let Ok(text) = tb.call::<String>((message, level))
        {
            return text;
        }
        message.to_owned()
    }
}

#[cfg(feature = "vcpkg")]
pub use runtime::*;
#[cfg(feature = "vcpkg")]
pub use subs_ffi::{
    ByteRange, DialogueLuaView, FastDialogueSlots, FastInfoSlots, FastStyleSlots, FastSubsBackend,
    FastSubsItem, FastSubsScratch, RawDialogueScratch, RawStyleField, RawStyleScratch,
    StyleLuaView, create_fast_subs_userdata, push_dialogue_table, push_info_table,
    push_style_table, try_read_plain_dialogue_table, try_read_plain_style_table,
};

#[cfg(test)]
mod tests {
    use super::unicode_impl::{fold_case_str, grapheme_end_bytes};

    #[test]
    fn grapheme_and_fold_case_basics() {
        let flag = "🇯🇵a";
        assert_eq!(grapheme_end_bytes(flag.as_bytes(), 0), 8);
        assert_eq!(grapheme_end_bytes(flag.as_bytes(), 8), 9);
        assert_eq!(fold_case_str("Straße"), "strasse");
        assert_eq!(fold_case_str("GROẞ"), "gross");
        assert_eq!(fold_case_str("ΌΣ"), "όσ");
    }
}
