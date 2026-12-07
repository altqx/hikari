# Anonymous usage data

HikariSub sends anonymous usage data to PostHog Cloud EU through our own proxy at `https://i.hikarisub.org` ([PX1 #676](https://github.com/altqx/hikari/issues/676)), which forwards it to PostHog and keeps no IP addresses or logs. There is no fallback to PostHog's own host. This page lists every event and property it can send ([AN1 #404](https://github.com/altqx/hikari/issues/404)). The app's "What is sent" link opens the site's page on it, https://hikarisub.org/en/docs/help/what-is-sent, which follows this one.

## The basics

**It is on by default.** That includes copies updated from an earlier version and settings imported from legacy, which never had this option.

**To turn it off**, use either:
- **Settings > Updates and privacy > Send anonymous usage data**
- **Getting started**, on its Updates and privacy page

Turning it off stops sending at once. It also deletes the events waiting to go and the install id. If you turn it on again, you start with a new id.

**Reset page** on Settings' Updates and privacy page and **Reset all settings…** turn it back on, since on is the default. Reset all also clears the install id, so the next event starts a new one.

**`DO_NOT_TRACK`** set to anything other than `0` in the environment turns sending off for that run. A run started with it set deletes the events waiting to go and keeps the install id. It keeps the crash record too: the report window still opens after a crash, and nothing of it goes until you press Send report ([crash-reports.md](crash-reports.md)).

**Only release packages send.** The PostHog project key is compiled in by the release workflows (`HIKARI_POSTHOG_KEY`). A build without the key queues nothing and sends nothing; the switch still shows. That covers builds from source, forks, CI test builds and tests.

**What identifies you:**
- A random UUID made when the first event is queued (`privacy.usageDataId`). It is not tied to anything else.
- No person profiles are made (`$process_person_profile: false`).
- PostHog does no GeoIP lookup (`$geoip_disable: true`). The proxy does not pass your IP address on, and the project discards client IP addresses.

**Never sent:** file names, paths, subtitle or script text, Style or font names, script names other than the bundled scripts', saved layout names, or anything else you typed. Every property is an id from a closed list, a bucket, a bool, a version or a count. The client checks each event against the table below and drops any that does not match. The tests walk a scripted session and fail on any free text: `analytics_session_tests`, using the check in `tests/support/analytics_endpoint.h`.

## How it is sent

- Events wait in memory and in `analytics-queue.json` in the cache folder, at most 1000 events or 1 MB. Past that, the oldest are dropped.
- They are sent to `POST https://i.hikarisub.org/batch/`, at most 100 at a time:
  - 60 seconds after start, then every 5 minutes
  - once at quit, after the window has closed, waiting at most 2 seconds
- Each batch carries the PostHog project key (`api_key`, the compiled-in `HIKARI_POSTHOG_KEY`, the same for every copy) and the user agent `HikariSub/<version>`.
- A send that fails (no network, a timeout, a 5xx, or a 408 or 429) waits for the next one. There is no retry loop, no waiting in the window, and no error message.
- A batch refused with any other 4xx (a bad key, a batch PostHog will never take) is dropped for good, not retried.

## Properties on every event

| Property | Value |
|---|---|
| `distinct_id` | The install's random UUID |
| `$process_person_profile` | `false` |
| `$geoip_disable` | `true` |
| `$session_id` | A random UUID for each run, never stored |
| `$lib` | `hikarisub` |
| `$lib_version` | The app version, e.g. `0.1.0-beta.1` |

Each event also carries its `timestamp`: when it was queued, in UTC (ISO 8601, to the second).

## Events

### Usage basics

| Event | When | Properties |
|---|---|---|
| `app_started` | The main window's first frame with its saved layout restored | `version`: the app version<br>`channel`: `stable` or `prerelease`<br>`$os`: `windows`, `linux` or `other`<br>`$os_version`: the system's version (`QSysInfo::productVersion`), else `other`<br>`arch`: `x86_64`, `arm64` or `other`<br>`package`: `installer`, `portable`, `appimage`, `deb`, `rpm`, `aur` or `build_tree`<br>`qt_version`: e.g. `6.11.2`<br>`language`: `en`, `ko_KR`, `pl`, `ta` or `th_TH`<br>`theme`: `light`, `dark`, `high_contrast_white` or `high_contrast_black`<br>`theme_follows_system`: bool<br>`layout`: `editing`, `timing`, `translation`, `typesetting`, `karaoke`, `saved` or `custom`<br>`screens`: `1`, `2` or `3+`<br>`scale`: `1x`, `1.25x`, `1.5x`, `2x` or `3x+`<br>`startup_time`: a time bucket<br>With AI on and its component installed: `ai_component_version`, `ai_runtime_version` (Bun), `ai_anthropic_version`, `ai_openai_version` and `ai_google_version`, each a version |
| `app_closed` | Quit | `session_length` (since start, or since sending was turned on): `<1m`, `1-5m`, `5-15m`, `15-60m`, `1-3h` or `3h+`<br>`render_frames_lt8ms`, `render_frames_8_16ms`, `render_frames_16_33ms`, `render_frames_33_66ms`, `render_frames_66_200ms`, `render_frames_200ms_plus`: how many subtitle frames took that long to draw this session, while sending was on |

Time buckets: `<250ms`, `250-500ms`, `0.5-1s`, `1-2s`, `2-5s`, `5-15s`, `15-60s`, `60s+`.

### Feature usage

| Event | When | Properties |
|---|---|---|
| `command_used` | A command runs (see the note below the table) | `command`: the command's hotkey symbol, e.g. `GLOBAL_SAVE_SUBS` or `AUDIO_PLAY`. Only symbols in the hotkey table are sent; an automation macro's hotkey never is.<br>`via`: `key`, or `pointer` (a menu, toolbar or panel button) |
| `panel_opened` | You show a panel (View menu, the panels' menus, Check spelling…) | `panel`: `video`, `audio`, `editor`, `grid`, `reference`, `timing`, `search`, `automation`, `original`, `log`, `styles`, `template` or `spellchecker` |
| `dialog_opened` | A window on the dialog frame opens | `dialog`: one of `about`, `alignToVideo`, `allTagsEdition`, `aspectRatio`, `attachments`, `autosaves`, `columns`, `crashReport`, `credits`, `dummyVideo`, `findFade`, `fontCatalogClashes`, `fontCatalogs`, `fontCollector`, `fontPicker`, `fontsFromSubtitles`, `gettingStarted`, `history`, `hotkeyCapture`, `kanjiTimer`, `karaokeCheck`, `listChooser`, `manageLayouts`, `movePanel`, `reportIssue`, `resample`, `saveLayout`, `scriptInfoOnSave`, `scriptProperties`, `selectLines`, `setNewFps`, `settings`, `settingsImport`, `shapesEdition`, `spellAddedWords`, `styleClashes`, `styleManager`, `trackColour`, `translationShift`, `unsavedChanges`, `updateAvailable`, `videoDetails`, `whatsNew`, or `automation_script` (any script's dialog) |
| `layout_changed` | You choose a layout | `layout`: `editing`, `timing`, `translation`, `typesetting`, `karaoke`, or `saved` (one of your saved layouts; its name is not sent) |
| `getting_started_finished` | Getting started's Finish | `pages_changed`: the pages whose settings Finish changed, from `language`, `import`, `look`, `layout`, `media`, `editing`, `ai`, `updates`. Which values you chose is not sent. The layout step has no setting, so `layout` is not sent today. |
| `getting_started_skipped` | Getting started's Skip | (none) |
| `star_prompt_shown` | The suggestion to star HikariSub on GitHub shows ([star-prompt.md](star-prompt.md)), at most twice ever | (none) |
| `star_prompt_clicked` | Its Star on GitHub | (none) |
| `plugin_feature_used` | A plugin uses a feature made for long or media work | `feature`: `run_macro` (runs one of your Automation macros), `job` (shows a job card), `frames` (reads video frames), `set_keyframes` or `row_marks` (marks Grid rows). Which plugin, which macro and what it marked is not sent. |

Where `command_used` is reported:
- `via: key`: every command a key runs. The shell reports it through `HotkeysController::ran`.
- `via: pointer`: every menu item and button that passes through `Main.hotkeyGesture`, the check for a Shift+click that maps a hotkey.

**Volume:**
- `command_used` goes at most once per command and `via` per session.
- `panel_opened` and `dialog_opened` go at most once per id per session.
- `layout_changed` goes each time, up to 20 per session.
- `plugin_feature_used` goes at most once per `feature` per session.

### Errors and crashes

| Event | When | Properties |
|---|---|---|
| `$exception` | The start after a native crash or a freeze the program was closed in, and a freeze it came back from (CR1) | `$exception_list`: one entry, or for a freeze a second one with the window's render thread (`APP_HANG_RENDER_THREAD`), when the window has one: `type` and `value` (the signal, `SIGSEGV`, `SIGABRT`, `SIGBUS`, `SIGFPE` or `SIGILL`; on Windows the exception's name, e.g. `EXCEPTION_ACCESS_VIOLATION`, else its code `0x…`; `RUST_PANIC` for a Rust panic no bridge guard caught; `APP_HANG` for a freeze), `mechanism` (`{type: signal, seh, panic or watchdog, handled: false}`), `stacktrace` (`{type: raw, frames}`), up to 32 frames of `{platform: native, module, offset}`; a frame in a module with a debug id also has `instruction_addr` and `image_addr`<br>`$debug_images`: one `{code_file, debug_id, image_addr}` per module with a debug id, for PostHog to find its symbols<br>`$exception_level`: `fatal` for a crash or a freeze HikariSub was closed in, `error` for a freeze it came back from<br>`crashed_version`: the version that crashed<br>`report_id`: a random UUID, the same as its `crash_report`'s<br>`freeze_seconds`: how long it froze (a freeze only)<br>`freeze_phase`: `startup` when it froze before the window's first frame, else `running` (a freeze only)<br>`freeze_cpu_ms`: the CPU time the frozen thread used while frozen (a freeze only)<br>`freeze_load`: Linux only, the 1-minute load average when the window answered again, per CPU<br>`freeze_memory_stall_ms`: Linux only, where `/proc/pressure/memory` exists: how long tasks stalled on memory meanwhile<br>`freeze_memory_load`: Windows only, the percent of physical memory in use when the window answered again<br>`freeze_diagnosis`: `busy` when its thread ran for at least half the freeze; `starved` when it ran under a fifth and memory stalls took at least a fifth, the load was at least 1.5 per CPU or memory was at least 90 % in use; else `blocked`<br>`$exception_fingerprint`: for a freeze with a diagnosis, its type, phase, diagnosis and the top frame in HikariSub's own modules (module and offset), e.g. `APP_HANG running blocked hikarisub+0x31c0a8`; a `starved` freeze leaves the frame out<br>`freezes_skipped`, `longest_skipped_seconds`: on a freeze the window came back from, the freezes not sent since the last one sent, and the longest of them |
| `crash_report` | You press Send report on a crash or freeze report, or "Always send crash reports" sends it (CR1, [crash-reports.md](crash-reports.md)) | `report_id`: its `$exception`'s<br>`kind`: `crash`, `freeze`, or `ai_component` for a rolled-back AI component<br>`note`: what you typed, up to 4000 characters<br>`log`: the Log's last 200 lines, file names, fonts, Line text and folders replaced<br>`settings`: the settings summary (ids and values from a closed list, up to 64)<br>`windows`: one `{tabs, active}` per open window, in the order they were opened: `tabs` the window's number of tabs (Home not counted), `active` true for exactly one window, the active one; counts and the flag only, e.g. `[{"tabs": 3, "active": false}, {"tabs": 1, "active": true}]`<br>`version`, `channel`, `$os`, `$os_version`, `arch`, `package`, `qt_version` and the `ai_*` versions: as `app_started`'s<br>`ai_failed_version`, `ai_failure`: as `ai_component_rolled_back`'s (`ai_component` only) |
| `automation_error` | A macro fails, its helper is lost or force-stopped, or a script does not load | `kind`: `failed`, `lost`, `stopped` or `load_failed`<br>`script`: a bundled script's file name, while its bytes are the bundled manifest's (in the program's Automation folder or copied to your folder; spaces become `_`), else `user script`. A script you add to the program folder is `user script`.<br>A macro whose validation declines to run is not an error and sends nothing. |

In one session, the first freeze the window comes back from sends its `$exception`; after that at most one goes every 30 minutes, with `freezes_skipped` and `longest_skipped_seconds`. A slow start is not limited, and the freeze notice still comes for every freeze.

How a crash is recorded:
- A signal handler (Linux) or an unhandled-exception filter (Windows) writes a small record to `crash-record.txt` in the cache folder; the hang watchdog writes `hang-record.txt` (CR1, [crash-reports.md](crash-reports.md)).
- The handler is always installed (CR1). The record stays on this machine: with sending on, only the record goes as `$exception` at the next start. The rest of a report goes only when you press Send report, which works with sending off too: pressing it is consent for that one report, sent under a one-off random id.
- A frame's `module` is a file name only, and only for the program's own files (in its folder) or the system's (`/usr`, `/lib`, the Windows folder). Any other module is `other`.
- `offset` is the hex offset into that module.
- A named module gets a debug id: the GNU build-id (Linux) or its PDB's GUID and age (Windows). Then its frames also carry `image_addr`, where the module was loaded, and `instruction_addr`, `image_addr` + `offset`. `$debug_images` lists those modules by file name (`code_file`), the same name as `module`. An `other` module gets neither.

### Performance

| Event | When | Properties |
|---|---|---|
| `ai_component_rolled_back` | A new AI component failed `initialize` or crashed twice within 10 minutes, and the one before it runs again | `ai_failed_version`: the version that failed<br>`ai_failure`: `initialize` or `crashed`<br>the `ai_*` versions of the component that runs now, as in `app_started` |
| `video_opened` | A video open ends | `open_time`: a time bucket<br>`outcome`: `ready` or `failed`<br>`kind`: `file` or `dummy` |
| `audio_opened` | An audio open ends: all of it is loaded, or it fails (one closed or replaced on the way sends nothing) | `open_time`: a time bucket<br>`outcome`: `ready` or `failed`<br>`kind`: `file`, `from_video` or `dummy` |

Startup time is `app_started`'s `startup_time`: from the process start until the main window has drawn its first frame and restored its saved layout. Before v0.1.0-beta.7 it stopped at the first frame and left out the restore ([#1696](https://github.com/altqx/hikari/issues/1696)). The frame-time buckets are in `app_closed`.

## For developers

**Code:**
- `src/app/analytics.cpp` holds the client and the table (`Analytics::conforms`).
- `src/app/crash_record.cpp` holds the crash record; `src/app/crash_reports.cpp` and `crash_report.cpp` the reports (CR1).

**Tests**, against a fake endpoint on the loopback:
- `analytics_tests`
- `analytics_session_tests`
- `crash_report_tests` (CR1)

**Adding an event:**
1. Add it to the table in `analytics.cpp` and to this page.
2. Extend `analytics_session_tests` if the session can make it.
