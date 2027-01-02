# Isolated Lua automation host

**Partially accepted, 2026-09-27.** The user chose **“Separate process; prioritize isolation”**, later refined to **one persistent process per loaded script and one active macro application-wide**, with explicit restart and no automatic rerun after interruption. [ADR 0006](adr/0006-isolated-lua-automation-host.md) records those decisions. They supersede the in-process recommendation in the [preparation proposal](proposals/automation-host.md); they do not approve every transaction or UI detail below. [Choose how automation dialogs render in QML](https://github.com/altqx/hikari/issues/33) remains partially accepted pending cancellation/compatibility decisions and native feasibility evidence; persistent manager placement is also accepted.

## Accepted boundary and compatibility

Lua execution and native automation modules belong in a helper process, outside the Qt application process. The application owns authoritative Documents, application commands, Qt objects and GUI lifetime. Keep the Lua-facing API synchronous and existing scripts usable unchanged; the GUI must remain responsive while a script awaits a dialog or host service.

Preserve the LuaJIT-compatible runtime, native-module/FFI interface, module paths, HikariSub extensions and script state semantics. Process separation is not permission to replace LuaJIT with plain Lua or remove DependencyControl. The [pinned host research](https://github.com/altqx/hikari/blob/a99a2470e958437290de73dd2451ee57cc763336/docs/research/lua-automation-host.md) inventories these requirements and the old host's shared globals/direct GUI access; it did not execute an isolated host.

**Process containment is not a security sandbox.** Lua/native/FFI filesystem and network access retain ordinary operating-system permissions. Terminating the helper cannot roll back file writes, network requests or other external effects. No additional permission system or restricted scripting API is accepted here.

The [compatibility contract](compatibility.md) still governs observable changes. `set_undo_point` follows Aegisub since owner Q586 (C06-set-undo-point in [compatibility-decisions.md](compatibility-decisions.md)). `register_filter` follows Aegisub since owner Q767–Q772 (C06-register-filter). The Automation menu calls validation and `is_active` when it opens, as Aegisub does, since owner Q586 (C06-menu-checks). The other Lua subcases of C06–C08 remain unapproved: mutable validation, callback invocation order/count, and truncated dialog button-ID arguments must not silently acquire upstream Aegisub semantics. C07's separately approved command-rejection outcome does not approve those Lua subcases. Alpha-field interpretation also requires characterization before change. Approved fixes become default only after their own named decisions: [AD1](https://github.com/altqx/hikari/issues/310) approved the dialog button IDs (AD1-button-ids, read as Aegisub reads them) and the float step (AD1-float-step) in [compatibility-decisions.md](compatibility-decisions.md). [AD2](https://github.com/altqx/hikari/issues/311) added Repeat last run, the dialog's Last used, presets and Reset, and the opt-in "Fill in my last answers" (AD2-repeat-last-run, AD2-dialog-memory, AD2-fill-last-answers); what a script gets back keeps Aegisub's shape.

## Accepted script state, helper grouping and concurrency

In the follow-up review on 2026-09-27, altqx chose **“separate persistent state per loaded script.”** Each loaded script therefore retains its own Lua state and globals/module lifetime between invocations; it does not share another script's Lua globals or receive a fresh state for every macro call. Load, registration, validation, active-state callbacks and execution access each state through its serialized owner. This state decision does not approve changes to C06–C08 callback, validation, undo or return semantics.

The subsequent live review selected **one persistent helper process per loaded script**, with **one active macro application-wide**. Each script retains its own state between invocations. This isolates a helper crash or force-stop from other loaded scripts' in-memory states while accepting the extra process/resource cost. Measure that cost; it is not a demonstrated resource pass. Registration and callback ordering remain compatibility obligations, not permission to run competing mutations concurrently.

A helper crash loses that script's in-memory state. Mark it unavailable and offer explicit restart/reload; never automatically rerun the interrupted macro. This recovery behavior was included in the accepted grouping choice. Reloading executes script top-level code, so it must be visible rather than disguised as continuation. Other script processes and states remain owned independently. Specific cancellation escalation and shutdown deadlines remain open.

## Versioned IPC and service ownership

Use a typed, versioned protocol with a startup handshake, process-session generation, run ID and request ID. An incompatible helper must fail clearly before a script runs. Messages must distinguish commands, replies, progress/log events, cancellation and terminal outcomes; late, duplicated or unknown replies cannot be applied to another run.

| Service | Boundary |
| --- | --- |
| Dialogs and file pickers | Helper decodes Lua arguments using the compatibility adapter. App creates fixed QML control types from plain data and returns typed values; no script-generated QML. Preserve grid cells/spans, hints, names, coercions and false/nil distinctions. |
| Document and selection | App supplies a snapshot with Document identity/revision and explicit target, selection and active Line. Helper maintains a script-visible staged view; app alone validates and applies results. |
| Media, frames and audio analysis | Requests identify the captured media context, frame/time/range and generation. Return owned data or scoped transferable buffers with explicit dimensions, strides, format and lifetime. Helper-side userdata must preserve existing pixel/sample access semantics; do not transfer application pointers or decoder handles. |
| Fonts, text measurement and localisation | App-owned services use the captured configuration/revisions and return values in the existing Lua units/types. The accepted TS/QM bridge preserves `gettext` behavior. |
| Clipboard, status and editor helpers | App dispatches GUI-affine operations on the GUI thread. Define ordering and returned values explicitly; helper never dereferences Qt objects. |
| Progress and logs | Drain asynchronously with bounded queues/backpressure. Coalescing display updates must not alter script return behavior or discard required diagnostics. |

The [current dialog decoder](https://github.com/altqx/hikari/blob/20d647c4c769ab7f5d383cf3c1c33f03876a94e9/HikariSub/AutomationDialog.cpp), [GUI/progress bridge](https://github.com/altqx/hikari/blob/20d647c4c769ab7f5d383cf3c1c33f03876a94e9/HikariSub/AutomationProgress.cpp) and [host helpers](https://github.com/altqx/hikari/blob/20d647c4c769ab7f5d383cf3c1c33f03876a94e9/HikariSub/Automation.cpp) supply the compatibility evidence, not an existing IPC implementation.

Recommend a dedicated local protocol channel and separate captured stdout/stderr diagnostics. Native modules can write directly to stdio; mixing those bytes with protocol messages is invalid. Any stdio-based experiment must first separate script/native output reliably. Define framing, payload/schema validation, maximum message/buffer sizes, outstanding-request limits and bounded log handling; numeric limits and transport/encoding remain to be chosen from fixtures. Truncated, malformed or incompatible messages produce a failed session, never partial document application. Large frame/PCM transfers need measured copying/shared-buffer ownership and cleanup, not an assumed zero-copy path.

## Synchronous calls, staged edits and cancellation

The helper may wait for a correlated host reply while its IPC dispatcher can still receive cancellation. The app continues its event loop; it must never synchronously wait for Lua while Lua waits for a GUI request. Resolve each dialog request once on accept/reject/close/cancel or helper loss, and restore focus to a surviving initiating control. Pending GUI requests cannot outlive their run.

Propose reserving the target against conflicting edits while a macro owns its staged transaction. A protected reference remains non-mutable. Before applying any result, validate process/run generation, Document identity/revision, target permissions and operation invariants. Reject stale results instead of retargeting them. Apply an approved result atomically through the app's command/undo boundary; do not stream partial authoritative document writes from the helper.

On Cancel, latch the run as cancellation-requested and send cooperative cancellation; resolve outstanding dialogs through their specified cancellation path. After a bounded grace period, terminate an unresponsive helper process. Grace periods, escalation notification and shutdown deadlines require a decision; no timeout seconds are selected here. Native/FFI calls need not respond to Lua hooks, and killing a C++ thread is not the cancellation mechanism.

Cancellation before commit authorization, helper crash or protocol loss discards staged edits and restores the pre-run document/selection/dirty/undo state. Serialize completion and cancellation so a late success cannot commit after cancellation; an already completed atomic commit remains an ordinary undoable edit. These are required outcomes for the isolated transaction design **to validate**, not approval of new legacy undo/validation semantics: exact return values, undo grouping, mutable-validation effects and rollback differences remain C06–C08 decisions before implementation acceptance. GUI and external side effects need their own defined handling; document rollback does not reverse arbitrary script I/O.

Shutdown stops new runs, resolves pending requests, attempts cooperative exit, then applies the chosen bounded process-termination policy. Reap the helper and release IPC/shared resources. Distinguish script error, cancellation, crash, protocol failure and normal completion in diagnostics. Restart creates a new generation and cannot accept old replies or silently recover lost script globals.

## Bounded native evidence

The [Windows Lua isolation experiment](https://github.com/altqx/hikari/blob/4da52bbe2af326ef20d6829e9e45de625b1b811b/HikariSub/prototypes/lua-isolation/README.md), captured 2026-09-27, ran a separate native C helper linked to the existing hashed Debug LuaJIT archive. Sixteen bounded scenarios supplied 23 derived observations: typed replies from an actual offscreen QML Dialog, continued QML timer activity while Lua waited, native cooperative cancellation and owned-process termination/restart, controlled stale/duplicate message rejection, and version/truncated/oversized frame failures. Dedicated named-pipe messages remained separate from captured Lua/native stdout and stderr. One unchanged bundled edgeblur macro ran against a minimal two-record adapter; the dialog fixtures were separately authored synthetic scripts. This did not measure a population of simultaneously loaded per-script processes.

This is feasibility evidence only. Persistent per-script state is now accepted through the separate user decision; experimental timeouts, transport and encoding are not accepted production choices. There is no authoritative Document or production transaction in the spike. OS input/accessibility, Linux, complete unchanged scripts and native modules, DependencyControl, all controls/coercions, service IPC, calibrated latency and resource growth remain unproved. The existing Debug archive and MSVC2026 toolchain do not establish pinned reconstruction under the accepted latest-MSVC/official-Qt/CMake build. The source, helper, archive, runtime and module hashes and exact limitations are retained with the report.

## Remaining decisions and required proof

Automation manager placement is accepted as a persistent tool. Preserve load/reload, macro discovery, enabled/active state, script errors/editing, rerun-last and shortcut management; detailed dialog, progress and failure behavior still require qualification. Helper grouping, application-wide concurrency and explicit restart/no rerun are settled above.

Before accepting the complete host, demonstrate unchanged bundled scripts, long-lived globals, native modules/FFI and the shipped DependencyControl; all dialog classes/spans, Unicode/IME, keyboard and assistive access; media/frame/audio/font/clipboard IPC with correct units and lifetime; target/revision races and validation side effects; cooperative cancel, stuck native calls, crash/restart and shutdown while a dialog waits; malformed/truncated/oversized IPC, stdout/log floods and resource cleanup; and document/selection/undo outcomes under the approved compatibility ledger. Measure helper startup, transfer cost and memory growth separately. **The bounded experiment above is not production host, full compatibility, accessibility or performance qualification.**

## Manager placement accepted on 2026-09-27

[Altqx selected the persistent manager tool](https://github.com/altqx/hikari/issues/51#issuecomment-5853291607). Keep script loading, registered macros and run status in a movable/floating workspace tool; script-created option dialogs remain task dialogs. Cancellation escalation, complete dialog compatibility and Document transactions retain their separate decisions. See [reviewed surface layouts](ux/reviewed-surface-layouts.md).

### The Automation panel (AM1, 2026-10-19)

The persistent tool is the **Automation** dock panel ([AM1](https://github.com/altqx/hikari/issues/248), design approved on the card): a panel of the WorkspaceLayout adapter like the others (panel id `Automation`, closed by default and tabbed with the Line editor, saved in each tab's layout). From the top:

- **Tool strip.** A filter over script and macro names, then Load script, Refresh autoload scripts and Run the last macro again as icon buttons named on hover.
- **Run status.** A run shows in the toast corner: a one-line notice as it starts, growing into the progress card after about a second of the macro's own time or at its first output, with its name, progress, task and read-only target, Cancel (Force stop after the grace above) and the log. A run with something to read (a log, problems, cancelled, failed) keeps the card until ×; each run's log stays for the session in the panel's Runs view, filtered by level and text (AD3-progress-card, AD3-run-log).
- **Scripts.** Two collapsible sections with counts: "Subtitle scripts" (the Document scripts, S4: named by a Document's Script Info or added with Load script, one list for the application as legacy's Automation::ASSScripts) and "Autoload". A script row shows its name in bold, its state only when it is not ready, Reload and a menu (Reload, Edit script, Unload; unloading a Document script leaves the Script Info naming it, as legacy's Automation::Remove). A load error shows in two lines with "Show full error".
- **Macros.** Under their script. Enter or a double click runs one; Run shows on the current row. The shortcut sits at the row's end and is recorded in place: Enter saves, Esc cancels, and a taken shortcut names its holders and asks "Reassign shortcut". A macro's shortcut that a Global command also uses says so ("Save also uses Ctrl+S and takes it.").
- **Shortcuts for missing macros.** Bindings whose macro is not loaded or has changed, with why, and Remove.

Shortcuts go through the shortcut editor's gesture path, so they are the same bindings Settings → Hotkeys edits under its "Automation shortcuts" filter, and the shortcut audit sees them with the rest. Shift+click on a macro in the Automation menu opens the panel recording that macro's shortcut. The separate hotkeys window and its command are retired (AM1-hotkeys-window-retired). The panel's "⋯" menu adds Load script…, Refresh autoload scripts, Shortcuts in Settings… and Clear runs; a legacy Hotkeys.txt's script bindings are imported from Settings → Hotkeys (PU7-import-hotkeys).

The Automation menu lists the macros after its commands, in load and registration order. A "/" in a macro's name opens submenus as in Aegisub ([AS1](https://github.com/altqx/hikari/issues/471)): `Group/Sub/Macro` shows Macro under Group ▸ Sub, names sharing a prefix share its submenus, and empty pieces stay (an untitled submenu, an item with no text). Two departures from Aegisub (`src/menu.cpp` AutomationMenu): a macro and a submenu of the same name both show in either order (Aegisub drops the macros under the name when the macro registers first), and each level keeps load order (Aegisub sorts it alphabetically). A macro with an empty name stays as an empty item, where Aegisub leaves it out. Shortcuts, the panel and Settings → Hotkeys keep the full name.

Opening the menu checks the macros on the selection (C06-menu-checks, [#1216](https://github.com/altqx/hikari/issues/1216)). `AutomationShell::menuOpened` sends each ready script with a validation or `is_active` function one `Check` request (`LuaScriptHost::check`), which calls every such function in the script's own Lua state, each within 500 ms. A LuaJIT count hook ends a function past its budget, so the JIT is off during a check. A check doesn't make the script busy or rebuild the menu; a run sent meanwhile cancels it and starts as soon as it stops. The answers are kept per script under the session, its revision, the selected rows and the active row, so reopening the menu on the same selection checks nothing. `macroCheck` gives each row its reason, its "Checking…" note, its help text and its check mark. The command palette starts the same check when it opens and shows the same answers through `commandCheck`, which takes a `macro:<file>:<ordinal>` command. Tests: `LuaHelper.ACheckAnswersEachMacrosValidationAndIsActiveWithinItsBudget`, `LuaHelper.ARunSentDuringACheckStopsTheCheckAndRuns` and `hikari_ui_automation_menu_checks_tests` (the palette's case too).

### Recommended scripts (FA6, 2026-11-04)

The panel's third view, **Recommended** ([FA6 #563](https://github.com/altqx/hikari/issues/563), design approved on the card), lists third-party scripts HikariSub runs as Aegisub 3.5 does. The list is built in (`src/app/script_packages.cpp`), and each entry must be one of the third-party corpus's runs (`automation_packages_tests`). It holds six of arch1t3cht's scripts in four folding groups: Typesetting, Editing, QC and Karaoke. A row has three lines: the name in bold with Install, the one line saying what it does, and its author, licence and anything it needs, muted. Hovering the name shows the feed's own description and the installed version. A muted line at the top says where installs come from. The empty Scripts view links here.

- **Install** runs the bundled DependencyControl as an Automation run named "Install <name>". It goes through the Runs log and the progress card, and installs the feed's current release into the user folder's `automation/autoload`. Only the new script then loads, and it is turned on if it was off. A toast says "<name> is installed." with Show, which selects it in Scripts. Installs and uninstalls wait in a queue while a macro or another install runs ("Waiting…").
- **Installed** means DependencyControl's config (`config/l0.DependencyControl.json`) records the namespace, or an autoload folder has a script of the same file name. A copy put there by hand shows as Installed with "Installed by hand", and Uninstall… stays off for it.
- **Uninstall…** (the row's ⋯, a right-click, or Delete) asks "Uninstall <name>?" with Cancel as the default. DependencyControl deletes the script's files from the user folder and keeps the modules it brought. The script unloads at once.
- **A failed install** keeps its reason on the row in red, with Details opening its run in the Runs view, and Install becomes Try again.

Nothing here adds a command or a hotkey.

### The automation folder reset (AU16 [#850](https://github.com/altqx/hikari/issues/850))

The release that ships the native karaoke templater resets the user automation folder once (owner Q184, Q185, Q188, Q401 and Q402; ledger `AU16-automation-folder-reset`).

- **When.** At the first start of 0.1.0-beta.4 or later (`kAutomationResetVersion` in `src/app/automation_reset.h`), before the bundled files are seeded. Only builds configured with `HIKARI_AUTOMATION_RESET=ON` run it: the package workflows turn it on, and source builds leave it off. `HIKARISUB_AUTOMATION_RESET=1` turns it on in any build. `.automation-reset` in the user folder records that it ran, so a reinstall or a settings reset doesn't repeat it.
- **What moves.** `automation/` and `config/` move into `automation-backup-<yyyy-MM-dd>` in the user folder, then `-2`, `-3`… if that name is taken, and an empty `automation/` is left. Each move is one rename, and a failed `config/` move puts `automation/` back. A missing or empty automation folder does nothing. A folder holding only seeded files still as bundled (`.bundled-files`) loses them with no backup and no popup, and seeding brings back the current ones. Settings and the shipped Autoload and Include are never touched.
- **The popup.** Once the main window opens, it says why, lists what moved and shows the backup's path, with **Open backup folder** and **OK**. If the move failed, it says so and why, and the reset is tried at the next start.
- **Reinstall N scripts.** The backup's `config/l0.DependencyControl.json` names the scripts DependencyControl installed. Its managed `macros` are queued, except those the shipped Autoload holds and those now built in, which the popup lists under **Now built in** with the native command (`nativeScripts()`). Libraries come back as the scripts' dependencies. Each is an "Install <name>" run, as under Recommended scripts above, at the feed's current release. A row per script shows its progress; a failed one keeps its reason and has **Try again**. Scripts copied in by hand stay in the backup.

### Scripts a subtitle file names (2026-10-31)

Legacy and Aegisub load every script a file's `Automation Scripts` names when the Automation menu opens. HikariSub asks first. The Automation menu, Run the last loaded script, Load script and the panel's "This file names scripts" offer all go through one question that lists the scripts' full paths: **Load** (for this file, this session), **Don't load** (remembered for this file for the session; Escape too) or **Always trust scripts in this folder** (Load, and the folders join Settings › General › Trusted folders, where they can be removed). The panel's offer keeps the declined scripts and asks again. Scripts in the shipped Autoload and Include and in the user's autoload folders never ask. Load script still loads the file picked.

### Project scripts (PJ8 [#776](https://github.com/altqx/hikari/issues/776), 2026-11-12)

A [Project](adr/0030-open-a-folder-as-a-project.md) adds a third autoload tier: `.hikari/automation/autoload/` and `.hikari/automation/include/`. The owner settled how it works across windows in Q364–Q367.

- **Order and hiding.** Autoload scripts load shipped, then user, then Project. A script of the same file name (compared without case on Windows) hides an earlier tier's.
- **Per window.** Every open trusted Project's autoload scripts load. Each window's Automation menu and Automation panel list its own Project's scripts beside the user's. A Project script hides your script of the same name only in its own window.
- **Include.** A script inside a trusted Project's folder (its autoload scripts and the per-file scripts in its subtree) has the Project's `include/` first in its include path, then the user's, then the shipped one. Other scripts never see a Project's `include/`. A module HikariSub ships, such as `ln.kara`, still loads from the shipped Include, so a Project or user copy of it never replaces the fixed one. Only the DependencyControl packages (`l0`, `a-mo`, `BM`, `DM`, `PT`, `requireffi`, `SubInspector`, `json`, `Yutils`, `lyger`) can be replaced, as before. DependencyControl and the scripts it installs stay in the user folder.
- **Trust.** Project scripts load only in a trusted Project. In an untrusted one, the Automation panel lists them under **This project** with a lock and **Trust this folder to use them**. A trusted Project trusts its own subtree, so scripts its files name stop asking.
- **`~` paths.** A script under `.hikari/automation/` that a file names is written to `Automation Scripts` as `~` plus the path from the subtitle file's folder, for example `~../.hikari/automation/fx.lua`, so Aegisub finds it too. When a file is read, a relative path after `~` resolves against the subtitle file's folder.

Each dialogue line's `line.extra` is the Line's extradata ([document model](document-model.md), FA3 [#560](https://github.com/altqx/hikari/issues/560)) as Aegisub 3.5 gives it: a table of string keys and values, a later entry winning over an earlier one with the same key. A script writes it as Aegisub reads it. Only string keys count, a number value becomes its string, any other value becomes `<not a string>`, and a value that is neither a table nor nil fails the run with Aegisub's "dialogue extradata must be a table". A changed table replaces the Line's values in the macro's one undo step, and the save writes them; an unchanged one keeps the Line's entries as they were, repeated keys included. `line.raw` carries no `{=id}` block.

### Aegisub 3.5.1 and fork API (FA4, 2026-11-02)

Scripts get Aegisub 3.5.1's Lua API with the additions of arch1t3cht's fork ([FA4 #561](https://github.com/altqx/hikari/issues/561)). The differences from earlier HikariSub are recorded in [Aegisub compatibility decisions](compatibility-decisions.md).

- `aegisub.version` is `{string = "3.5.1", major = 3, minor = 5, patch = 1, build = 9914}`, the TypesettingTools release the host matches.
- `frame:getPixel(x, y)` returns r, g, b. `frame:data()` returns the BGRA pixels as a light userdata for FFI, the pitch in bytes (width × 4) and `false` for "flipped". The pixels stay valid while the frame object is alive.
- `project_properties()` gives the open audio file, the editing tab's keyframes file and `video_zoom`, the video panel's logical pixels per video pixel (1 without video). `timecodes_file` is the editing tab's loaded timecodes file, or `""`. With a timecodes file loaded, `frame_from_ms` and `ms_from_frame` use its frame times.
- `frame_from_ms` and `ms_from_frame` round as Aegisub does (`AegisubFrameTimes`, ported from libaegisub's `vfr.cpp`). Only the automation services use it.
- `aegisub.lfs`, `aegisub.util.deep_copy`, `include()` and `require()` errors behave as in Aegisub 3.5. Argument checking stays as lenient as it was.

### Host calls in a run (AU1, [#837](https://github.com/altqx/hikari/issues/837))

The helper asks the app as little as it can while a run lasts, and the answers are the ones the app would give each time.

- `frame_from_ms` and `ms_from_frame` fetch the video's frame times once a run (`FrameTimes`) and answer in the helper with the same `AegisubFrameTimes`.
- `text_extents` asks once a run for each style and text, through `karaoke_layout::ExtentsCache` (`extents_cache.h`), which caches any `TextMeasurePort`, failures included. The bundled karaskel measures a Line, its syllables and its furigana with `aegisub.__karaskel_impl.measure_many(style, texts[, count])`, one `TextExtentsMany` request for the texts not yet measured. It returns four numbers a text in one flat table, nil where `text_extents` returns nothing, and raises `text_extents`' errors.
- `get_frame` asks only for the frame's size. `getPixel` and `getPixelFormatted` ask for one pixel, until a frame object has read 64. Then, or on `frame:data()`, the frame is copied once. The app keeps a run's last two decoded frames and forgets them when the run ends.
- On Windows the text measure keeps its device context and up to 64 GDI fonts.

### The shape kernel (AU6, [#845](https://github.com/altqx/hikari/issues/845))

`aegisub.__shape_impl` is the native shape kernel (`shape_kernel.h`, `src/helpers/lua/shape_tables.h`). The bundled `Yutils.lua` ends with a short, documented patch that sends `Yutils.shape.bounding`, `flatten`, `move`, `transform`, `to_outline` and `to_pixels` to it.
- Each kernel function gives the Lua's bytes and numbers: `FP_PRECISION` rounding to 3 places, LuaJIT's `%.14g` numbers, `SUPERSAMPLING` coverage, and even the order Lua's `table.sort` leaves equal row stops in. `tests/fixtures/shape-kernel/make_goldens.lua` writes the goldens from the shipped Yutils, and `hikari_shape_goldens_are_the_shipped_yutils` checks that they still match it.
- `hikari_application_shape_kernel_tests` pins the kernel to the goldens, and `hikari_backends_yutils_route_tests` runs the generator through the patched Yutils, which must give the same file.
- The kernel answers false for anything it does not reproduce: a hex, exponent, `inf`, `nan` or `-0` number, or a call Yutils rejects. The Lua then runs, with its own errors. `transform` routes only matrices made by `Yutils.math.create_matrix`.
- `text_to_shape` stays on pango (or GDI) because its output cannot be pinned. Where pangocairo does not load, `create_font` gives a font whose `metrics`, `text_extents` and `text_to_shape` come from the app's fonts through FreeType (`TextOutline`, `FreetypeGlyphOutlines`), sized as libass sizes them.
- The kernel also offers `combine(a, b, op)` and `offset(shape, delta[, join])` (clipper2, filled nonzero). These are not part of Yutils.
- A user's own Yutils (DependencyControl installs it in their Include, which wins) has no patch and runs the Lua.

The third-party corpus (`tests/fixtures/automation-thirdparty`) runs all 14 of arch1t3cht's macros scripts on a fixture with folds and a perspective plane in its extradata, a 23.976 fps fixture video and a clipboard. `expected.json` pins each run.
- FocusLines draws at random angles, so its drawings are masked (`random_drawings`).
- AegisubChain's run is Manage Chains. Its Configure fails with the bundled DependencyControl, because `ipairs` over a config list raises "numerically indexed config hive keys are not supported". It fails the same way in Aegisub 3.5.1, whose LuaJIT also honours `__ipairs`.

Stock modules always load from the shipped Include: a module or `include` file whose top-level name is in the shipped Include comes from there before the script's folder and the user's Include. The DependencyControl-managed packages (`l0`, `a-mo`, `BM`, `DM`, `PT`, `requireffi`, `SubInspector`, `json`, `Yutils`, `lyger`) keep the script folder → user Include → shipped order, so DependencyControl's updates win, and a module the shipped Include lacks resolves as before. This covers `moonscript` as Aegisub 3.5 does by loading its support files by exact path.

The native library behind ILL's `clipper2` module ships at `Include/clipper2/clipper2/` (AU5), so ILL and the scripts built on it (`phos.AssfPlus` users such as phos.RemoveTags, aka.99PercentTags, autoclip) load once ILL itself is installed. Only the library ships: ILL's `.moon` modules still come from the user's Include.

### Loading faster (AU2, [#838](https://github.com/altqx/hikari/issues/838))

- **MoonScript compile cache.** A `.moon` script or module compiles once. The compiled Lua and its line table are kept in the user folder's cache, `MoonScript/`, one entry for each file and compiler (`CompileCache`, `compile_cache.h`). An entry is used only while its file holds exactly the source it was compiled from, and the compiler (`moonscript.lua`) is the same text. So a changed script, or a new MoonScript, compiles again. Error lines map to the `.moon` source as before. The cache is best effort: one that can't be written leaves every load compiling, as before. A script that requires DependencyControl compiles ~46 modules (~0.3 s); from the cache it loads in a fraction of that.
- **Kara Effector loads on first use.** `utils.lua` (which karaskel includes) binds `ke4`, the `R` family, `interpolate*`, and ke4's `temp` and `recall` to stand-ins (`effector-auto4-lazy.lua`). The first use of any of them requires `effector-auto4` and puts the real ones in their place. A global the script set itself in the meantime keeps the script's value, as when ke4 loaded first. A script holding a stand-in compares unequal to the real function, the only difference from loading it up front.

### Big files (AU15, [#849](https://github.com/altqx/hikari/issues/849))

- **The size limit.** A macro's data for a Document (its snapshot) can be up to 64 MB, the helper protocol's frame limit (`kMaxPayload`). That is roughly a subtitle file of the same size.
  - A larger Document doesn't run the macro. A message box names the macro and the size, and nothing changes.
  - A macro whose changes come back over 64 MB fails with an error in the log.
- **Each Line crosses once.** A Line's raw text (`line.raw`) is sent only when it can't be rebuilt from its fields, for example when the actor carries `[bookmark]` or a group marker. The helper rebuilds the rest, so scripts see the same `line.raw`.
- **Applying is linear.** A result's removals, edits and placements take one pass each (`Document::editLines`, `Document::arrangeLines`). Editing one Line of a 20k-Line file applies in tens of milliseconds. Measurements are in [au15-macro-cost.md](research/au15-macro-cost.md).

### Thai support (TH2, 2026-11-09)

Thai support by Jibrill: the fixes from Jibrill's Aegisub scripts, carried over with Jibrill's permission ([TH0 #834](https://github.com/altqx/hikari/issues/834)).

- `unicode.graphemes(s)` iterates grapheme clusters ([TH2-unicode-graphemes](compatibility-decisions.md#th2-unicode-graphemes)). The native `grapheme_end` in `aegisub.__unicode_impl` calls `core::graphemeEnd`, the same split the karaoke editor uses.
- BezierToText places clusters, not code points ([TH2-bezier-clusters](compatibility-decisions.md#th2-bezier-clusters)).
- "Letter spacing to positioned clusters…" (`fsp-to-pos.lua`, from Jibrill's "Fsp for thai char" 1.2) replaces `\fsp` with one `\pos` Line per cluster, so renderers can't space a mark away from its base. The spacing comes from the dialog or from the Line: its Style's spacing, then each `\fsp`. Lines wrap at the margins unless WrapStyle is 2. `\pos` and `\an` in the Line set the anchor. Each Line gets `\fsp0` when the Style has spacing. The original Line becomes a comment. Lines with `\move` or a drawing are left alone and logged. Unlike 1.2, it doesn't decompose ำ (Q140), keeps `\fn`, `\r` and `\b` resets, and treats `\n` as a space outside WrapStyle 2.

## A script's dialog

`aegisub.dialog.display` opens a window that leaves the main window usable. The script still waits for its answer, as in Aegisub.

- **Looking works.** While the dialog is open the user can scroll and select in the Grid, seek and play, zoom, and switch tabs.
- **Edits are held.** The target Document is read-only for the whole run. A bar under the tabs says which macro waits and why nothing can be edited, with a button that brings the dialog to the front. Other Documents stay editable.
- **The script sees no difference.** Its lines and selection are the snapshot taken when the macro started. From its first dialog on, the run is also told the video frame, timecodes, zoom, audio selection and Line editor selection of the moment that dialog opened, because Aegisub's dialogs block its window. A selection the script sets itself is kept. When the window shows other media by then, frames and audio peaks are unavailable, as with no video open.
- **The selection afterwards** is the one the script returns, else the one the user made meanwhile.
- **Place.** A dialog opens where it was last closed, kept for each macro and set of controls and moved onto a screen that is there. The first time it opens beside the focused panel without covering it, else over the middle of the window. On Wayland the compositor places it.
- **Keys.** In the dialog, Enter presses its default button and Esc closes it. Keys in the main window go to the main window.

The question for a missing script resolution still blocks, because its answer changes the Document's layout.

## Accepted cancellation and transaction policy (2026-09-29)

altqx settled the remaining host choices in a live review, closing [Choose how automation dialogs render in QML](https://github.com/altqx/hikari/issues/33).

- **Cancellation.** Cancel latches the run and requests cooperative stop, resolving any open script dialog through its cancel path. If the helper has not stopped after **3 seconds**, a **Force stop** control appears. Only the user's choice kills that script's helper; there is no automatic kill while the user is present. On application quit, an unresponsive helper is terminated after **5 seconds**. Either way, staged edits are discarded and the script is marked for explicit restart, without rerunning the macro.
- **Target reservation.** While a macro runs, its target Document is read-only; other Documents stay editable. A pending Line draft on the target is committed first, per [edit transactions](proposals/edit-transactions.md). A successful result applies atomically, after the generation, Document and revision checks above: as **one undo step**, or one step for each `set_undo_point` that closed changes (C06-set-undo-point).
- **Lua compatibility unchanged.** `set_undo_point` and `register_filter` follow Aegisub (C06-set-undo-point, C06-register-filter). Validation mutability and callback order/count keep their current observable results; dialog button IDs follow AD1-button-ids. No upstream Aegisub semantics are adopted; C06–C08 Lua subcases need no departure.

Required proof is unchanged from the section above and is named for the implementation sequence: **A33-cancel** (grace, Force stop, quit deadline, stuck native calls), **A33-transaction** (read-only target, stale rejection, one-step apply), **A33-compat** (unchanged scripts, native modules, DependencyControl, stubs and button IDs), **A33-ipc** (framing, floods, helper loss) and **A33-resources** (per-script process cost).
