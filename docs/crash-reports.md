# Crash, freeze and issue reports

CR1 ([#452](https://github.com/altqx/hikari/issues/452)). Departure: CR1-crash-reports ([compatibility-decisions.md](compatibility-decisions.md)).

Nothing leaves the machine until you press **Send report** or **Open GitHub issue** (or turn on **Always send crash reports**). What would go is shown first, in full.

## What is recorded

- **A crash.** A signal handler (Linux) or an unhandled-exception filter (Windows) writes `crash-record.txt` to the cache folder. The handler is always installed.
- **A Rust panic** that no bridge guard catches (ADR 0038). The panic hook writes `crash-record.txt` with the stack at the panic, type `RUST_PANIC` and mechanism `panic`, then aborts. The panic's message goes to stderr only, never into the record. A panic inside a bridge guard isn't a crash: C++ gets it back as an error.
- **A freeze.** A watchdog thread checks every second that the window still answers. After 10 seconds without an answer it records the main thread's stack in `hang-record.txt` (Linux: a signal to the main thread; Windows: the thread suspended for a moment and its stack walked). The record is rewritten every 5 seconds while the window stays stuck. If the window answers again, the record is removed and the freeze is offered as a notice. Each record also says what the machine did meanwhile: the CPU time the frozen thread used, and on Linux the load per CPU and the time tasks stalled on memory (where `/proc/pressure/memory` exists), on Windows the percent of memory in use. From these it is `busy` (the thread ran for half the freeze or more), `starved` (it ran under a fifth while the machine was short of CPU or memory) or `blocked`.
- **The Log's last lines.** Every Log entry is scrubbed as it comes, and the last 200 lines (64 KB at most, each line cut at 1,000 characters) are kept in `reports/log-tail.txt`, so the next start has the Log of a run that crashed. The `reports` folder in the cache folder is readable by your account only. A freeze report on its way when the program closes is kept there (`crash-report-sending.json`) until an answer comes, and offered again at the next start.

A record holds the error (the signal, the Windows exception, `RUST_PANIC` or `APP_HANG`, how long, whether it came before the window's first frame, and for a freeze the numbers above), the version and up to 32 frames, each a module name and an offset. A module is named only when it is one of the program's files or the system's; any other module is `other`. A named module's frames also hold where it was loaded and its debug id: the GNU build-id (Linux) or the GUID and age of its PDB (Windows), in the form PostHog matches uploaded symbols by.

## The report

The start after a crash, or after the program was closed while frozen, turns the record into a report, kept in `reports/crash-report.json` until it is answered:

- the record;
- the system: version, channel, package, OS and its version, architecture, Qt version, screens and scale, the layout preset, the windows: each window's number of tabs and which was active. The report's text names the system as people know it: the distribution and its version with the Linux kernel's version ("Omarchy 4.0.0.r7433.g64833fa (Linux 7.2)"), or the Windows edition; the sent properties keep the OS id and version;
- a settings summary: ids and values from a fixed list (theme, language, renderer, player, autosave, usage data and so on), never a folder, font or name;
- the last 200 Log lines.

Before a Log line goes into a report:

| In the Log | In the report |
|---|---|
| a name of a file that is open (subtitles, video, audio, keyframes), or any other file name | `file1.ass`, `file2.mkv`… (the extension kept, numbered in order of first use) |
| a quoted font name | `‹font›` |
| quoted text, or the text of a Line of an open file | `‹text›` |
| a path | `‹folder›` |

`crash_report_tests` (`noSubtitleTextPathOrFileName`, `scrubberRules`) checks these rules.

## The windows

- **HikariSub closed unexpectedly** (or **HikariSub stopped responding**, for a freeze it was closed in) opens at the first start after it, over Home. Your work holds PU1's crash offer: Restore session and Autosaves…. A note (optional, up to 4,000 characters) goes in as typed. What the report contains expands to the whole report as it will be sent, with Copy.
- **Report a freeze**: the freeze notice's Report… opens the same report for a freeze the window came back from.
- **Send report** sends it once to PostHog (below). **Open GitHub issue** opens a new Bug issue with the same text, the note as What happened; a report too long for a link (about 8000 characters) goes to the clipboard and the Bug form opens with only its title filled in. If no browser opens, the issue goes to the clipboard and the window stays open. **Don't send**, Esc and × drop the record and send nothing.
- **Always send crash reports** (in the window, and in Settings > Updates and privacy > Privacy, shown only in builds with the PostHog key; off by default) sends the report, without a note, at the start after a crash and when the window comes back from a freeze. No window opens; a notice says it was sent, with Show report.
- A report that could not be sent stays for the next start. Nothing retries in the background.

**Help › Report an issue** (and About's Report an issue) is a form for a Bug, a Feature request or a Question. Its fields are the issue forms' in `.github/ISSUE_TEMPLATE` (bug.yml, feature.yml, question.yml), so **Open on GitHub** fills the matching form in the browser. System and settings always go; for a bug the Log excerpt and a screenshot of the window are ticked and can be unticked, and the subtitle file goes only when ticked. The Log excerpt and the subtitle file are the ones from when the form opened. A link cannot carry the screenshot or the file, so Finish on GitHub offers them to drag in: the screenshot (PNG) with Copy image and Show file, the subtitle file as a `.zip` with Show file. Both stay in the cache folder (`reports/issue`) until the form closes (Done, Esc or ×). **Copy** puts the issue on the clipboard as Markdown. The app sends nothing.

## What is sent

Send report posts to PostHog's `/batch/`, through our own proxy at `https://i.hikarisub.org` (no IP addresses or logs kept), with AN1's client ([analytics.md](analytics.md)):

- With usage data on, AN1 already sent the record alone as `$exception` at the start; Send report adds only `crash_report` (the note, the Log lines, the settings summary), linked to it by `report_id`. Turning usage data off drops what it had queued, so Send report then sends the record again.
- With usage data off (or `DO_NOT_TRACK`), Send report sends both, under a one-off random id: pressing it is consent for that one report. No install id is made or kept.

With AI on, every report also carries the AI component's version and those of its Bun and provider libraries (the `ai_*` properties in [analytics.md](analytics.md)), and the report's System lines list them.

**A rolled-back AI component** ([ADR 0031](adr/0031-the-ai-sidecar-updates-on-its-own.md)) sends a `crash_report` of kind `ai_component` at once, only with **Always send crash reports** on: the system, the settings summary, the windows, the `ai_*` versions now running, `ai_failed_version` and `ai_failure` (`initialize` or `crashed`). It has no Log lines and no note, and no window opens; Settings › AI › AI components says it was sent.

Only release builds carry the PostHog key; without it the window has no Send report, and Open GitHub issue still works.

## Symbols and symbolize.py

Release packages carry no debug info. Package CI builds with `HIKARI_DEBUG_SYMBOLS=ON` and keeps the symbols as release assets of their own:

- `hikarisub-symbols-<version>-linux-x86_64.tar.xz`: each ELF file's debug info, split out by `packaging/linux/make-packages.sh` (`<path>.debug`, and under `.build-id/`);
- `HikariSub-<version>-windows-x64-symbols.zip`: each module the build has a PDB for, beside its PDB.

The release workflow uploads both to PostHog's error tracking with `tools/crash/posthog_symbols.py` (secret `HIKARI_POSTHOG_SYMBOLS_KEY`), so a release's `$exception` shows functions and lines there. A failed upload is a warning; the release still goes out. The tool does what `posthog-cli` cannot: it takes PDBs, and fits `hikarisub.debug` under PostHog's 100 MB per symbol set and the 512 MiB its symbolicator unpacks. `tools/crash/dwarf_reduce` (Rust; the release step builds it with `cargo`) keeps only the DWARF the symbolicator reads: each unit, its functions and inlined calls with their names, ranges and call sites, and the line tables. Types, variables and parameters go, and so do location lists, macros and the address and name indexes. Functions and inlined calls whose code the linker dropped go too, unless code that is left takes its name from them. `.debug_str` and `.debug_ranges` then hold only what is still used. The symbolicator's lookup table from the reduced copy is byte for byte the one from the full file (`cargo test --manifest-path tools/crash/dwarf_reduce/Cargo.toml` checks this on small C++ and Rust programs). In December 2026 the app's copy unpacked to 337 MB and packed to 48 MB with zstd -19. The build-id stays the same. The symbols archive on the release page keeps the full DWARF. A symbol set PostHog already has under that debug id is not packed or uploaded again. Anything still too big is skipped: as an error for `hikarisub.debug` and `HikariSub.pdb`, as a warning for the rest. A release dry run fails when main's latest `hikarisub.debug` packs above 90 MB. Every upload and dry run, package CI's included, warns when `hikarisub.debug` or `HikariSub.pdb` reaches 85 % of either limit.

Qt's frames resolve too. `tools/crash/qt_symbols.py` downloads Qt's debug-information archives for the Qt build we ship (pinned by length and SHA-256 in `tools/crash/qt-symbols.lock.json`, from the Qt online repository), and keeps the debug file of each Qt library and plugin a package carries:

- Linux: the `.debug` file with the same build-id as the library in the tar.gz;
- Windows: the PDB with the same GUID as the DLL in the zip, beside that DLL.

Those go up the same way, once per Qt build. When Qt changes, regenerate the lock for the new version; `crash_tools` fails until its Qt version matches `cmake/locks`. The libraries vcpkg builds (libass, ffms2…) are linked into `hikarisub` and `HikariSub.exe` without debug info, so their frames get at most a function name from the program's symbol table, and no line. Frames in system libraries, and in Qt's prebuilt FFmpeg and ICU, stay unresolved. Events from 0.1.0-beta.1 never resolve: they carry no debug ids.

`tools/crash/symbolize.py` turns a report's frames into functions and lines:

```
tools/crash/symbolize.py REPORT [--symbols DIR] [--version V]
```

REPORT is a crash record, a report as the window shows it or an issue carries it, or the `$exception` event from PostHog (JSON). Without `--symbols` it downloads the version's symbol asset with `gh` into `~/.cache/hikari-symbols/`. It uses `llvm-symbolizer` (both platforms; Windows modules need it), else `addr2line`.

Each package CI run crashes its payload on purpose, once in C++ (`HIKARISUB_CRASH_TEST=segv`) and once in Rust (`rust-panic`), and checks that each record symbolizes with the symbols it made, down to the function that crashed; the records and the output are in the run's evidence artifact. With `HIKARI_DEBUG_SYMBOLS` the Rust code is built with full debug info, which goes into the same symbol files as the C++. `dwarf-reduce`'s tests check that a reduced Rust binary gives PostHog the same symcache as the full one.

## For developers

- `HIKARISUB_CRASH_TEST=segv`, `abort` or `rust-panic` (a panic outside every bridge guard) crashes once the handler is in; `hang` freezes the window for 15 seconds, 3 seconds after it is up. The record's path goes to stderr.
- `HIKARISUB_HANG_WATCHDOG_MS=<ms>`: another freeze threshold; `0` turns the watchdog off.
- Code: `src/app/crash_record.cpp` (the record), `hang_watchdog.cpp`, `crash_report.cpp` (the report, the scrubber, the GitHub issue), `crash_reports.cpp` (what the windows do), `src/ui/CrashReportWindow.qml`, `src/ui/ReportIssueWindow.qml`.
- Tests: `crash_report_tests` (against a fake endpoint on the loopback, and `hikari_crash_probe` for real crashes and freezes).
