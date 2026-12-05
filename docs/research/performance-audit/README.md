# beta.7 performance and memory audit

The audit behind [#1671](https://github.com/altqx/hikari/issues/1671), carried out on 2026-12-05 against `c0a3032e0`, which is v0.1.0-beta.6. Every file is a read-only code reading. Nothing was built or run, so every cost here is a formula or a call count. The harness in PERF-0 ([#1675](https://github.com/altqx/hikari/issues/1675)) takes the real numbers before any change.

The primary-source research note is [`../performance-and-memory.md`](../performance-and-memory.md).

## Files

| File | Covers |
|---|---|
| [plan.md](plan.md) | The merged plan: 19 themes, the ranked list, cards PERF-0 to PERF-14, Rust now, the bugs, and decisions D1–D23 |
| [CORE.md](CORE.md) | The Document, its parsing, saving, undo and commands |
| [VIDEO.md](VIDEO.md) | Video providers, libass rendering, frame conversion and the visual tools |
| [AUDIO.md](AUDIO.md) | Audio providers, the waveform and spectrum, playback and karaoke timing |
| [GRID.md](GRID.md) | The Grid, the edit box, spell check and find |
| [SHELL.md](SHELL.md) | The QML shell, docking, panels, icons and startup |
| [APP.md](APP.md) | `src/app`: the startup order, controllers, autosave and telemetry |
| [AUTO.md](AUTO.md) | The Lua runtime, macros, the karaoke templater and the plugin host |
| [FX.md](FX.md) | Node effects, typesetting tools, motion data and fonts |
| [XCUT.md](XCUT.md) | Build flags, allocators, threads, backends and the harness proposal |
| [SETTINGS.md](SETTINGS.md) | Every user setting and whether a change applies |
| [OVERLAY.md](OVERLAY.md) | The lag when dragging or hovering a visual tool |
| [TABS.md](TABS.md) | The lag when switching Document tabs |
| [AI.md](AI.md), [API.md](API.md), [TOOLS.md](TOOLS.md), [QMLKIT.md](QMLKIT.md), [LUALIB.md](LUALIB.md), [FILES.md](FILES.md) | Coverage audits of the 741 files no earlier file mentioned |

## Decisions

The owner answered the plan's decisions on 2026-12-05. They are recorded as comments on #1671:
- D1–D5 are Q1039–Q1043.
- D6.1–D6.8 are Q1044–Q1051.
- D7–D23 are Q1052–Q1068, in order.
- Q1069 filed the bug cards.
- Q1085–Q1093 cover the coverage audits.

Where the plan and an answer differ, the answer wins:
- **Q1039:** all of the PERF cards ship in beta.7, including the steps the plan marks "later".
- **Q1042:** the #1265 scene-graph workaround is not kept. The crash gets a real fix, tracked as [#1674](https://github.com/altqx/hikari/issues/1674).

The Rust-first rule (Q1070–Q1084) is on [#1311](https://github.com/altqx/hikari/issues/1311). It changes the plan's "Rust now" section. New and reworked modules are written in Rust, after the foundation lands ([#1690](https://github.com/altqx/hikari/issues/1690)).

## Cards

The tracker is [#1673](https://github.com/altqx/hikari/issues/1673).
- PERF-0 to PERF-14 are #1675–#1689.
- PERF-15 is #1700, and PERF-16 to PERF-21 are #1702–#1707.
- The bugs are #1691–#1697, #1699, #1701, #1708 and #1709.
- The settings card is #1698.
