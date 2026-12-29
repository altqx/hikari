# Thirdparty

Third-party C/C++ sources compiled directly by Rust `build.rs` scripts from this tree. Every other native C/C++ dependency comes from vcpkg (`vcpkg.json`, `ports/`, `tools/sdk/provision-vcpkg.py`).

| Directory | Built by | Why it is vendored |
|---|---|---|
| `luabins` | `src/luajit/build.rs` | Three small fixes for modern LuaJIT (`luaL_reg` → `luaL_Reg`, `LUA_LIB`, `LUAI_BITSINT`); upstream is unmaintained |
| `DependencyControl` | `src/lua-helper/build.rs` | The native modules (`BadMutex`, `PreciseTimer`, `DownloadManager`) the Automation 4 tree loads. One local change to keep on a re-sync: `threaded-libcurl/Downloader.cpp` uses the system's CA bundle on Linux |
| `SubInspector` | `src/lua-helper/build.rs` (Linux) | The v0.5.1 release (MIT) whose prebuilt DLL the Automation 4 tree ships for Windows; Linux builds it from these unchanged sources. Origin, commit and hashes in its [README](SubInspector/README.md) |
| `ILL-clipper2` | `src/lua-helper/build.rs` | ILL's C wrapper around Clipper2, which ILL's `clipper2` module loads through FFI; ILL ships only a Windows DLL. Origin and hashes in its [README](ILL-clipper2/README.md) |
