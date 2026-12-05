# LUALIB: bundled Lua and MoonScript libraries and macros, performance and memory audit

Source: origin/main at c0a3032e0, read-only. Card #1671.

Scope: the 139 files in `gaps/LUALIB.txt`, under `Automation/automation/Include` and `Automation/automation/Autoload`. These are the libraries and macros that scripts load inside the Lua helper. AUTO.md covers the host side: the Lua wire, `subs` insert and delete (AUTO-3), progress events (AUTO-6), helper start-up and `require` probing (AUTO-8), and text measuring (AUTO-9). This file does not repeat those findings. It names them where a library makes them worse.

No timings below are measured. "Proves" is what the cited code shows. "Infers" is my reading of what follows from it. Where a cost depends on input, the formula is given.

## Who owns what

`Automation/README.md` and `git log` (tree imported in a783db255, 2026-09-17) give the provenance. Every library here came from upstream. "Ours" means HikariSub has patched the file and keeps it, so a patch is a normal change. "Vendored" means the file is upstream code we have not changed for behaviour, so any change to it is a compatibility decision. Those findings are marked **upstream-only or patch**.

| Files | Upstream | Status |
|---|---|---|
| `Include/aegisub/*.moon`, `unicode.lua`, `lfs.lua`, `utils-auto4.lua` | Aegisub `ce97a367c611` | Ours. Patched by FA4 (#561), AU17 (#851), TH2 (#830). Native parts are in `src/helpers/lua/lua_native.cpp`. |
| `Include/unicode-monkeypatch.lua` | Aegisub | Vendored. It runs only on Windows when the ANSI code page is not UTF-8. |
| `Include/l0/DependencyControl/**`, `Include/l0/dkjson.moon` | DependencyControl v0.9.1 `c4101aeed1a9` | Vendored, with 12 marked `HikariSub (DC1)` fixes and `HikariSub (#500)` in `FileCache`. |
| `Include/l0/dkjson/vendor/dkjson.lua` | dkjson 2.x through DependencyControl | Vendored. |
| `Include/l0/ASSFoundation.moon`, `Include/l0/ASSFoundation/**` | ASSFoundation `8fbb4f4261ef` | Vendored. Not changed since import. |
| `Include/l0/Functional.moon`, `Include/l0/AegisubShims.moon` | Functional `5a28339d6d8b` | Vendored. |
| `Include/l0/MoonCats/**` | DependencyControl tooling | Vendored. No shipped macro requires it. |
| `Include/a-mo/*.moon`, `Autoload/a-mo.Aegisub-Motion.moon` | Aegisub-Motion `ce44cf9131de` (1.1.2) | Vendored. Moved with MoonScript 0.7.0 in #1305. |
| `Include/Yutils.lua` | Yutils `364f8fa5a9d9` | Vendored, plus the HikariSub native layer at `:3541-3617` (AU6 #845). That layer is ours. |
| `Include/effector-auto4.lua` | Kara Effector (Kainote package) | Vendored. |
| `Include/effector-auto4-lazy.lua` | none | Ours (AU2 #838). |
| `Include/BM`, `DM`, `PT`, `requireffi` | torque/ffi-experiments `691b128703ba` | Vendored Lua loaders. The DLLs are built from `Thirdparty/DependencyControl/`. |
| `Include/lyger/LibLyger.moon` | lyger-Aegisub-Scripts `f07033106376` | Vendored, with one marked fix. |
| `Include/json/encode/output_utility.lua` | json4lua (Kainote package) | Vendored. |
| `Autoload/BezierToText.lua` | "an eer?" and Bakura, no licence | Vendored, with HikariSub changes from TH2 (#830). |
| `Autoload/skew gradient.lua` | Kainote, © 2021 Marcin Drob (Bakura), MIT | Vendored. |
| `Autoload/select-overlaps.moon` | Aegisub | Vendored. Nothing to fix. |

`ILL` is not in this checkout's Automation tree. `Thirdparty/ILL-clipper2` holds only a clipper wrapper. No ILL Lua module is in the gap list.

**One fact that shapes several findings.** The Lua state lives as long as the helper process. `load` refuses a second script ("a script is already loaded; reload starts a new helper", `src/helpers/lua/lua_helper.cpp:953-954`), and nothing closes the state between runs. Module-level tables in these libraries therefore last across every macro run of that script and across every Document the user opens.

**Correction to my earlier note.** ASSFoundation does not trace once per Line. `LineContents.new` traces only when the subtitles object changes (`LineContents.moon:88-90`), which is once per macro run. The DependencyControl trace cost is real, but it comes from locks and config reads. See LUALIB-9.

---

## LUALIB-1: `skew gradient` sends a progress-task event for every Line in the file and edits Lines one at a time

**Where**
- `Automation/automation/Autoload/skew gradient.lua:379-381`, `:414`, `:628`, `:636-639`
- Host side: AUTO-6 (`src/app/application.cpp:2382`), AUTO-3 (`lua_helper.cpp:1318-1444`)
- `src/helpers/lua/lua_helper.cpp:458-462` (`progressTask` always sends)

**What happens**
- Proves. The main loop is `while i <= #subs do aegisub.progress.task(string.format("Making gradient, line (%d / %d)", i, #subs)) ...`. It runs over every Line in the file, not only the selected ones.
- Proves. `progressTask` has no throttle. Each call writes one progress event to the host. `progressSet` does skip repeats of the same whole percent (`:447-456`), but `task` does not.
- Proves (AUTO-6). Each progress event makes the GUI thread run `TemplateEditorController::refresh`, which scans the Document.
- Proves. For each selected Line, the script calls `subs.insert(commentPos, line)` and `subs.delete(i)`, then calls `subs.insert(i + 1, out[g])` once for every gradient strip. With AUTO-3, each of those calls moves every Line after it.
- How often: once per run. The work inside the run is `n` events, where `n` is the number of Lines in the file, and `Σ strips` inserts.
- What the user sees (infers): on a large file, a run on one Line still sends `n` events, and the GUI thread runs `n` Document scans. That is `O(n²)` work on the GUI thread, and the UI is sluggish until the run ends.

**Evidence**
- Proves: the per-Line `task` call, the missing throttle, and the single-Line inserts.
- Infers: the GUI cost comes from AUTO-6 as it stands today.

**Impact:** high. Every run scales with the file size, not with the selection, and the cost lands on the GUI thread.

**Measure**
- On a 20k-Line file with one Line selected that has a skew clip, run the macro. Count `ProgressEvent::Task` frames the host receives and the total GUI-thread time in `refresh`.
- Not covered in `tests/perf`.

**Fix sketch**
- Host side first, because it helps every script: coalesce `Task` events in `progressTask` to at most one per frame or per 50 ms, and always send the last one. The task text is UI only and does not reach Lua or the Document. AUTO-6's split of `progressChanged` fixes the GUI half.
- Script side (patch): move the `task` call inside the "selected" branch. This changes only progress text.
- The single-Line inserts are fixed by AUTO-3 on the host. Nothing changes in the script.

**Risk**
- None for the Document output. The progress text the user sees would change only if the script is patched. The host-side throttle changes how many task strings the log or panel shows, and AUTO-6's consumers should be checked for that.
- **Vendored: upstream-only or patch** for the script change.

**Rust:** no.

---

## LUALIB-2: ASSFoundation tries up to 56 Lua patterns, one by one, for every override tag it parses

**Where**
- `Automation/automation/Include/l0/ASSFoundation/FoundationMethods.moon:161-176` (`getTagFromString`)
- `Automation/automation/Include/l0/ASSFoundation/Parser/Sections.moon:49-73` (`parseTags`)
- `Automation/automation/Include/l0/ASSFoundation/Parser/LineText.moon:15-42` (`getSections`)
- `Automation/automation/Include/l0/ASSFoundation.moon:102-589` (`tagMap`: 43 entries, 56 `pattern:` signatures)
- `Automation/automation/Include/l0/ASSFoundation/ClassFactory.lua:21-25` (constructor)

**What happens**
- Proves. For each tag string, `getTagFromString` first runs `str\gsub "%(([^)]*)%)?", "(%1)"`. It then walks `for _, tag in pairs @tagMap` and `for name, sig in pairs tag.signatures`, and runs `res = {str\find sig.pattern}` until one pattern matches. Each attempt builds a new table, even when nothing matches. On a hit it calls `table.remove(res, 1)` twice.
- Proves. On a hit it writes `tag.props.signature = name` into the shared tag map, then builds the tag object. `ClassFactory`'s `__call` runs `util.copy(cls.__defProps)` for each object, and `Base.getArgs` builds two more tables (`Base.moon:62-130`).
- Proves. `getSections` uses `line.text\find "{.-}"` and `\sub` for each block. Every tag block first goes through the compiled regex `tagMatchPattern\gfind`, which is compiled once at module load (good).
- How often: once per override tag in every Line a script parses with `ASS\parse line` or `LineCollection` with ASSFoundation. The cost per tag is up to 56 `find` calls and 56 tables. Unknown tags pay all 56.
- What the user sees (infers): ASSFoundation-based typesetting scripts are slow on tag-heavy Lines. Signs, karaoke and motion-tracked output can carry dozens of tags per Line and thousands of Lines. No shipped autoload macro uses ASSFoundation, but popular third-party scripts that users install do.

**Evidence**
- Proves: the double `pairs` scan, the table per attempt, and the per-object `__defProps` copy.
- Infers: on LuaJIT, `pairs` over a hash part and the closure-heavy callbacks keep this code in the interpreter (`next` and closure creation are not compiled by LuaJIT 2.1). I could not run it to confirm trace aborts.
- I checked the 56 patterns by hand for overlaps. For example, `^\\fs([%d%.]+)` cannot match `\fsp1` or `\fscx1`, and `^\\b(%d+)` cannot match `\be`, `\blur` or `\bord`. I found no tag string that two patterns both match. So today's result does not depend on `pairs` order. A test still has to prove this before any change.

**Impact:** high for users of ASSFoundation scripts. Parsing is the entry point to every ASSFoundation operation.

**Measure**
- Write a Lua script that requires `l0.ASSFoundation` and parses every Line of a 5k-Line sign file with about 20 tags per Line. Measure helper CPU time from `Run` to `Terminal`. Run it again with a tag-free file to isolate the tag cost.
- `tests/fixtures/automation-thirdparty` holds third-party scripts but no ASSFoundation benchmark. Not covered in `tests/perf`.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Local: build a prefix index once at module load. Key it by the tag name after the backslash, such as `fscx`, `1c` or `t`, take the longest match first, and list only that tag's signatures. `getTagFromString` then runs one to four `find`s. Keep the gsub, the `tag.props.signature` write, and the unknown and junk fallback unchanged.
- Replace `{str\find …}` with `start, end_, a, b, c, … = str\find …` for the largest capture count (7), and build `raw` only on a hit.
- Byte for byte: yes, if no tag string matches two patterns. Add a corpus test before the change. It should parse every tag in the `tests/fixtures` `.ass` files, plus generated edge cases, through the old and new lookup, and compare the tag class, `signature`, `raw` and `start`/`end`.
- Deeper module: see "Native ASS tag tokenizer" in the Design section.

**Risk**
- Scripts can add entries to `ASS.tagMap` at run time. The prefix index must rebuild when the map changes, or fall back to the full scan when a key is missing.
- ASSFoundation is upstream code. A local patch drifts from upstream. Offering the fix upstream is the cleaner path.

**Rust:** later. A tokenizer is a good byte-oracle candidate behind a native function, but it is new internal surface. See the Rust verdict.

---

## LUALIB-3: ASSFoundation rebuilds the effective tag state from the first section for every query, and its default-tag cache ignores the Line

**Where**
- `Automation/automation/Include/l0/ASSFoundation/Section/Tag.moon:248-260`, `Section/Text.moon:24-39` (`getEffectiveTags`, `getStyleTable`, `getTextExtents`)
- `Automation/automation/Include/l0/ASSFoundation/LineContents.moon:601-629` (`getPosition`), `:632-697` (`getDefaultTags`, `styleDefaultCache`), `:699-708` (`getTextExtents`), `:536-568` (`repositionSplitLines`), `:786-787` (`isAnimated`)
- `Automation/automation/Include/l0/ASSFoundation/TagList.moon:155-256` (`merge`)

**What happens**
- Proves. `getEffectiveTags` recurses through `@prevSection` back to the first section. At each step it builds a `TagList` and calls `merge`, which copies the tag table (`util.copy`) and, with `copyTags`, deep-copies every tag.
- Proves. `LineContents.getTextExtents` calls `section\getTextExtents` for each Text section. That calls `getStyleTable`, which calls `getEffectiveTags(false, true, false)`. For a Line with `s` sections this costs `O(s²)` merges.
- Proves. `getDefaultTags` calls `@getPosition style, …, true` before it looks in the cache. `getPosition` calls `@getEffectiveTags(-1, false, true, false)`, which walks the whole chain. A cache hit still costs `O(s)` merges, and then the position just computed is thrown away.
- Proves. `styleDefaultCache` is a module-level table (`:632`). It looks up `raw`, which ends in `_<align>` when an `\an` override differs from the style, but it stores under `style.raw` (`:641-643` against `:696`). An override Line therefore never hits the cache and rebuilds about 45 tag objects every time. Its result then sits under the plain style key.
- Proves. The cached value contains `position`, `move` and `origin`, built from the first Line's margins and alignment, and `clip_rect`/`clip_vect`, built from `PlayResX`/`PlayResY`. The key is only the style's raw text.
- How often: per `getEffectiveTags`, `getDefaultTags`, `getTextExtents`, `getPosition`, `cleanTags` (level 4) and `isAnimated` call. `repositionSplitLines` calls `getTextExtents` twice and `getEffectiveTags` once for each split Line (`:544-553`).
- What the user sees (infers): splitting or repositioning tag-heavy Lines is slow. Also, see the behaviour bug below.

**Evidence**
- Proves: the recursion, the uncached `getPosition`, the key mismatch, and what the cached value contains.
- **Pre-existing behaviour bug (proves from code, effect inferred):** a second Line with the same style but different margins, a different `\an`, or another Document's PlayRes gets the first Line's default `position`, `move`, `origin` and clip from the cache. Because the helper's Lua state outlives runs, the stale entry also survives into later runs and other Documents opened in the same session. Scripts that ask ASSFoundation for a Line's default position without `\pos` can write the wrong `\pos`.

**Impact:** medium. The speed cost is `O(s²)` per Line in operations many scripts use. The cache bug is the more important part, and it is an owner decision.

**Measure**
- Speed: a script that calls `data\getTextExtents!` and `data\getDefaultTags!` for every Line of a file whose Lines have about 10 tag sections. Measure helper CPU time.
- Bug: two Lines with the same style, one with `MarginL=0` and one with `MarginL=200`, neither with `\pos`. Call `getDefaultTags!` on both and compare `tags.position`. Then do the same across two Documents with different PlayRes, without restarting the helper.
- Not covered in `tests/perf`.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Speed, byte for byte: memoize the effective tag list per section within one `LineContents`. Clear the memo on every mutation, meaning `callback`, `insertSections`, `removeSections`, `insertTags`, `replaceTags` and `commit`. Return copies when `copyTags` is set, as today. Move the cache lookup in `getDefaultTags` before `getPosition` only when the key does not depend on the position, which needs the next item.
- Correctness, **owner decision**: key the cache by `(style.raw, align, margins, PlayResX, PlayResY)`, or cache only the style-derived tags and add the position-derived ones fresh each call. Either way, scripts that today get the stale position would get a different, correct `\pos`. This changes output.
- Memory: clear `styleDefaultCache` when `ASSFInst.cache.lastSub` changes (a new run). That keeps entries from leaking across Documents. It also changes output, because it ends the cross-run staleness.

**Risk**
- Third-party scripts may, by accident, depend on the current stale positions. Keep the bug fix behind an owner call and report it upstream.
- The memo must clear on every mutation path, including scripts that edit `section.tags` directly. A conservative memo keyed by section identity plus `#section.tags` and the tags' identity list is safer than relying on clear calls.

**Rust:** no. The work is object-graph manipulation that has to stay in Lua.

---

## LUALIB-4: BezierToText recomputes a 10,000-point curve and its arrays for every character

**Where**
- `Automation/automation/Autoload/BezierToText.lua:70-150` (`do_fx`)

**What happens**
- Proves. For every visible character that does not continue a grapheme, the loop runs `for w = 1,1/dt do b_t[w]=dt*w end` with `dt = .0001`. It then fills new `x_c` and `y_c` tables, 10,000 entries each, with the cubic Bezier formula. The curve `b_p` is fixed for the whole Line.
- Proves. It calls `aegisub.text_extents(line.styleref, char)` once per character, sometimes twice.
- Proves. It builds `linetags = linetags .. char` and `glyphLine.text = string.gsub(glyphLine.text .. … .. char, "}{", "")` inside the character loop.
- How often: for each character, the cost is 30,000 table writes, 20,000 Bezier evaluations and two new 10,000-entry tables. A Line of `c` characters costs `c` times that.
- What the user sees (infers): applying the effect to a 40-character Line runs about 800,000 Bezier evaluations and allocates 80 tables of 10,000 entries for one result. The run takes visibly long, and memory spikes until the GC runs.

**Evidence**
- Proves: the loop bounds and the per-character rebuild.
- Infers: the arrays are pure functions of `b_p` and `dt`, so computing them once per Line gives the same numbers.

**Impact:** medium. It is an occasional typesetting macro, but its cost per character is large and avoidable.

**Measure**
- Apply the macro to a Line with 60 characters and a Bezier clip. Measure the helper CPU time of the run and the helper's VmHWM.
- Not covered in `tests/perf`.

**Fix sketch** (patch; we already carry TH2 changes in this file)
- Local: compute `b_t`, `x_c` and `y_c` once per Line, after `b_p` is read, and reuse them across characters. The arc-length walk (`g`, `arc`) already carries state across characters, so it stays as it is.
- Batch the per-character widths with `aegisub.__karaskel_impl.measure_many` (`lua_helper.cpp:2190`), or keep `text_extents` and rely on the run's extents cache (AUTO-9). The widths must stay identical, and they will, because both paths measure the same strings.
- Byte for byte: yes. The same floating-point expressions run in the same order, only fewer times.

**Risk**
- None for output if the expressions are moved unchanged. Keep `b_t` global, because the script resets it per run.

**Rust:** no.

---

## LUALIB-5: `re.sub`, `re.find` and the other module-level `re` functions compile the regex on every call

**Where**
- `Automation/automation/Include/aegisub/re.moon:231-262` (`real_compile`, `invoke`, `gen_wrapper`)
- `src/helpers/lua/lua_native.cpp:244-254` (`regexCompile` → `boost::make_u32regex`)
- Bundled callers: `Include/l0/ASSFoundation/Primitive/String.moon:26` (`re.sub`), `Include/l0/Functional.moon:749-753` (`formatTimecode` → `_re.replace` with a string pattern → `re.compile` per call)

**What happens**
- Proves. `re.sub(str, pattern, …)` and the other wrappers run `real_compile(pattern, 3, flags)` on every call. That builds a new Boost `u32regex` and attaches it to `ffi.gc`.
- How often: per call. User scripts very often call `re.sub(line.text, pattern, …)` once per Line, or once per tag inside a Line.
- What the user sees (infers): scripts that use the convenience functions in loops pay a full ICU regex compile for every Line. GC pressure from `ffi.gc` finalizers adds to it.

**Evidence**
- Proves: the compile per call.
- Infers: a Boost `u32regex` compile costs much more than a match for typical patterns. I could not time it.

**Impact:** medium. The cost is wide: every script that uses `re.*` without `re.compile`.

**Measure**
- A script that calls `re.sub(line.text, "\\\\fs\\d+", "")` on each Line of a 50k-Line file. Compare its helper CPU time with the same script using one `re.compile`.
- Not covered in `tests/perf`.

**Fix sketch** (ours: the Aegisub fork copy)
- Local: in `invoke`, keep a bounded cache of compiled `RegEx` objects keyed by `pattern .. "\0" .. flags`, for example 64 entries with simple LRU eviction. Only successful compiles go into the cache, so compile errors and their error levels stay as today.
- Byte for byte: yes. A `RegEx` object holds only the compiled pattern and `_level`, and its methods do not change it. `_level` is the same for every wrapper call (3).

**Risk**
- Memory is bounded by the cache size. A script that compiles thousands of distinct patterns would evict and recompile, which is what happens today.
- `ffi.gc` finalizers run later for cached entries. That has no visible effect.

**Rust:** no.

---

## LUALIB-6: The native Yutils font asks the host for a full glyph outline just to read a width or the font metrics

**Where**
- `Automation/automation/Include/Yutils.lua:3586-3613` (HikariSub AU6 layer: `create_font` without pangocairo, non-Windows)
- `src/helpers/lua/lua_helper.cpp:2163-2188` (`textOutline` → `callHost(… HostService::TextOutline …)`)
- `src/application/automation_services.cpp:275-294`
- Caller: `Include/l0/ASSFoundation/Section/Text.moon:41-58` (`getTextMetrics`)

**What happens**
- Proves. On Linux and macOS, `metrics()` calls `outline("")` and `text_extents(text)` calls `outline(text)`. Each is a host round trip that builds the whole glyph outline drawing (`m_glyphs->outline`) and sends it back, only for the caller to keep two numbers.
- Proves. ASSFoundation's `getTextMetrics` calls `fontObj.text_extents @value`, then `fontObj.metrics!`, then `fontObj.text_to_shape @value` when bounds are wanted. That is three round trips, two of which build the same outline for the same text.
- Proves. `callHost` has no cache for `TextOutline`. `create_font` is called again for each section (`Text.moon:86-96`), so nothing carries over between calls either.
- How often: per Text section per metrics or shape query, on Linux and macOS.
- What the user sees (infers): text-to-shape and metrics scripts run slower on Linux and macOS than on Windows, and they keep the host busy, on the GUI thread if the service runs there like AUTO-9's measuring.

**Evidence**
- Proves: the round trips and the missing cache.
- Infers: the host builds the outline from FreeType glyphs. Its cost grows with the length of the text.

**Impact:** medium for Linux and macOS users of Yutils or ASSFoundation shape scripts. None on Windows.

**Measure**
- On Linux, run a script that calls `ASS.Section.Text\getTextMetrics true` on 1,000 sections. Count `HostService::TextOutline` requests (expect 3,000 today) and the helper and host time.
- `tests/fixtures/shape-kernel` has goldens for the shape kernel but no benchmark. Not covered in `tests/perf`.

**Fix sketch** (ours)
- Local, inside the AU6 layer: memoize `outline(text)` per font object in a small table local to the closure, and compute `metrics()` once per font object. `text_extents(text)` followed by `text_to_shape(text)` then costs one round trip.
- Byte for byte: yes, because the outline for a font and text does not change within a run. Do not cache across font objects. A font installed during a run is then picked up on the next `create_font`, as today.

**Risk**
- Memory: the memo lives as long as the font object, and ASSFoundation drops it after each section. A script that keeps one font and measures thousands of distinct strings would keep their outlines. Cap the memo, for example at the last 32 texts.

**Rust:** no for the Lua layer. The host glyph code is the shape kernel's concern.

---

## LUALIB-7: Aegisub-Motion's per-frame loop re-scans each Line's text once per callback pattern and creates closures in the loop

**Where**
- `Automation/automation/Include/a-mo/MotionHandler.moon:160-250` (`nonlinear`), `:122-158` (`linear`)
- Insertion of the results: AUTO-3 (`Include/a-mo/LineCollection.moon:221-245`)

**What happens**
- Proves. For each output frame of each Line, `nonlinear` runs `\interpolateTransformsCopy` or `\detokenizeTransformsCopy`, then one to three `gsub "({.-})"` passes for fades, then a `\move` gsub. It then runs `for pattern, callback in pairs @callbacks` with one `gsub` per pattern. There are up to eight patterns (`:57-87`). Each `gsub` gets a new closure built in the loop.
- Proves. Each frame builds a new `Line line, @resultingCollection, {…}` copy (`:242-247`).
- How often: per Line × per tracked frame. The output size, `Σ frames`, is inherent to frame-by-frame tracking.
- What the user sees (infers): applying motion data to long tracks is slow before the inserts even start. The per-frame string passes and closure allocation dominate the Lua side.

**Evidence**
- Proves: the passes and the closures.
- Infers: creating a closure in a loop (`FNEW`) is not compiled by LuaJIT 2.1, so these loops run in the interpreter. I could not confirm trace aborts without `-jv`.

**Impact:** medium. Aegisub-Motion is shipped and popular. The host-side insert cost (AUTO-3) is the bigger half and is already filed.

**Measure**
- Apply `tests/fixtures/motion-data` tracking (if longer than 500 frames) to 20 Lines with `\pos`, `\fscx`, `\bord` and `\frz`. Measure the helper CPU time between `Run` start and the first `subs.insert`, separately from the inserts.
- Not covered in `tests/perf`.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Local: hoist the gsub callbacks out of the frame loop. Pass the frame through an upvalue that is set before each pass, so the closures are made once per Line instead of once per frame. Make the `@callbacks` patterns an ordered list.
- Byte for byte: hoisting the closures, yes. Changing `pairs @callbacks` to a fixed order is **not automatically safe**. Today's order comes from the hash of the pattern strings. If two patterns can both touch the same text, such as `\fscx` scaling and `\[xy]?bord`, the order could matter. Keep `pairs` unless a golden test over the motion fixtures shows the same output for both orders.

**Risk**
- a-mo upstream has its own release line (1.1.2). A local patch should go upstream too.

**Rust:** no.

---

## LUALIB-8: ASSFoundation keeps the previous run's whole LineCollection alive in a module-level cache

**Where**
- `Automation/automation/Include/l0/ASSFoundation/LineContents.moon:86-94`
- `Automation/automation/Include/l0/ASSFoundation/FoundationMethods.moon:28-30` (`@cache = {}`), `:51-63` (`addStyle` writes `lastStyles`)
- `Automation/automation/Include/l0/ASSFoundation/LineBoundsBatch.moon:49-60`, `LineContents.moon:714-725` (`SubInspector` in the cache)
- `Automation/automation/Include/l0/ASSFoundation.moon:672-675` (`ASSFInst` is the registered module value)

**What happens**
- Proves. Every `LineContents.new` stores `ASSFInst.cache.lastParentCollection = line.parentCollection`, along with `lastSub` and `lastStyles`. `ASSFInst` is the module value, so the cache lives as long as the helper's Lua state.
- Proves. A `LineCollection` holds every collected `Line` in `.lines`. Each Line holds its `ASS` `LineContents` once a script parses it: sections, tags, and copied tag lists.
- How often: set on every parse. Released only when a later run of the same script replaces it.
- What the user sees (infers): after an ASSFoundation macro runs on a large selection, the helper keeps that run's parsed Lines until the script runs again. Each ASSFoundation-based script has its own helper (ADR 0006), so the held memory adds up across scripts.

**Evidence**
- Proves: the strong references and the module lifetime.
- Infers: the size is about `Σ selected Lines × (Line table + parsed sections)`. I could not measure a heap.

**Impact:** medium for memory. It lasts all session, per ASSFoundation script.

**Measure**
- Run an ASSFoundation script over 10k selected Lines. Read the helper's VmRSS after the run ends, then after `collectgarbage()` forced through a no-op macro of the same script.
- Not covered in `tests/perf`.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Local: make `lastParentCollection` and `lastStyles` weak references (keep them in a `{__mode: "v"}` side table, read through the same names). They are optimisation hints. `addStyle` and `getScriptInfo` fall back to the explicit `sub` argument or re-collect.
- Or, from the host: run a full `lua_gc(L, LUA_GCCOLLECT)` after a run's result is sent. It does not free strongly held data, so the weak-reference change is the one that matters.
- Byte for byte: **owner decision**. `getScriptInfo` with no argument uses `@cache.lastSub` (`FoundationMethods.moon:152`). If a script relies on that between runs, it would change. Today the old `subs` object is already dead after its run: `checkLive` raises "the subtitles object is no longer valid" (`lua_helper.cpp:1059-1062`). So such a call already errors, and only the memory is held.

**Risk**
- Third-party scripts may read `ASSFInst.cache` directly. The names have to stay.

**Rust:** no.

---

## LUALIB-9: DependencyControl reads and decodes the shared config file under a cross-process lock for each record, and writes every trace line to disk

**Where**
- `Automation/automation/Include/l0/DependencyControl/PackageRecord.moon:134-147` (`init`), `:236-241`, `:261-298` (`loadConfig`)
- `Automation/automation/Include/l0/DependencyControl/ConfigHandler.moon:88-104` (`@get`), `:157-205` (`__readFile`), `:436-450` (`load`)
- `Automation/automation/Include/l0/DependencyControl/Lock.moon:253-302` (`lock`, polling every 250 ms), `:16`
- `Automation/automation/Include/l0/DependencyControl/Logger.moon:56-96` (`logEx`), `config-schema.moon:23-26` (`logging.toFile: true`)
- `Automation/automation/Include/l0/DependencyControl/Updater.moon:136-162` (`scheduleUpdate`), `PackageRecord.moon:473-479` (`processHooked`)

**What happens**
- Proves. Each `DependencyControl{…}` record calls `loadConfig`. For an installed record, that runs `@config\load!`. `ConfigHandler.load` runs `__readFile`, which takes the global file lock, reads the whole shared config file, and decodes it with `dkjson.decode` (pure Lua). The handler is cached per path, but the read and the decode are not. A record whose fields differ from the file also calls `writeConfig` under the lock.
- Proves. Loading Aegisub-Motion creates its own macro record, and each of the 9 `a-mo.*` modules it requires creates its own record when it loads. ASSFoundation adds its own record plus Functional, a-mo.Line, a-mo.LineCollection and SubInspector. 19 files in the shipped tree create records. DependencyControl itself requires about 30 sub-modules first (AUTO-8).
- Proves. `Lock.lock` logs `trace` for "trying" and "attained", and `release` logs "released". The global config has `logging.toFile: true`. In `logEx`, a file write happens for every level up to `maxToFileLevel = 5`, and trace is level 5. So each lock cycle makes about three `handle\write(line)\flush!` calls, each with an `os.date` call. The window drops trace through `traceLevel` in `debugOut`, but the file does not.
- Proves. When the lock is held by another helper, `lock` sleeps 250 ms per try (`Timer.sleep`). At start-up, AUTO-8's 14 helpers load at once, and every DependencyControl script contends for the same lock file.
- Proves. `init` runs once per helper. It calls `@logger\trimFiles!`, which lists the log folder and calls `lfs.attributes` (three stats each, see LUALIB-12) on every log file, and `fileOps.runScheduledRemoval`.
- Proves. Every DependencyControl macro run first calls `scheduleUpdate`. Once the check interval passes (302,400 s, 3.5 days), that saves the config and runs an `UpdateTask` synchronously, with network feed fetches, before the macro body starts.
- How often: per record at helper start. Per lock cycle for the log writes. The update check is once per 3.5 days per record.
- What the user sees (infers): DependencyControl scripts start slowly, and the cost grows with the number of records and the size of the shared config file. At start-up, helpers can wait on each other in 250 ms steps. About once every 3.5 days, the first macro click blocks on network update checks.

**Evidence**
- Proves: the per-record read and decode, the lock tracing to file, the 250 ms poll, and the synchronous update check.
- Infers: the wait time at start-up depends on how the helpers' loads overlap. I could not measure lock contention.

**Impact:** medium. It runs at every start for every DependencyControl script and at each Toolbox open. It is not on the GUI thread.

**Measure**
- Cold start with the shipped autoload set. Count `__readFile` calls and lock waits per helper by grepping the DependencyControl trace log under `?user/log`. Each lock cycle writes its trace lines. Measure each DependencyControl helper's time from `Load` to its `loaded()` reply.
- Not covered in `tests/perf`. AUTO-8's start-up measure would include it.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Local: in `ConfigHandler.load`, skip the read and decode when the file's mtime and size match the last read, and reuse the decoded table. Writers already go through the same handler and update the cache. Byte for byte: yes for the config values. The risk is that the mtime resolution misses a quick external write. Compare size too, and re-read under the lock before any write, which `save` already does.
- Local: do not write `trace` lines to the file unless the configured `defaultLevel` is trace. This **changes the log file content**. It is an owner decision, because DependencyControl users read these files when filing bugs.
- Local: lower the lock poll interval from 250 ms to something like 10–20 ms with backoff. Behaviour stays the same and waits get shorter.
- Leave the update check alone. Its timing is DependencyControl's documented behaviour.

**Risk**
- DependencyControl 0.9.1 is pinned with 12 DC1 fixes. More patches add to the drift. Offer the mtime cache upstream.
- #1640 (DependencyControl screenshots, beta.8) touches the Toolbox's Update Script dialog. These fixes don't change dialogs.

**Rust:** no.

---

## LUALIB-10: `unicode.len` and `unicode.chars` call the type-checked `charwidth` for every character

**Where**
- `Automation/automation/Include/aegisub/unicode.moon:76-114`
- `Automation/automation/Include/aegisub/argcheck.moon:26-71`
- Copies with the same shape: `Include/l0/Functional.moon:808-827` (`toCharTable`, `sub`, `reverse`), `Include/l0/ASSFoundation/Common.lua:327-347`, `Include/l0/ASSFoundation/Section/Text.moon:10-13` (`len` through `__index`), `:98-108`

**What happens**
- Proves. `len` iterates `unicode.chars s`, and each step calls `unicode.charwidth s, i`. That function is wrapped by `check'string ?number'`, which per call does `select '#', ...`, loops over the checks, and calls each check through `select i, ...`.
- Proves. Functional's and Common.lua's `toCharTable` call `charwidth(s\sub(charStart, charStart))`, which makes a one-byte substring per character, and build a table of all characters. `unicode.sub` builds that whole table on every call. ASSFoundation's `splitAtIntervals` calls `unicode.sub` once per split piece (`LineContents.moon:501`), so splitting a section into `k` pieces costs `O(k × L)`.
- How often: per character for `len`, `chars` and `toCharTable`. Karaoke and typesetting scripts call `unicode.len` per syllable or per Line.
- What the user sees (infers): a constant tax on text-heavy scripts. Not visible alone.

**Evidence**
- Proves: the checked call per character and the per-character substring.

**Impact:** low.

**Measure**
- A script that calls `unicode.len` on every Line of a 50k-Line file. Compare helper CPU time with an unchecked local `charwidth`.

**Fix sketch**
- `aegisub/unicode.moon` (ours): inside `chars` and `len`, call a local unchecked `charwidth_impl`. The outer `check'string'` already guarantees a string. Keep the public `unicode.charwidth` checked. Byte for byte: yes, with one edge case. A script that replaces `unicode.charwidth` and expects `len` to call its version would see a difference. Note it, but I don't know of any script that does this.
- Functional and Common.lua (vendored, **upstream-only or patch**): use `charwidth(s, charStart)` instead of the one-byte substring. Same result.

**Risk**
- The edge case above.

**Rust:** no.

---

## LUALIB-11: Every DependencyControl record runs a failing `require` for a test suite that isn't shipped

**Where**
- `Automation/automation/Include/l0/DependencyControl/PackageRecord.moon:399-410` (`registerTests`), `:440-447` (`register`), `:459-460` (`registerMacro`)
- `Automation/automation/Include/l0/DependencyControl/UnitTestSuite.moon:769-793`
- Host probe cost: AUTO-8 (`lua_helper.cpp:869-907`, `moduleFile`)

**What happens**
- Proves. `register` and `registerMacro` call `registerTests`. That runs `xpcall UnitTestSuite\require, …, "DepUnit.<section>.<namespace>"`. The shipped tree has no `DepUnit` folder, so every one of these `require` calls fails after it has gone through every searcher and every `package.path` and `package.cpath` entry.
- Proves. The result is cached per record (`@haveTestSuite = false`), so each record pays once.
- Proves. The `test/` folders (DependencyControl 37 files and 8,758 lines, MoonCats 5 test files and about 1,190 lines, Toolbox `test.moon`) ship in the package (`cmake/HikariInstall.cmake:18` installs the whole tree), but nothing loads them by the default identifier.
- How often: once per record per helper start. About 37 records for a script that uses ASSFoundation and Aegisub-Motion modules.
- What the user sees (infers): a few hundred failed `stat`s per DependencyControl helper at start. It adds to AUTO-8.

**Impact:** low.

**Measure**
- `strace -f -e trace=stat,newfstatat,openat` on one `hikari-lua-helper` loading the a-mo macro. Count the `DepUnit` probes.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Local: before the `require`, check once per helper whether a `DepUnit` folder exists in any include path, and skip if none does. Byte for byte: yes. A user who installs DepUnit suites still gets them.
- Packaging (owner decision): leave the test folders out of the release. That frees disk space but takes DependencyControl's self-test menu away from users who run it.

**Risk**
- `DEPCTRL_UNIT_TEST_SUITE_REQUIRE_IDENTIFIER` can point elsewhere (`UnitTestSuite.moon:781-785`). Skip the shortcut when that global is set.

**Rust:** no.

---

## LUALIB-12: `lfs.attributes(path)` with no field makes three separate native stat calls

**Where**
- `Automation/automation/Include/aegisub/lfs.moon:44-65`
- `src/helpers/lua/lua_native.cpp:435-437` (`get_mtime`, `get_mode`, `get_size`)
- Callers: `Include/l0/DependencyControl/Logger.moon:276-281` (`trimFiles`), `file-ops.moon`

**What happens**
- Proves. With no field, `attributes` calls `impl.get_mode`, `impl.get_mtime` and `impl.get_size` in turn. Each one queries the filesystem separately.
- How often: per call. `trimFiles` calls it once per log file at each DependencyControl helper start, for up to `maxFiles = 200` files.

**Impact:** low.

**Measure**
- Count `stat` calls while a DependencyControl helper starts with 200 log files present.

**Fix sketch** (ours)
- Add one internal native function to `aegisub.__lfs_impl` that returns mode, mtime and size from one `std::filesystem::status` plus `last_write_time` and `file_size`. `__lfs_impl` is private (two leading underscores), so no public API changes. Output stays the same, except the three values now come from one point in time instead of three, which only matters if the file changes mid-call.

**Risk**
- Minimal. The public `lfs` stays the same.

**Rust:** no.

---

## LUALIB-13: Kara Effector builds per-character text by concatenation and measures each character twice

**Where**
- `Automation/automation/Include/effector-auto4.lua:10169-10200` (char), `:10140-10160` (syl), `:10225-10240` (word), and the `roma`, `kata` and `hira` blocks to `:10400`, plus `:15525-15570`

**What happens**
- Proves. In each per-character loop, `linefx_tbl.char.text = linefx_tbl.char.text .. linefx_tbl.char[ i ].text:gsub( "KEfx", "" )` grows a string one piece at a time. For each character it calls `aegisub.text_extents` twice (`text1`, `text2`), plus several `gsub` and `format` calls.
- Proves. `effector-auto4-lazy.lua` (ours) already defers loading the 16,673-line file until a template first uses it. This finding is about run cost only.
- How often: per character per Line in a Kara Effector run. Concatenation is `O(c²)` bytes per Line for `c` characters. Lines are short, so the quadratic part stays small.

**Impact:** low. The extents calls hit the run cache (AUTO-9) for repeated characters.

**Measure**
- A Kara Effector template in char mode over 500 karaoke Lines. Measure helper CPU time and count `TextExtentsMany` texts.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Collect pieces in a table and `table.concat` once after the loop. Byte for byte: yes.
- Batch the extents through `measure_many`. The widths stay the same.

**Risk**
- The file is large, upstream-maintained and lightly tested here. Patch only with a template golden.

**Rust:** no.

---

## LUALIB-14: DependencyControl's JSON decoder runs in pure Lua although LPeg is preloaded

**Where**
- `Automation/automation/Include/l0/dkjson/vendor/dkjson.lua:2`, `:669-670` (`use_lpeg`)
- `src/helpers/lua/lua_native.cpp:486` (`lpeg` preloaded)
- Callers: `ConfigHandler.__readFile` (LUALIB-9), `Lock.__writeHolder` (`json.encode`), a-mo `revert` (`json.decode .extra['a-mo']` once per tracked Line, `Autoload/a-mo.Aegisub-Motion.moon:660`, `:677`)

**What happens**
- Proves. `always_use_lpeg = false`, and nothing calls `json.use_lpeg()`. Decoding scans with `string.find` in Lua.
- How often: per config read and per tracked Line on a-mo Revert.

**Impact:** low. LUALIB-9's cache would remove most config decodes.

**Fix sketch** (vendored, so **upstream-only or patch**)
- Owner decision: call `use_lpeg()` once in `l0/dkjson.moon`. The decoded values are the same, but dkjson's LPeg path reports parse errors with different text and positions, so the error messages scripts can see would change.

**Risk**
- Error text changes, as above.

**Rust:** no.

---

## Checked with no finding

- `select-overlaps.moon`: one pass and one sort. It reads `subs[i]` only for selected Lines.
- `unicode-monkeypatch.lua`: wraps `io.open`, `os.rename`, `os.remove` and `os.execute` once at load, only on Windows with a non-UTF-8 code page. Each call costs one `MultiByteToWideChar`, which is fine.
- `utils-auto4.lua`, `unicode.lua`, `lfs.lua`, `re.lua`: aliases only.
- `effector-auto4-lazy.lua`: copies `_G` twice, once on first use. Fine.
- ASSFoundation `Sections.tagMatchPattern`: compiled once at module load.
- `progress.set` per Line in a-mo and skew gradient: the helper drops repeats within the same whole percent (`lua_helper.cpp:447-456`).
- `Logger.dumpToString`, `Functional.list.*`, `Functional.table.*`: linear in their input. They are used outside hot loops in the shipped code.
- `a-mo/DataHandler.moon`, `ShakeShapeHandler.moon`: parse the tracking data once per paste. `table.insert` and `gsub`-as-iterator are linear.
- `MoonCats/**`: no shipped macro requires it at run time. It costs disk space only.
- `ASSFoundation/Common.lua`: no shipped module requires `l0.ASSFoundation.Common`. Its `toCharTable` shape is noted under LUALIB-10.

---

## Design: shallow modules whose cost spreads, and deeper ones that would hold the fix

### Native ASS tag tokenizer (LUALIB-2, and parts of AUTO's templater)

ASSFoundation's tag lookup is shallow. The interface is "give me a tag string", but every caller pays the full table scan, because the implementation is just the table. The same splitting of `{…}` blocks and `\tag` runs is reimplemented in a-mo (`Line.moon`, `Tags.moon`), BezierToText, skew gradient, Kara Effector and the native templater.

Proposed interface, private and with a Lua fallback, following the `aegisub.__shape_impl` and `aegisub.__karaskel_impl` precedent:

```lua
-- aegisub.__ass_impl.split_tags(block) -> { {name, start, finish, raw1, raw2, ...}, ... } | false
```

- `name` is the ASSFoundation signature key (`fontsize`, `color1` …) from a table the Lua side passes in once.
- What moves behind it: the prefix dispatch and capture extraction, done once in C++ over the bytes.
- Seam: `ASS.getTagFromString` and `Sections.parseTags` call it when it exists and the tag map has not been changed, and otherwise fall back to the Lua scan. The byte oracle is the current Lua scan over a tag corpus.
- Leverage: one tokenizer for ASSFoundation and, later, a-mo and the templater. Locality: the tag grammar lives in one place, next to its golden test.
- **API:** as a private `__` field, it is internal. If it were exposed as a documented `aegisub.*` function, it would be **new API surface at version 1** and need an owner decision. I recommend keeping it private.

Do the prefix index in Lua first (LUALIB-2). Build the native tokenizer only if the Lua fix still leaves parsing dominant.

### ASSFoundation effective-state memo (LUALIB-3)

`getEffectiveTags` is shallow in the same way. Every query rebuilds state from section 1. A per-`LineContents` memo of effective `TagList`s, indexed by section and cleared by every mutating method, would turn `O(s²)` into `O(s)`. The fix has to live inside `LineContents` because only it sees every mutation. That is the right place for depth, but it is vendored code.

### Bounded caches in the Aegisub fork libraries (LUALIB-5, LUALIB-6)

`aegisub/re.moon` and the Yutils AU6 layer are ours and small. A bounded memo inside each gives every script the gain with no interface change.

---

## Area map

| Module | Files in gap list | Lines | How covered |
|---|---|---|---|
| Autoload macros: a-mo, BezierToText, select-overlaps, skew gradient | 4 | 2,130 | Hot paths read. a-mo: start, `revert`, validation. BezierToText: `:1-160`. skew gradient: main loop `:364-645`. select-overlaps in full. |
| Aegisub fork shims: `aegisub/argcheck`, `internal/argcheck`, `lfs`, `unicode`, `unicode.lua`, `lfs.lua`, `utils-auto4.lua`, `unicode-monkeypatch.lua` | 8 | 589 | Read in full. |
| a-mo modules: ConfigHandler, DataHandler, DataWrapper, Math, MotionHandler, ShakeShapeHandler, Statistics, TrimHandler | 8 | 1,173 | MotionHandler and ShakeShapeHandler in full. DataHandler parse path. The rest by loop and I/O scan. |
| ASSFoundation entry and classes | 20 | 3,782 | `ASSFoundation.moon` tag map and set-up, FoundationMethods, LineContents, TagList `:1-330`, Base, ClassFactory, Parser/*, Section/Text, Section/Tag tail, Tag/Base head, LineBounds, LineBoundsBatch, Common.lua parts read. Draw/* and the small Tag/* classes by loop scan. |
| DependencyControl sources | 39 | 11,000 | Logger in full. PackageRecord, ConfigHandler, Lock, Updater, UnitTestSuite hot parts read. Others by grep (see below). |
| DependencyControl tests | 37 | 8,758 | By name and size. Not loaded at run time (LUALIB-11). |
| MoonCats and its tests | 10 | 4,124 | By name and require graph. Not loaded at run time. |
| JSON: `dkjson.moon`, `dkjson/vendor/dkjson.lua`, `json/encode/output_utility.lua` | 3 | 1,054 | Wrapper read. Vendor LPeg switch checked. |
| Functional, AegisubShims | 2 | 910 | Read in full. |
| Kara Effector and its lazy loader | 2 | 16,772 | Lazy loader read. Effector by grep plus the per-unit loops `:10140-10400`. |
| Yutils | 1 | 3,621 | HikariSub native layer `:3541-3617` read. The Lua shape code is covered by the AU6 native kernel. |
| FFI module loaders: BM, DM, PT, requireffi | 4 | 608 | By loop and I/O scan. |
| LibLyger | 1 | 363 | By grep for loops and inserts. |
| **Total** | **139** | **about 55k** | |

## Only skimmed

- `Include/effector-auto4.lua`, outside `:10140-10400` and `:15460-15570`.
- `Include/Yutils.lua`, outside the HikariSub layer.
- DependencyControl: `Downloader`, `UpdateFeed`, `UpdateTask`, `FeedInventory`, `FeedLoader`, `FeedTrust`, `FileCache`, `FileLock`, `file-ops`, `JsonSchema`, `SemanticVersion`, `Enum`, `Accessors`, `ConfigView`, `config-schema`, `ScriptUpdateRecord`, `ScriptTargetFilter`, `release-notes`, `ZipArchiver`, `GitRepository`, `NamedSemaphore`, `ModuleProvider`, `ModuleLoader`, `Stub`, `Finalizer`, `EventEmitter`, `domain`, `Constants`, `helpers/*`, `shims/*`. These run at install, update or Toolbox time, and their start cost is counted in LUALIB-9 and AUTO-8.
- All of `Include/l0/DependencyControl/test/**` and `Include/l0/MoonCats/**` (not loaded at run time).
- `Include/l0/dkjson/vendor/dkjson.lua` beyond the LPeg switch.
- `Include/a-mo/ConfigHandler.moon`, `DataWrapper.moon`, `Math.moon`, `Statistics.moon`, `TrimHandler.moon`.
- `Include/BM/BadMutex.lua`, `DM/DownloadManager.lua`, `PT/PreciseTimer.lua`, `requireffi/requireffi.lua`.
- `Include/lyger/LibLyger.moon`, `Include/json/encode/output_utility.lua`.
- ASSFoundation `Draw/*` and the small `Tag/*` classes, `TagList.moon:330-465`, `ASSFoundation.moon:200-560` (tag map entries, checked for patterns only).
- `Autoload/a-mo.Aegisub-Motion.moon:80-650` (dialogs and apply set-up), `Autoload/BezierToText.lua:160-479`, `Autoload/skew gradient.lua:1-363` and `:645-840`.

## Top 5

1. LUALIB-1: `skew gradient` sends one progress-task event per Line of the whole file. With AUTO-6, that is `O(n²)` work on the GUI thread for a one-Line run.
2. LUALIB-2: ASSFoundation tries up to 56 Lua patterns and builds 56 tables for every override tag it parses.
3. LUALIB-3: ASSFoundation rebuilds effective tag state from section 1 for every query. Its default-tag cache, which lives across runs, hands one Line's default position and clip to other Lines and Documents. That is a pre-existing bug and an owner decision.
4. LUALIB-5: module-level `re.*` calls compile a Boost ICU regex on every call.
5. LUALIB-4: BezierToText rebuilds a 10,000-point curve for every character.

## Rust verdict for the area

- **These Lua and MoonScript libraries:** not applicable. They must stay Lua for script compatibility, and the Lua API stays at version 1.
- **Native helpers exposed through the Lua API:** one candidate is worth it later. That is the ASS override tag tokenizer behind a private `aegisub.__ass_impl` (Design section), with the current Lua scan as its byte oracle. It is Qt-free, parses untrusted bytes, and can be checked byte for byte, which fits #1311. It would live in the C++ Lua helper, so a Rust version needs a cxx bridge called from that C function, and `unsafe` stays in the bridge crate. Do the Lua prefix index (LUALIB-2) first, and decide afterwards. A public `aegisub.*` function would be new API surface at version 1 and needs the owner.
- **`aegisub/re`, `unicode`, `lfs` natives:** no. They wrap Boost.Regex and ICU behaviour that ADR 0006 and AUTO's verdict keep in C++.
- None of the findings above needs Rust to fix.

## Fixes that keep script-visible behaviour byte for byte

Safe as sketched: LUALIB-1 (host throttle and script move change only progress text), LUALIB-2 (once the corpus test proves no pattern overlap), LUALIB-3 speed memo, LUALIB-4, LUALIB-5, LUALIB-6, LUALIB-7 closure hoisting, LUALIB-9 mtime cache and lock interval, LUALIB-10 (except a script that replaces `unicode.charwidth`), LUALIB-11 skip, LUALIB-12, LUALIB-13.

Owner decisions:
- LUALIB-3: fixing the default-tag cache key changes the `\pos` and clips that scripts get. Today's output is wrong but scripts may depend on it.
- LUALIB-7: changing `pairs @callbacks` to a fixed order could change a-mo output.
- LUALIB-8: weak cache references change `getScriptInfo()` with no argument between runs.
- LUALIB-9: dropping trace lines from the DependencyControl log file changes the log content.
- LUALIB-11: leaving test folders out of the package removes DependencyControl's self-test menu.
- LUALIB-14: LPeg decoding changes JSON error text.

Vendored files, **upstream-only or patch**: LUALIB-1 (script part), LUALIB-2, -3, -4, -7, -8, -9, -11, -13, -14, and the Functional and Common.lua parts of -10.

Open cards checked: beta.8 #1642 (script dialog drop-down) and #1640 (DependencyControl Update Script screenshots) do not collide with these fixes. The beta.9 list has no automation-library card.
