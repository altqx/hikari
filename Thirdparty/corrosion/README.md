# Corrosion

The CMake modules of [Corrosion](https://github.com/corrosion-rs/corrosion) v0.6.1 (MIT, see `LICENSE`), unchanged.
`rust/CMakeLists.txt` includes them to build the Rust workspace's static libraries with cargo. They are vendored
rather than fetched so that a configure needs no network (ADR 0008).

| | |
|---|---|
| Tag | `v0.6.1`, commit `1499b14e4906a2890f5cee1547c8848db261753d` |
| Archive | `https://github.com/corrosion-rs/corrosion/archive/refs/tags/v0.6.1.tar.gz`, SHA-256 `e9e95b1ee2bad52681f347993fb1a5af5cce458c5ce8a2636c9e476e4babf8e3` |
| `cmake/Corrosion.cmake` | SHA-256 `2f43b2702d48b33ced6fc4fe3168f4b5883aa5b27386aaa817e83ecd11f2fe7a` |
| `cmake/CorrosionGenerator.cmake` | SHA-256 `57b82d61d48cc63d39e6024088cc8813540e6afdd5a1f5a7c5f26a688e05f4e2` |
| `cmake/FindRust.cmake` | SHA-256 `b0df87ddcc1141933407865632080ebe11372a1e57cedc5aaf9fac5e500e9566` |
| `LICENSE` | SHA-256 `c6e324629de10a776e32323be52c33581ad3eb5efdcfa2d7024edf3c463ce71d` |

To move the pin, replace the three modules and `LICENSE` from the new tag's archive and update this table.
`corrosion_add_cxxbridge` is not used: it installs `cxxbridge-cmd` from crates.io at build time. Bridge crates run
`cxx-build` in their `build.rs` instead.
