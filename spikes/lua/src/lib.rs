pub mod host;
pub mod native;
pub mod trampoline;
pub mod unwind_suite;

#[cfg(has_lua_cmodules)]
unsafe extern "C-unwind" {
    pub fn luaopen_lpeg(state: *mut mlua::ffi::lua_State) -> i32;
    pub fn luaopen_luabins(state: *mut mlua::ffi::lua_State) -> i32;
}

#[cfg(has_lua_cmodules)]
pub fn preload_c_modules(lua: &mlua::Lua) -> mlua::Result<()> {
    // SAFETY: mlua runs this on the active LuaJIT state with balanced stack pops.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            mlua::ffi::lua_getglobal(state, c"package".as_ptr());
            mlua::ffi::lua_getfield(state, -1, c"preload".as_ptr());
            mlua::ffi::lua_pushcfunction(state, luaopen_lpeg);
            mlua::ffi::lua_setfield(state, -2, c"lpeg".as_ptr());
            mlua::ffi::lua_pushcfunction(state, luaopen_luabins);
            mlua::ffi::lua_setfield(state, -2, c"luabins".as_ptr());
            mlua::ffi::lua_pop(state, 2);
        })
    }
}
