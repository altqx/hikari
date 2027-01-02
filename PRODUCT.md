# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

HikariSub is a native desktop application for Windows and Linux, written in Rust on GPUI. `web` is the nearest value this file's schema allows; no web, iOS or Android rules apply.

## Users

Experienced fansubbers, used to Aegisub, who time, translate, typeset, make karaoke and mux MKV files. They work for hours in one file with the video, audio, Line editor and Grid in view, mostly from the keyboard.

Newcomers to subtitling are the second audience. When the two conflict, the experienced user wins; newcomers get help from Simple mode and the user guide.

## Product Purpose

One editor for the whole subtitle job, from a raw script to a muxed release. It succeeds when the user stays in the document and never loses work.

## Operating Context

- ASS, SRT and other subtitle files, `.hss` source files, video, audio, fonts and Lua automation scripts.
- Folders opened as Projects, often shared through Git.
- Several windows and displays, each with its own tabs, panels, video and audio.

## Capabilities and Constraints

- Subtitle files round-trip without unasked changes.
- Aegisub scripts, hotkeys and habits carry over; departures are recorded in `docs/compatibility-decisions.md`.
- Domain terms come from `CONTEXT.md`.
- User-facing text lives in Fluent files under `i18n/`, and every layout works right to left.

## Brand Commitments

- The name is HikariSub.
- The visual language is Quiet: `docs/adr/0033-quiet-visual-language.md` and `docs/ux/visual-language.md`.

## Product Principles

1. The document stays in reach. A tool that reads or changes lines doesn't block them.
2. Undo before asking. Ask only when work can be lost for good, a file outside the document changes, or security is at stake.
3. Edit in place, next to the thing being edited.
4. Density and speed serve the experienced user.
5. Nothing fails silently.

## Accessibility & Inclusion

Every action works from the keyboard and reads correctly in a screen reader. High-contrast themes and right-to-left layouts are supported.
