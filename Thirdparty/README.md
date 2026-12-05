# Thirdparty

Third-party sources the build compiles from this tree. Every other dependency
comes from vcpkg (`vcpkg.json`, `ports/`).

| Directory | Built by | Why it is vendored |
|---|---|---|
| `luabins` | `src/helpers/lua` | Three small fixes for modern LuaJIT (`luaL_reg` → `luaL_Reg`, `LUA_LIB`, `LUAI_BITSINT`); upstream is unmaintained |
| `DependencyControl` | `src/helpers/lua` | The native modules (BadMutex, PreciseTimer, DownloadManager) the automation tree loads |
| `SubInspector` | `src/helpers/lua` (Linux) | The v0.5.1 release (MIT) whose prebuilt DLL the automation tree ships for Windows; Linux builds it from these unchanged sources. Origin, commit and hashes in its [README](SubInspector/README.md) |
| `ILL-clipper2` | `src/helpers/lua` | ILL's C wrapper around Clipper2, which ILL's `clipper2` module loads through FFI; ILL ships only a Windows DLL. Origin and hashes in its [README](ILL-clipper2/README.md) |
| `corrosion` | `rust/` | Corrosion v0.6.1's CMake modules, which build the Rust workspace; vendored so a configure needs no network. Origin and hashes in its [README](corrosion/README.md) |
| `BaseClasses` | `src/backends/directshow` (Windows) | DirectShow base classes from the Windows SDK samples, locally patched |
