---
status: superseded
superseded_by: 0040
---

# Advance Qt and explicitly retire Windows 10 later

Superseded by [ADR 0040](0040-the-app-is-rust-on-gpui.md) on 2026-12-10 (GPUI on Linux and Windows, Q1129).

In the live planning session on 2026-09-27, altqx chose “Advance Qt; explicitly retire Windows 10 later” for [the platform-policy decision](https://github.com/altqx/hikari/issues/37), accepting Qt 6.11.2 now and Qt 6.12 stable after publication and qualification, then future Qt advancement. Because [Qt identifies 6.12 as its last Windows 10 version](https://doc.qt.io/qt-6/supported-platforms.html), Windows 10 remains initially first-class until an explicit later retirement decision and notice, with no invented date, shared Qt ceiling or separate maintenance branch as the default. The [platform policy](../platform-policy.md) preserves Windows 11, current Ubuntu LTS and Fedora as future first-class targets and a possible macOS path, and requires named maintenance responsibility and release qualification without assuming paid Qt support or free extended-LTS patches.

**Note (2026-10-30):** the build moved to Qt 6.12.0 LTS after qualification ([#527](https://github.com/altqx/hikari/issues/527)). The 6.11.2 kit stays restorable for rollback.

**Note (2026-12-05):** the build moved to the Qt 6.12.1 patch release (owner Q1098, [#1674](https://github.com/altqx/hikari/issues/1674)). It carries the fix for the 6.12.0 render-thread crash ([#1260](https://github.com/altqx/hikari/issues/1260), QTBUG-151670), so the scene-graph workaround from #1265 is gone. Going back to 6.12.0 is a revert of that change.

**Note (2026-12-26):** for `v0.1.0-rc.1` on Rust/GPUI ([ADR 0040](0040-the-app-is-rust-on-gpui.md)), altqx expanded release packaging to include **Windows arm64** (Windows 11 ARM64, build 22000+) and **Linux arm64** (`aarch64`, AlmaLinux 9 glibc 2.34 floor) alongside Windows x64 and Linux x64 ([#1655](https://github.com/altqx/hikari/issues/1655)). macOS x64 and macOS arm64 remain deferred to [#2775](https://github.com/altqx/hikari/issues/2775).
