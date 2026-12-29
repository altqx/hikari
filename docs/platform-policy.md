# Platform support

**Accepted 2026-09-27** in [the platform-policy decision](https://github.com/altqx/hikari/issues/37), whose Qt baseline [ADR 0040](adr/0040-the-app-is-rust-on-gpui.md) superseded. This specification sets release requirements and does not assert that any platform qualification has passed.

## Supported platforms and Windows 10 retirement

Windows 10 x64 remains an **initial first-class target**, alongside Windows 11 x64, Windows 11 arm64, current Ubuntu LTS (x64 and arm64) and Fedora (x64 and arm64). Windows 11 (x64 and arm64), current Ubuntu LTS and Fedora remain the intended first-class targets. Each release must identify the exact operating-system versions, architectures, compiler/SDK revisions and Linux runtime requirements it qualifies; these names do not promise every compiler, older distro or architecture combination.

Starting with `v0.1.0-rc.1` ([#1655](https://github.com/altqx/hikari/issues/1655), owner decision 2026-12-26), official releases ship **Windows arm64** and **Linux arm64** packages alongside Windows x64 and Linux x64:

- **Windows arm64:** Windows 11 ARM64 (build 22000+, `windows-11-arm`, vcpkg triplet `arm64-hikari-windows-release`, Rust target `aarch64-pc-windows-msvc`), packaged as NSIS installer (`HikariSub-<V>-windows-arm64-setup.exe`), portable zip (`HikariSub-<V>-windows-arm64.zip`), PDB symbols archive, and native `windows-arm64` AI sidecar runtime. Bundled MKVToolNix uses the upstream x64 release under Windows 11 Prism emulation.
- **Linux arm64 (`aarch64`):** AlmaLinux 9 floor (glibc 2.34, `ubuntu-24.04-arm`, vcpkg triplet `arm64-hikari-linux-release`, Rust target `aarch64-unknown-linux-gnu`), packaged as `.tar.gz`, AppImage + `.zsync`, `.deb` (`arm64`), `.rpm` (`aarch64`), Flatpak (`aarch64`), debug symbols archive, and native `linux-arm64` AI sidecar runtime.
- **macOS (x64 and arm64):** deferred to [#2775](https://github.com/altqx/hikari/issues/2775); not part of `v0.1.0-rc.1`.

**Before a release drops Windows 10, record an explicit Windows 10 retirement decision and publish a notice** identifying the final supported HikariSub version, the support boundary and users' migration options. No retirement date or notice period has been chosen. Windows 10 retains its initial support obligations until that explicit change; a failed or unverified build cannot silently retain a supported label.

This supersedes any interpretation that Windows 10 must indefinitely receive every future mainline release. Holding a dependency back for Windows 10 and a separate Windows 10 maintenance branch are not defaults; either would require another explicit decision. Preserve portable boundaries and a possible macOS port. Initial Windows/Linux delivery does not wait for macOS, and decisions must not block a later port.

## Maintenance

The release owner must name a maintainer responsible for dependency advisories, public/community patch provenance, backport review, reproducible builds and regressions for every supported line, including Windows 10 until retirement. This document assigns that responsibility requirement, not an unconfirmed person. If necessary fixes or qualified tools become unavailable, expose the gap and obtain an explicit support decision before shipping with an unsupported claim.
