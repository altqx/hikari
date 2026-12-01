# `.hss` generated output, seeds and comments: prior art

Researched 2026-12-01 for [#859](https://github.com/altqx/hikari/issues/859). This is the second note on `.hss`, after [hss-format.md](hss-format.md). It takes the decisions below as given:

- `.hss` is a custom line-based block syntax. A Line block is `@id start end`, then `key: value` fields, then `> ` text lines with ASS override tags kept verbatim.
- Generated Lines (karaoke templater output, node-effect output, per-frame motion Lines) are never stored in the `.hss`. The app regenerates them, or reads them from a cache or the last compiled output.
- Both comment Lines and comments in the file syntax exist.
- Same `.hss` and same app version give the same ASS bytes.

This note covers:

1. caching generated output;
2. reproducible random seeds;
3. comments in the file syntax and keeping them on save;
4. comment Lines;
5. the karaoke templater's data model;
6. motion-tracking data;
7. groups as begin/end ranges.

It ends with the open choices. It does not make them. Repo paths are at main `a6d62e58e`.

Sources. Source links pin these commits. Each prefix stands for the URL after it.

- `LJ/` LuaJIT `v2.1` at `b82d612fe` (2026-11-28): `https://github.com/LuaJIT/LuaJIT/blob/b82d612fe6d4d9901e63cb9fb9d7ddd201b03180/`
- `LJ0/` LuaJIT `v2.0` at `d7b8df8ed` (2026-11-19): `https://github.com/LuaJIT/LuaJIT/blob/d7b8df8edd962bd5acb800c86be5ad88d407bd37/`
- `L54/` Lua 5.4.9 (`312b9efaa`): `https://github.com/lua/lua/blob/312b9efaa1061c2c4cad08554dbc1351c3270eef/`
- `L53/` Lua 5.3.6 (`75ea9ccbe`): `https://github.com/lua/lua/blob/75ea9ccbea7c4886f30da147fb67b693b2624c26/`
- `A/` Aegisub v3.5.1, commit `088ca6caa`: `https://github.com/TypesettingTools/Aegisub/blob/088ca6caa878209e279871f8897273f49342372b/`. The first note's `b7b3ffa4f` is the annotated tag object of the same tag.
- `AF/` arch1t3cht's Aegisub, `feature` at `2cdf00436` (as in the first note): `https://github.com/arch1t3cht/Aegisub/blob/2cdf00436027383d0c7680e79890af13ef60f935/`
- `LA/` libass `841c52561` (as in the first note): `https://github.com/libass/libass/blob/841c52561c39df6767e3948efa8e5307efb11f1f/`
- `AM/` Aegisub-Motion `master` at `ce44cf913` (2026-11-04): `https://github.com/TypesettingTools/Aegisub-Motion/blob/ce44cf9131de649454422a35bb496e4b394dcd2b/`
- `OX/` The0x539's Aegisub-Scripts at `15518cbb7` (2026-05-07): `https://github.com/The0x539/Aegisub-Scripts/blob/15518cbb7c9de8f66cd038f422904785c0880a81/`
- `KO/` karaOK at `f749c4fa6` (2024-08-16): `https://github.com/logarrhythmic/karaOK/blob/f749c4fa64e73a7c4fd38fe2c194c875b4e6c962/`
- `GE/` Godot `master` at `277de8654`: `https://github.com/godotengine/godot/blob/277de86547d2db2477cf1c3bc4135c801bb064d0/`
- `G/` godot-docs at `a2772d72d` (as in the first note): `https://github.com/godotengine/godot-docs/blob/a2772d72d17da9186e374e348a15a7f6d0d80b2a/`
- `RE/` Remote Execution API at `e0c0554bf` (2026-11-10): `https://github.com/bazelbuild/remote-apis/blob/e0c0554bfc8a37abf336c3e78070684367738e1d/`
- `SC/` sccache at `b49981f07`: `https://github.com/mozilla/sccache/blob/b49981f0719462b8539126a07931b2ba133218e9/`
- `RA/` rust-analyzer at `54bb01f63`: `https://github.com/rust-lang/rust-analyzer/blob/54bb01f6367c1a97950a18ab93190e38db17ee3e/`
- `K/` KDL spec repo at `89c1087d5` (as in the first note): `https://github.com/kdl-org/kdl/blob/89c1087d5e7f530de328f18b6a0fad54ca8ea227/`
- `TL/` TOML spec at tag `1.1.0`: `https://github.com/toml-lang/toml/blob/1.1.0/`
- ruamel.yaml 0.19.1, the source distribution from [PyPI](https://pypi.org/project/ruamel.yaml/0.19.1/).
- Vendor docs and specs (ninja-build.org, bazel.build, ccache.dev, docs.unity.com, reproducible-builds.org, specifications.freedesktop.org, bford.info, doc.qt.io, eel.is, open-std.org, gcc.gnu.org, cppreference.com, docs.godotengine.org, sidefx.com, prng.di.unimi.it, learn.microsoft.com, docs.rs, yaml.dev, docs.python.org, vimhelp.org, code.visualstudio.com, aegisub.org, bitop.luajit.org, w3.org) were fetched on 2026-12-01.

The ASS spec is cited from the same Word mirror as the first note, `ass-specs.doc` ([mirror](http://moodub.free.fr/video/ass-specs.doc)); its text was read with `strings`. gnu.org did not answer again, so the glibc manual is not cited; §2.4 uses a published accuracy survey instead. Adobe publishes no spec for its keyframe clipboard text (§6.1). docs.blender.org refused the fetch (HTTP 403), so Blender is not cited.

No binaries from the clones were run. The merge experiment in §7.3 used the local `git` 2.56.1.

---

## 0. Summary

- **Build caches decide validity from a key, not from the output.** ninja compares mtimes and the recorded command line. ccache, sccache and Bazel hash the inputs, the tool and its flags. Godot and Unity add the importer's version and settings, and Godot checks an MD5 of the source and of the outputs. Each one fails open to a rebuild when something is missing (§1.1).
- **Template output reads more than the template.** The stock templater reads Script Info, styles, the video size, font metrics through `text_extents`, every karaoke Line's place in the file, and the global Lua `math.random` state. It also writes `-furigana` styles. A cache key has to cover all of these, or it has to refuse to cache (§1.2).
- **No build system found trusts a stamp inside the output alone.** Godot keeps the source MD5 next to the output, in `.godot/imported/*.md5`, not in the `.import` file. Reading generated Lines back from a compiled ASS would need a stamp that survives other editors. Aegisub drops `;` comment lines in `[Script Info]` and whole unknown sections on load, but keeps unknown `Key: value` lines (§1.4).
- **LuaJIT's `math.random` is portable but global.** The same seed gives the same sequence on every platform, as the docs say. An unseeded LuaJIT state starts from a fixed seed (0.0). PUC Lua 5.4 seeds from the time and an address. But the stock templater gives templates the one shared `math` table, so a template's numbers depend on every earlier call since the script loaded. The0x539's templater reseeds from `os.time()` on each run (§2.1, §2.2).
- **The app's node engine already uses the "master seed plus hashed identity" model.** It mixes the graph seed, the node, the karaoke Line's start and text and the unit with a SplitMix64-style finaliser. That matches Houdini's per-primitive seeds and Godot's advice to hash seeds (§2.3).
- **Integer PRNGs are portable. Floats and distributions are not.** `std::mt19937`'s output is fixed by the standard. The distributions' algorithms are implementation-defined. `generate_canonical` is fixed exactly only in the current C++26 draft (P0952R2). `math.sin` in LuaJIT calls the platform libm, and libms differ: glibc's double `sin` errs up to 0.516 ulp, Microsoft's 0.799 ulp (§2.4).
- **Lossless trees keep comments by attaching them to tokens or nodes.** Roslyn gives a token its trailing trivia up to the end of the line and the next token everything after. rust-analyzer attaches comments directly above an item unless a blank line separates them. ruamel.yaml offers both "to the previous node" and "to the next node" policies. Godot's `.tscn` and Python's `configparser` drop comments on save (§3.1, §3.2).
- **Trailing comments need escaping that verbatim values cannot have.** TOML can do it only because its values are quoted. `configparser` turns inline comments off by default because "config parsers don't support escaping of comment prefixes". ASS text holds `#` (karaoke multi-highlight), `;` and `//` (§3.4, §3.5).
- **Comment Lines are a format feature, not a convention.** SSA defines `Comment:` as an event with "the same information" that is "ignored during script playback". libass skips them. Aegisub's SRT, EBU STL and other exporters strip them. WebVTT `NOTE` blocks and XML comments in TTML are dropped by parsers (§4).
- **Begin/end markers merge badly.** In the experiment, two branches that each added a group merged cleanly into crossing ranges that no tree can hold. Adding a group and deleting or inserting next to its last member conflicted. A group as a field on each Line merged cleanly (§7.3).

---

## 1. Caching generated output

### 1.1 How build tools decide a cached output is still valid

- **ninja.**
  - Dirty checks are by "file modification times". An output is rebuilt "when the output files are missing or when the inputs change" ([ninja manual](https://ninja-build.org/manual.html) v1.13.1, "Conceptual overview", "Build statements").
  - The command line is an input too. ".ninja_log" keeps "the command used to build" each file, so ninja "can know when an existing output was built with a different command line" ("The Ninja log").
  - `restat`: ninja re-stats outputs after a command, and "each output whose modification time the command did not change will be treated as though it had never needed to be built". Dependents can then be skipped ("Rule variables").
  - Header dependencies found while compiling go into `.ninja_deps` (`deps = gcc` or `msvc`). The depfile is read "immediately after the compilation finishes" and deleted ("C/C++ header dependencies").
  - `generator` outputs "will not be rebuilt if the command line changes" ("Rule variables").
- **Bazel and the Remote Execution API.**
  - "Each action has inputs, output names, a command line, and environment variables." The action cache maps "action hashes to action result metadata". Outputs live in a content-addressable store (CAS) by hash ([Bazel remote caching](https://bazel.build/remote/caching), "Overview").
  - The REAPI `Action` holds `command_digest`, `input_root_digest` (a Merkle tree of every input file), `timeout`, `do_not_cache`, `salt` and `platform`. An `Action` is "identified by the digest of [its] wire format encoding". "Ideally, all `Action`s will be reproducible so that serving a result from cache is always desirable and correct" (`RE/build/bazel/remote/execution/v2/remote_execution.proto#L656-L746`).
  - The `Command` holds `arguments`, `environment_variables`, `output_paths` and `working_directory` (same file, `#L749-L886`).
  - The timeout is part of the key on purpose. Otherwise a cached result from a longer timeout would hide "the fact that the timeout is too short" (`#L706-L714`).
  - `salt` places an action "into a separate cache namespace". It allows "disowning an entire set of ActionResults that might have been poisoned by buggy software" (`#L723-L729`).
  - The known gap: "Bazel currently does not track tools outside a workspace", so users with different compilers "will wrongly share cache hits". Only variables listed with `--action_env` enter the key (Bazel remote caching, "Known issues").
- **ccache.**
  - Always hashed: the compiler's "size and modification time (or other compiler-specific information specified by **compiler_check**)", its name, and files listed in `extra_files_to_hash` ([ccache manual](https://ccache.dev/manual/latest.html) 4.14.4, "Common hashed information").
  - Direct mode adds the source file and options, then looks up a "manifest" of include file paths and their hashes. "The current contents of the include files are then hashed and compared". On no match, it "falls back to running the preprocessor" ("The direct mode").
  - Preprocessor mode hashes the `-E` output, the options except include-related ones, and the preprocessor's stderr ("The preprocessor mode").
  - Locale variables count unless `sloppiness=locale` is set ("Ignores locale environment variables") ("Configuration options").
- **sccache.** For C and C++ it hashes the preprocessed file plus: the compiler binary's hash, the assembler, the language, the input file name ("since the compiler records it in the object file"), the preprocessor and dependency arguments, extra files, coverage mode, colour mode and environment variables (`SC/docs/Caching.md#L24-L49`).
- **Godot.**
  - A source asset has a committed `<file>.import` beside it. The imported output and an `.md5` file go into `res://.godot/imported/`, named `<file>-<md5 of its path>` (`GE/core/io/resource_importer.cpp#L541-L543`; `G/tutorials/assets_pipeline/import_process.rst#L95-L113`).
  - The quick check trusts mtimes: if the source and `.import` mtimes match the editor's cache, "the files in .godot/imported ... should all be valid" (`GE/editor/file_system/editor_file_system.cpp#L562-L580`).
  - The full check (`#L582-L748`) reimports when: the `.import` file's MD5 changed; there is no `uid` ("old format"); an output file is missing; the importer is gone; `importer->get_format_version()` is newer; the import settings are no longer valid; the source moved; the source MD5 differs from `source_md5`; or the outputs' MD5 differs from `dest_md5`.
  - The MD5s live in the separate `.md5` file, "so the import parameters aren't dependent on the file version" (`#L695`). The brief's `[deps] source_md5` in the `.import` file is not where current Godot keeps it.
- **Unity.**
  - `Library/SourceAssetDB` holds "last modified date, a hash of the file's contents, GUIDs". `Library/ArtifactDB` holds "the import dependency information, artifact meta-information and a list of artifact files". "Make sure to exclude these database files from version control" ([Unity 6.6 Asset Database contents](https://docs.unity.com/en-us/engine/6000.6/manual/assets-and-media/asset-database/contents)).
  - Static dependencies: "The name of the asset", the importer's ID and version, and "The currently selected build target platform". Dynamic dependencies are found during import: other assets, or global state such as "the project's color space, the graphics API, the scripting runtime version" ([Refreshing the Asset Database](https://docs.unity.com/en-us/engine/6000.6/manual/assets-and-media/asset-database/refreshing)).
  - Artifacts "are treated as cached data because Unity can always regenerate them" (contents page).
- **The app today.**
  - The MoonScript compile cache keys an entry on the compiler's identity (`size-fnv1a(compiler source)`) and the file name, and accepts it only if the stored compiler, file and source text all match (`src/application/compile_cache.cpp:92-110`).
  - `NodeEffectCache` keys each Emit's Lines on the graph name and seed, the Emit's upstream signature, the karaoke Line's signature and, for audio nodes, the audio (`src/application/node_effects.cpp:1379-1384`; [node-effects.md](../node-effects.md) "Cached"). The audio part is the object's address and sample counts, so the key only works in memory (`node_effects.cpp:1375-1376`).

What these share (inference):

- The key covers the inputs, the tool's identity and version, the tool's settings, and the environment the tool reads. Each tool lists the environment it reads by hand, and each has a documented gap where it does not (Bazel's tools outside the workspace, ccache's locale).
- Content hashes decide. Mtimes are only a fast path to skip the hashing (ccache's default `compiler_check`, Godot's first check, ninja).
- A tool version bump, a missing entry or an unreadable entry means "rebuild", never "error".

### 1.2 What a key for template output must cover

**The stock templater reads all of these** (2.1.7 in Aegisub v3.5.1):

- **Template and code Lines.** It reads every Comment Line whose Effect's first word is `template` or `code`, in file order. It uses their text, Style, Layer and Effect modifiers (`A/automation/autoload/kara-templater.lua#L46-L69`, `#L131-L146`). Named `line` templates concatenate the text of every Line with that name, in file order (`#L173-L187`).
- **Karaoke Lines.** It reads each non-Comment Line with an empty Effect, or any Line whose Effect matches `[Kk]araoke`. It uses the index in the file (`l.i = i`), and karaskel's layout of the text (`#L429-L440`).
- **Script Info and the video.** `karaskel.collect_head` reads the script resolution and `aegisub.video_size()`. It computes `video_x_correct_factor` from them, which scales syllable positions (`A/automation/include/karaskel-auto4.lua#L104-L116`).
- **Fonts.** Line and syllable widths come from `aegisub.text_extents` on the style (`karaskel-auto4.lua#L272-L296`). The result depends on the font files installed (inference).
- **Styles.** It reads them, and it also writes: `collect_head` can add a `<style>-furigana` style for each style (`karaskel-auto4.lua#L68-L77`, `#L93-L100`). So the templater generates styles as well as Lines.
- **Lua state.** Templates run with `math = math` and `_G = _G` (`kara-templater.lua#L292-L300`). So they see `math.random`'s global state, and anything an earlier code Line or another script left in `_G` (§2.2).
- **Code Lines** can `require` modules from disk through `_G`, per the docs: any other module "must be explicitly required on a code line" ([code execution environment](https://aegisub.org/docs/latest/automation/karaoke_templater/code_execution_environment/)).

**The app already lists what triggers a re-run of its preview.** "Script Info, the styles, the Lines, the current template and the host state the run reads (the video and its frame times, the frame shown once paused, keyframes, the audio selection ..., and the file's path)". A templater reloaded from the Automation panel also runs it again ([karaoke-templater.md](../karaoke-templater.md) "The preview runs on the current karaoke Line").

**The node engine's determinism contract is narrower.** The same graph, seed and Lines give byte-identical Lines. No clock is read. The engine is built with `-ffp-contract=off` and `/fp:precise` "so Linux and Windows agree" ([node-effects.md](../node-effects.md) "Deterministic"; `src/application/CMakeLists.txt:24`, `:39`).

**The list for a key**, combining the above with §1.1 (inference):

| Input | Why |
|---|---|
| Template and code text, Effect modifiers, Style, Layer, order | Named templates join in file order; code Lines run in order |
| The karaoke Lines read, with their place in the file | `line.i`, `$li` and `orgline` are visible to templates |
| Styles, including any `-furigana` ones | `styleref`, `text_extents` |
| Script Info (PlayRes, WrapStyle, …) | `meta`, `subs.script_resolution()` |
| Video size, frame times, keyframes | `video_x_correct_factor`, `retime`, frame helpers |
| Font files used, by content | `text_extents` |
| The seed, and the seeding rule | §2 |
| Templater version (2.1.7, `2.1.7c` for karaOK, the native one) | Output differs by templater (§5) |
| App version and the Lua runtime's `jit.version` | LuaJIT 2.1 is a rolling release: `jit.version_num`'s last field "is frozen at 99" (`LJ/doc/ext_jit.html#L136-L140`); the version string comes from the commit time (`LJ/src/Makefile#L493-L495`) |
| Platform libm, or a promise to avoid it | §2.4 |
| Files read by `require`, `io` or `dofile` | Only if code Lines may read the disk |
| The audio, for nodes that read it | Already in `NodeEffectCache` |

The app's LuaJIT comes from `pkg-config` on Linux (`cmake/HikariDependencies.cmake:101-104`) and from vcpkg in the Windows build (`vcpkg.json`, `"luajit"`). So two platforms can run different LuaJIT commits from the same app version (inference).

### 1.3 Where caches live and how they are pruned

- **In the project, ignored by VCS.**
  - Godot: `.godot/` "stores various project cache data" and should be ignored (`G/tutorials/best_practices/version_control_systems.rst#L49-L52`). Committing it "can shorten reimporting time when checking out on another computer, it requires considerably more space and bandwidth" (`import_process.rst#L115-L121`).
  - Unity: the `Library` databases are excluded from VCS (§1.1).
  - ninja: `.ninja_log` and `.ninja_deps` go in the build dir (`builddir`) (ninja manual).
  - Fansub repositories may ignore every file and allow by extension, as the Kaleido template does. A new file kind then needs its own `!` rule ([project-folders.md](project-folders.md)). A cache folder in such a project is ignored by default (inference).
- **In a user cache folder.**
  - XDG: `$XDG_CACHE_HOME` is for "user-specific non-essential data files", default `$HOME/.cache` ([XDG Base Directory](https://specifications.freedesktop.org/basedir/latest/) 0.8).
  - Qt: `QStandardPaths::CacheLocation` is `~/.cache/<APPNAME>` on Linux, `C:/Users/<USER>/AppData/Local/<APPNAME>/cache` on Windows, `~/Library/Caches/<APPNAME>` on macOS ([QStandardPaths](https://doc.qt.io/qt-6/qstandardpaths.html), Qt 6.12.1).
  - ccache: `$HOME/.ccache` if it exists, else `$XDG_CACHE_HOME/ccache`, else `~/.cache/ccache`; on Windows `%LOCALAPPDATA%\ccache` (ccache manual, `cache_dir`).
  - Bazel: `--disk_cache` with no value uses `<outputUserRoot>/cache/disk` (Bazel remote caching, "Disk cache").
  - The app: `%LOCALAPPDATA%/HikariSub/cache` on Windows, `$XDG_CACHE_HOME/hikarisub` elsewhere (`src/app/user_folder.cpp:163-167`). It already holds `plugins`, `AudioCache`, `Indices` and `MoonScript` (`user_folder.h:40-42`; `src/app/composition.cpp:263`).
- **Marking a cache folder.** A `CACHEDIR.TAG` file starting with `Signature: 8a477f597d28d172789f06886806bc55` tells backup tools the folder "consists of cached information" ([Cache Directory Tagging](https://bford.info/cachedir/)).
- **Pruning.**
  - ccache: `max_size` defaults to 5 GiB. Cleanup is "approximate LRU ... based on the modification time", and hits touch the mtime (ccache manual, "Automatic cleanup").
  - Bazel 7.4+: `--experimental_disk_cache_gc_max_size` and `--experimental_disk_cache_gc_max_age`, run "while idling between builds" (Bazel remote caching, "Garbage collection").
  - Godot: deleting `.godot/imported/` just causes a reimport (`import_process.rst#L115-L117`).
  - Unity: platform switches keep the old platform's artifacts: "the new reimported data does not overwrite the old cached import data" (Unity contents page).

### 1.4 Reading generated Lines back from the last compiled ASS

- **What build systems record.**
  - Godot records the source MD5 and the output MD5 in a file next to the output, and compares both (§1.1).
  - ninja records the command line in its own log, not in the output (§1.1).
  - None of the tools read here trusts a hash written inside the output file alone. Each keeps its record in a side database it owns (`.ninja_log`, the action cache, the manifest, `.md5`, `ArtifactDB`) (inference from §1.1).
- **Reproducible-builds guidance.**
  - "Build processes MUST use this variable for embedded timestamps in place of the "current" date and time" ([SOURCE_DATE_EPOCH](https://reproducible-builds.org/specs/source-date-epoch/) rev. 1.1).
  - "Timestamps are best avoided". It is "better to use a date that is relevant to the source code instead of the build" ([Timestamps](https://reproducible-builds.org/docs/timestamps/)).
  - A stamp that is a hash of the inputs is a function of the source, so it does not break byte-stable output the way a time does (inference).
- **Where a stamp could sit in ASS, and what other tools do with it.**
  - `; comment` lines in `[Script Info]`: SSA says "This is a comment used in the script file only. ... The semicolon must be the first character in the line" ([ASS spec](http://moodub.free.fr/video/ass-specs.doc) §4). Aegisub drops them on load ("Skip stupid comments added by other programs") and writes its own (`A/src/ass_parser.cpp#L136-L141`; `A/src/subtitle_format_ass.cpp#L68-L69`).
  - A `Key: value` line in `[Script Info]`: Aegisub keeps keys it does not know as `AssInfo` (`ass_parser.cpp#L160-L168`). It drops `Collisions:` (`#L155-L158`).
  - A new section: Aegisub drops unknown sections (`UnknownLine` does nothing; `A/src/ass_parser.cpp#L285`, `A/src/ass_parser.h#L48`). libass logs "Not understood" for unknown event lines (`LA/libass/ass.c#L1048-L1049`).
  - Per-Line extradata: survives Aegisub, but `CleanExtradata` drops entries no event uses (first note §1.3).
- **What a stale or edited output looks like.** If someone edits a generated Line in the ASS, by hand or in Aegisub, an input-hash stamp still matches the `.hss`. So an input hash alone cannot tell an edited output from a fresh one. Godot covers this with `dest_md5`, a hash of the outputs (inference from `editor_file_system.cpp#L741-L746`).
- **The app already does something close.** KE1 marks each karaoke Line with `_hikari_kara_source` and each generated Line with `_hikari_kara_from`, using the same 8-letter base32 token ([document-model.md](../document-model.md)). Without the marks, it matches generated Lines by running the templates again and comparing. If the templates use random values, that run is cancelled ([karaoke-templater.md](../karaoke-templater.md)).

---

## 2. Reproducible random seeds

### 2.1 LuaJIT and PUC Lua

- **LuaJIT 2.1's generator.**
  - "a Tausworthe PRNG with period 2^223", from L'Ecuyer 1991, "Full-period ME-CF generator with L=64, J=4, k=223" (`LJ/src/lib_math.c#L104-L108`).
  - Four 64-bit LFSRs; the output is the XOR of the four states (`LJ/src/lj_prng.c#L35-L52`). `math.random` takes 52 bits into a double in [1, 2) and subtracts 1 (`lj_prng.c#L55-L61`; `lib_math.c#L132-L141`).
  - `math.random(m)` is `floor(d*m) + 1`, and `math.random(m, n)` is `floor(d*(n-m+1)) + m` (`lib_math.c#L152-L169`). The JIT recorder emits the same arithmetic (`LJ/src/lj_ffrecord.c#L732-L757`).
- **Seeding.**
  - `math.randomseed(x)` fills the four states from `d = d*π + e`, repeated four times, then discards 10 outputs (`lib_math.c#L114-L128`).
  - `math.randomseed()` with no argument seeds from system entropy, and raises an error if that fails (`lib_math.c#L184-L192`; `LJ/doc/extensions.html#L278-L281`).
  - A new state starts from `lj_prng_seed_fixed`, "the precomputed result of lib_math.c:random_seed(rs, 0.0)" (`lib_math.c#L198-L204`; `LJ/src/lj_prng.h#L15-L22`). So an unseeded script gets the same sequence every time it starts in a fresh state.
- **Portability.** "The PRNG generates the same sequences from the same seeds on all platforms and makes use of all bits in the seed argument" (`LJ/doc/extensions.html#L263-L277`).
- **2.0 vs 2.1.** 2.0 uses the same generator, the same seeding arithmetic, and lazy seeding with 0.0 on first use (`LJ0/src/lib_math.c#L138-L154`, `#L163`, `#L210-L215`). 2.1 moved it into `lj_prng.c` and added entropy seeding ("Use a securely seeded global PRNG for the VM", commit `a44f53acf`, 2020-06-15). From the code, a given seed gives the same sequence in both (inference).
- **PUC Lua 5.4.**
  - "Pseudo-Random Number Generator based on 'xoshiro256**'" (`L54/lmathlib.c#L248`).
  - The state starts from `time(NULL)` and the address of the `lua_State`, "in case the machine does address space layout randomization" (`#L622-L632`, `#L659-L664`). So an unseeded 5.4 script differs on every run.
  - `math.randomseed(n1 [, n2])` takes integers. The state becomes `{n1, 0xff, n2, 0}`, and 16 outputs are discarded (`#L609-L620`, `#L635-L646`).
- **PUC Lua 5.3** used the C library's `random()` or `rand()` (`L53/lmathlib.c#L26-L34`), so its sequence depended on the platform.
- **The `bit` library.** The node engine's 32-bit halves rely on Lua BitOp semantics: "all operations are based on the common denominator of 32 bit integers", and modular arithmetic "should work the same across all platforms". But "Non-integral numbers may be rounded or truncated in an implementation-defined way", and inputs beyond ±2^51 give "an undefined result" ([BitOp semantics](https://bitop.luajit.org/semantics.html)).

### 2.2 How karaoke templaters use randomness

- **The stock templater.**
  - The docs suggest `remember`/`recall` as "especially useful together with the math.random function". The examples call `math.random(-20,20)` and `math.random(100,200)` ([code execution environment](https://aegisub.org/docs/latest/automation/karaoke_templater/code_execution_environment/)).
  - The templater never calls `math.randomseed` (none in `A/automation/`).
  - Aegisub makes one `lua_State` per loaded script (`A/src/auto4_lua.cpp#L477`). So the sequence continues across runs until the script is reloaded. A template's numbers depend on how many draws happened before, in this run and in earlier runs (inference).
  - The `math` table is shared by every template and code Line (`kara-templater.lua#L292-L300`). Adding one random call in an early template changes the numbers in every later one (inference).
- **The0x539's templater** reseeds on every run: `math.randomseed os.time!` (`OX/src/0x.KaraTemplater.moon#L1076`). Its `util.rand.sign/item/bool/choice` helpers call `math.random` (`#L160-L182`). Output differs from run to run.
- **Aegisub-Motion** makes its UUIDs with unseeded `math.random` (`AM/src/Math.moon#L16-L18`). In a fresh LuaJIT state that gives the same UUID sequence after each load (inference from §2.1). The app's native command uses `std::mt19937_64` seeded from `std::random_device` instead (`src/application/motion_data.cpp:100-111`).
- **The app.** A selected-Lines template run is cancelled when "the template uses random values", because the matching run cannot reproduce the earlier Lines ([karaoke-templater.md](../karaoke-templater.md)). The node editor's sandbox has `math` "without `random` and `randomseed`". "Randomness comes only from the seeded Random node" ([node-effects.md](../node-effects.md) "Lua").

### 2.3 Seeds in other generative tools

- **Houdini.** Scatter has a "Global Seed". A "Primitive Seed Attribute" gives each primitive its own seed, and when it is off "the primitive numbers are used as the primitive seeds". The attribute is "useful for ensuring consistent scattering when primitives with lower primitive numbers" are added or removed ([Scatter SOP](https://www.sidefx.com/docs/houdini/nodes/sop/scatter.html), Houdini 22.0).
- **Godot `RandomNumberGenerator`.**
  - "It currently uses PCG32." "The underlying algorithm is an implementation detail and should not be depended upon."
  - "A given seed will give a reproducible sequence". But "The RNG does not have an avalanche effect, and can output similar random streams given similar seeds. Consider using a hash function to improve your seed quality".
  - `state` can be saved and restored, but "should only be set to values that came from the state property itself" ([RandomNumberGenerator](https://docs.godotengine.org/en/stable/classes/class_randomnumbergenerator.html), Godot 4.7).
- **SplitMix64.**
  - The state is incremented by `0x9e3779b97f4a7c15`, then mixed with `z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9; z = (z ^ (z >> 27)) * 0x94d049bb133111eb; z ^ (z >> 31)`.
  - "the output function is a bijection". "It is an excellent choice to fill the state of other generators starting from a seed" ([splitmix64.c](https://prng.di.unimi.it/splitmix64.c), Vigna 2015). It derives from Java 8's `SplittableRandom` (Steele, Lea, Flood, OOPSLA 2014, [doi:10.1145/2714064.2660195](https://doi.org/10.1145/2714064.2660195)).
- **The app's node engine already works this way.**
  - `mix(h, v)` folds a value in with a `hash_combine` step, then applies the SplitMix64 finaliser constants above (`src/application/node_effects.cpp:116-123`).
  - A Random draw's hash chains: the graph seed, the node's `seed` field, the graph id, the karaoke Line's start time and text (FNV-1a), and the unit's kind, syllable, character and furigana indices (`node_effects.cpp:825-840`).
  - The top 53 bits become a double in [0, 1) (`node_effects.cpp:157-160`).
  - So a draw depends on the Line's identity, not on how many draws came before. A new Line does not shift other Lines' numbers. An edit to a Line's text or start does change its own numbers (inference from the key).
- **Pyxis Effector** had to fix its particle seeds in v1.1.6 so they are "fully independent, guaranteeing consistent and repeatable" output ([node-effect-editor.md](node-effect-editor.md) "Randomness and seeds").

### 2.4 Floating-point and library pitfalls

- **`std::mt19937`'s output is fixed by the standard.** "The 10000th consecutive invocation of a default-constructed object of type mt19937 produces the value 4123659995." The same holds for `mt19937_64` with 9981545732273789042 ([rand.predef](https://eel.is/c++draft/rand.predef) ¶3–4).
- **Distributions are not portable.** "The algorithms for producing each of the specified distributions are implementation-defined" ([rand.dist.general](https://eel.is/c++draft/rand.dist.general) ¶3). So `std::uniform_int_distribution` can give different numbers on libstdc++ and MSVC from the same engine output.
  - The app uses one in its extradata tokens (`src/core/extradata.cpp:283-284`). Those are meant to be random, so this does not matter there (inference).
- **`generate_canonical`.** The current draft fixes the algorithm exactly: `k` calls, a sum, and a rejection loop ([rand.util.canonical](https://eel.is/c++draft/rand.util.canonical) ¶1–5). This is P0952R2 (2023-11-07). The old wording was "effectively unimplementable since it is over-constrained", and its result "may actually be exactly 1 due to rounding" ([P0952R2](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2023/p0952r2.html)). Older standard libraries implement the old wording (inference).
- **Contraction (FMA).** GCC's default is "-ffp-contract=off for C in a standards compliant mode (-std=c11 or similar), -ffp-contract=fast otherwise". `fast` forms fused multiply-adds where the hardware has them ([GCC Optimize Options](https://gcc.gnu.org/onlinedocs/gcc/Optimize-Options.html)). "Regardless of the value of FLT_EVAL_METHOD, any floating-point expression may be contracted" unless `#pragma STDC FP_CONTRACT` is off ([FLT_EVAL_METHOD](https://en.cppreference.com/w/cpp/types/climits/FLT_EVAL_METHOD)).
- **Excess precision.** `FLT_EVAL_METHOD == 2` means "all operations and constants evaluate in the range and precision of long double" (same page). That is the x87 case (inference; cppreference does not name x87).
- **libm.**
  - IEEE 754-2019 "does not require correctly rounded mathematical functions, it only recommends them". So "users might get different results with different libraries, or different versions of the same library".
  - Double `sin`, largest known error: GNU libc 2.44 0.516 ulp, LLVM libc 0.500, Microsoft 0.799, Apple 0.944, AMD LibM 10.1 (Gladman, Innocente, Mather, Ozaki, Zimmermann, *Accuracy of Mathematical Functions*, August 2026, Table 3, [PDF](https://members.loria.fr/PZimmermann/papers/accuracy.pdf)).
  - LuaJIT's `math.sin`, `math.cos`, `math.exp` and others call the C library (`LJ/src/lib_math.c#L39-L48`, `IRCALL_sin`). So a template that uses `math.sin` can give different digits on Linux and Windows (inference).
- **The app's mitigation.** The node engine is compiled with contraction off on GCC/Clang and `/fp:precise` on MSVC (`src/application/CMakeLists.txt:24`, `:36-39`). This fixes contraction only, not libm.
- **What stays exact.** IEEE double `+ − × ÷` and `sqrt` are correctly rounded. Every library in the survey has `sqrt` at 0.500 ulp (Table 3). LuaJIT's `math.random` uses only those, plus `floor` (§2.1).

---

## 3. Comments in the file syntax, and keeping them on save

### 3.1 Lossless trees

- **Roslyn.**
  - Trees "hold all the source information in full fidelity ... including white space, comments, and preprocessor directives". They "can produce the exact text that they were parsed from".
  - Comments are trivia, owned by a token. "In general, a token owns any trivia after it on the same line up to the next token. Any trivia after that line is associated with the following token." The first token gets the file's leading trivia; the end-of-file token gets the rest ([Roslyn syntax model](https://learn.microsoft.com/en-us/dotnet/csharp/roslyn-sdk/work-with-syntax), "Syntax trivia").
- **rust-analyzer (rowan).**
  - "Syntax trees are lossless, or full fidelity. All comments and whitespace get preserved" (`RA/docs/book/src/contributing/syntax.md#L18-L22`).
  - Rowan keeps trivia as ordinary tokens in the tree. Roslyn and Swift instead hang trivia on tokens (`#L140-L159`).
  - The parser does not see comments. They are attached afterwards, "heuristically", to the next item (`#L504-L516`).
- **toml_edit.** It parses and modifies TOML "while preserving comments, spaces and relative order of items". It does not preserve "Order of dotted keys" or a missing final newline ([toml_edit](https://docs.rs/toml_edit/latest/toml_edit/) 0.25.21). Each key and value carries a `Decor`: "A prefix and suffix, Including comments, whitespaces and newlines" ([Decor](https://docs.rs/toml_edit/latest/toml_edit/struct.Decor.html)).
- **ruamel.yaml.** "The major motivation for this fork is the round-trip capability for comments". The C parser "doesn't generate CommentTokens", so it cannot round-trip them ([ruamel.yaml details](https://yaml.dev/doc/ruamel.yaml/detail/)).
- **KDL.**
  - The spec has `//` line comments, `/* */` block comments that may span lines, and slashdash `/-`, which comments out a whole node, argument, property or children block (`K/draft-marchan-kdl2.md#L870-L901`).
  - The Rust `kdl` crate is "document-oriented" and "preserves formatting when editing", like "`toml_edit`, but for KDL" ([kdl](https://docs.rs/kdl/latest/kdl/) 6.7.1).
- **Tools that drop comments.**
  - Godot `.tscn`: "comments will be discarded when saving the file using the Godot editor". The same goes for `.tres` (`G/engine_details/file_formats/tscn.rst#L70-L71`, `#L301-L302`).
  - Python `configparser`: "Comments in the original configuration file are not preserved when writing the configuration back" ([configparser](https://docs.python.org/3/library/configparser.html), 3.15).
  - Aegisub: `;` lines in `[Script Info]` are dropped on load (§1.4).
  - The C++ parsers in the first note (toml++, yaml-cpp, nlohmann/json, ckdl) do not keep comments in their DOM (first note §4.7).

### 3.2 Which node a comment attaches to

- **To the previous token, on the same line; otherwise to the next token.** This is Roslyn's rule (§3.1).
- **To the next item, unless a blank line separates them.** In rust-analyzer's `n_attached_trivias`, a run of comments before an item attaches to it, but whitespace containing `\n\n` stops the run. Outer doc comments are the exception (`RA/crates/parser/src/shortcuts.rs#L240-L270`).
- **A choice of policy.** ruamel.yaml's scanner splits comments into end-of-line comments ("preceded by some token") and full-line comments. It offers three policies:
  - `C_POST`: full-line comments go to the previous node;
  - `C_PRE`: they go to the next node;
  - `C_SPLIT_ON_FIRST_BLANK`: "as C_POST, but if blank line then C_PRE all lines before" (ruamel.yaml 0.19.1 `comments.py#L34-L46`).
- **Not attached at all.** Godot drops them (§3.1).

### 3.3 Comments when the app regenerates a block

- No source found describes a tool that regenerates a whole block and keeps the comments inside it. The tools above keep comments by editing a tree in place: toml_edit's `Decor` belongs to the key or value. If the program replaces the key or value with a new one, the new one has the default decor (inference from "Go back to default decor", `Decor::clear`).
- Roslyn's trees are immutable. An edit makes a new tree from the old one, so trivia carries over only for tokens the edit keeps (inference from "by making a new tree out of changes to an existing tree").
- So for `.hss`, the question is whether the writer rewrites a block from the model or patches the old text. A comment inside a block's fields survives only if the model holds it, or the writer patches (inference).
- Generated Lines are not stored (decided). So the question only covers blocks the app rewrites from the user's edits: a style, a template's fields, a motion block's options, a group's name.

### 3.4 Whole-line vs trailing comments

- **TOML** has both: "A hash symbol marks the rest of the line as a comment, except when inside a string" (`TL/toml.md#L49-L57`). This works because TOML values are typed and strings are quoted. A `#` inside quotes is text.
- **INI.** `configparser` allows only whole-line comments by default. *comment_prefixes* `('#', ';')` work "only on otherwise empty lines (optionally indented)". *inline_comment_prefixes* default to `None`, because "config parsers don't support escaping of comment prefixes so using inline_comment_prefixes may prevent users from specifying option values with characters used as comment prefixes" ([configparser](https://docs.python.org/3/library/configparser.html)). Before 3.2 the default allowed inline `;`.
- **ASS.** Comments are whole lines only: "The semicolon must be the first character in the line" ([ASS spec](http://moodub.free.fr/video/ass-specs.doc) §4). Inside the text, `{…}` blocks with no tags act as inline comments: "Any unrecognized text within override blocks is silently ignored, so they are also commonly used for inline comments" ([Aegisub ASS tags](https://aegisub.org/docs/latest/ass_tags/)).
- **Godot `.tscn`** puts `;` comments at the end of `[node …]` header lines in its own example (`tscn.rst#L126-L129`). Those are header lines in brackets, not free-text values.
- **For `.hss`** (inference): values run verbatim to the end of the line. So any trailing comment marker is also a legal value byte, unless values get an escape. Whole-line comments have no such clash.

### 3.5 Which markers are safe next to ASS text

- A `.hss` text line starts with `> `, so a whole-line comment marker can never be mistaken for a text line. The clash is only with `key: value` values and with the text after `> ` (inference).
- **Characters ASS text and fields already use:**
  - `#` and `＃`: a syllable whose text starts with either continues the previous syllable as a multi-highlight (`A/automation/include/karaskel-auto4.lua#L148-L153`). The0x539's docs show `{\k34}Pulse{\k20}#{\k78}#` (`OX/doc/0x.KaraTemplater.md#L191-L201`).
  - `;`: Aegisub writes a comma in Style, Actor or Effect as `;` (first note §1.1). SSA's Effect field uses `;` between parameters, as in `Scroll up;y1;y2;delay[;fadeawayheight]` (ASS spec, Effect field).
  - `//`: free text, for example URLs. KDL uses it for comments (§3.1).
  - `!`: templater inline expressions `!…!` (§5.1). `$`: inline variables.
- **Markers in related formats:** INI `;` and `#` (whole-line); TOML `#`; ASS `;` at the start of a line; SSA's older `!:` (ASS spec §3); Godot `;`; KDL `//`, `/* */`, `/-`; WebVTT `NOTE` (§4).

---

## 4. Comment Lines

- **ASS/SSA.**
  - "`Comment:` This is a "comment" event. This contains the same information as a Dialogue, Picture, Sound, Movie, or Command event, but it is ignored during script playback" (ASS spec §3). §6: "These can contain the same information as any of the other event line types, but they will be ignored when the script is played."
  - libass reads `Comment:` lines and ignores them (`LA/libass/ass.c#L1046-L1047`).
  - Aegisub keeps them as events with `Comment = true` and writes them back as `Comment:` (`A/src/ass_dialogue.cpp#L85-L98`, `#L164`).
- **What Aegisub uses them for.**
  - The UI: "Flags the line as a comment. Comment lines will not be displayed on the video." Plain-text import turns lines starting with a chosen "comment starter" into comment Lines; the example is a translator's "TL check" note ([Editing subtitles](https://aegisub.org/docs/latest/editing_subtitles/)).
  - Templates: "Template lines and code lines are always marked Comment" ([Declaring template and code lines](https://aegisub.org/docs/latest/automation/karaoke_templater/declaring_template_and_code_lines/)).
  - Disabled sources: after a templater run, each karaoke Line that produced output becomes a Comment with Effect `karaoke` (`kara-templater.lua#L436-L440`).
  - The app stores node graphs as Comment Lines with Effect `graph <name>` ([node-effects.md](../node-effects.md) "The graph format").
  - Using Comment Lines as section dividers is common practice, but no primary source documenting it was found.
- **Exporters.**
  - Aegisub's `SubtitleFormat::StripComments` removes Comment Lines and Lines with empty text. SRT, EBU STL, Encore, MicroDVD, TranStation and TTXT exports call it (`A/src/subtitle_format.cpp#L177-L180`; e.g. `A/src/subtitle_format_srt.cpp#L417`). Plain-text export writes comment Lines with a `# ` prefix (`A/src/subtitle_format_txt.cpp#L145-L146`).
  - The app: "Dialogue Lines only. Comments and unparsed lines are skipped and counted" ([export.md](../export.md)).
- **Other formats.**
  - WebVTT `NOTE` blocks "end at the first blank line" and are "ignored by the parser" (first note §2.1).
  - TTML2's abstract document is a "reduced xml infoset" with only document, element, attribute and character items, so XML comments are not part of it ([TTML2](https://www.w3.org/TR/ttml2/) Appendix B). Its `ttm:desc` element holds "a human-readable description of a specific element instance", with "No specific use ... defined" (§14.1.5).
  - SRT has no comment syntax (first note §2.3).
- **Comment vs disabled.** In ASS, a Line that is "off" and a note are the same thing: a `Comment:` event. The templater's own rules then read meaning from the Effect field (`template`, `code`, `karaoke`, `fx`). Per the source, a Line with an empty Effect is karaoke input only if it is not a Comment (`kara-templater.lua#L432`), although the docs disagree with themselves on this ([execution rules](https://aegisub.org/docs/latest/automation/karaoke_templater/template_execution_rules_and_order/)).

---

## 5. The karaoke templater's data model

### 5.1 Aegisub's stock templater (2.1.7)

- **Line kinds, from the Effect field.** The first word decides (`kara-templater.lua#L53-L66`, `#L432`; [declaring](https://aegisub.org/docs/latest/automation/karaoke_templater/declaring_template_and_code_lines/)):

| Effect | Comment? | Kind |
|---|---|---|
| `template …` (case-insensitive first word) | yes | template Line |
| `code …` | yes | code Line |
| empty | no | karaoke input |
| contains `karaoke` or `Karaoke` | either | karaoke input |
| exactly `fx` | no | earlier output, deleted at the start of a run |
| anything else | either | not touched |

- **Template modifiers** (`kara-templater.lua#L126-L129`, `#L131-L249`; [modifiers](https://aegisub.org/docs/latest/automation/karaoke_templater/template_modifiers/)):

| Modifier | Argument | Meaning |
|---|---|---|
| `pre-line` | optional name | Prepend the text to the line, leave the line's text alone |
| `line` | optional name | One output per karaoke Line. Named line templates join the text of all Lines with that name |
| `syl` | — | One output per syllable. The default when no class is given |
| `furi` | — | One output per furigana syllable. `syl furi` makes both |
| `char` | — | Per character instead of per syllable |
| `multi` | — | Per highlight, for multi-highlight karaoke |
| `all` | — | Match every Style, not only the template Line's |
| `fx` | name, required | Only syllables with that inline-fx |
| `fxgroup` | name, required | Belongs to an effect group that `fxgroup.<name> = false` can switch off |
| `keeptags` | — | Keep the syllable's original tags. No effect with `char` or `multi` |
| `notext` | — | Do not append the original text |
| `noblank` | — | Skip blank syllables, and those with zero duration |
| `repeat`, `loop` | integer, required | Run n times, with `j` and `maxj`. Must be a constant |

- **Code modifiers** (`kara-templater.lua#L72-L123`): `once` (the default; runs before everything else), `line`, `syl`, `furi`, `all`, `noblank`, `repeat`/`loop`. Code Lines "can not be named". `char` and `pre-line` are not valid for code.
- **What else a template Line contributes.** Its Style (for matching), its Layer (the output's starting Layer), and its text with `$variables` and `!expressions!` (`#L132-L146`; [execution rules](https://aegisub.org/docs/latest/automation/karaoke_templater/template_execution_rules_and_order/)). Actor is not used for matching. A karaoke Line's Actor reaches templates only as `$actor` (inference from the source; the docs never mention Actor).
- **Matching.** A template matches a Line "If the template has the same Style", or always with `all`, and never if its `fxgroup` is disabled (`#L252-L267`).
- **Output.** Generated Lines get Effect `fx` and are not comments (`#L602`, `#L812`). Inside templates, `retime`, `relayer`, `restyle`, `maxloop`/`maxloops`, `loopctl`, `remember`/`recall` and their `_line`/`_syl`/`_basesyl`/`_if` variants change the output (`#L305-L419`).

### 5.2 karaOK's modified templater (`2.1.7c`)

- **Template classes**: `line`, `lword`, `lsyl`, `lchar` (line templates that also run per word, syllable or character), `word`, `syl`, `furi`, `char`, `furichar` (`KO/autoload/ln.kara-templater-mod.lua#L144-L147`, `#L175-L230`).
- **Code classes**: `once`, `line`, `word`, `syl`, `furi`, `char`, `furichar`, plus `multi`, `all`, `noblank`, `repeat`/`loop` (`#L72-L141`).
- **New modifier**: `style <pattern>`. A Line matches when `line.style:match(pattern)`, a Lua pattern (`#L269-L277`, `#L302-L303`).
- It keeps `notext`, `keeptags`, `noblank`, `multi`, `fx`, `fxgroup` from the stock templater. Karaoke input and `fx` handling are the same (`#L490-L498`).
- karaOK's README calls the templater mod "feature frozen" (`KO/README.md`).

### 5.3 The0x539's templater

- "I do not support templates written for [other templaters], or vice versa". "When writing a template, one must choose which templater to target" (`OX/doc/0x.KaraTemplater.md#L3-L5`).
- **Input** must be marked: Effect `kara` or `karaoke`. "Unlike other templaters, I do not treat a line as input unless it is already explicitly marked as such" (`#L12-L18`). The Actor field is "a space-separated list of actors" for matching (`#L20-L24`).
- **Components**: `code`, `template`, `mixin`. Classes: `once` (code only), `line`, `syl`, `word`, `char` (`#L26-L42`). Mixins add tags to other templates' output (`#L90-L111`).
- **Modifiers** (`#L113-L286`): `style <name>`, `anystyle`, `actor <a>`, `noactor <a>`, `t_actor`/`no_t_actor` (mixins: the template's Actor), `sylfx`/`inlinefx`, `layer` (mixins), `if <name>`/`unless <name>` (alias `cond`), `noblank` (whitespace only), `nok0` (zero duration), `multi`, `keeptags` (all but `\k`), `keepspace`, `nomerge`, `notext`, `loop <name> <n>` (alias `repeat`; several loops nest), `prefix` (mixins).
- Output Effect is `fx` (`OX/src/0x.KaraTemplater.moon#L969`). It reseeds `math.random` from the clock (§2.2).

### 5.4 The field list a `[template]` block would need to cover

From §5.1–5.3 (inference):

- **Kind**: template, code, mixin (0x only).
- **Class**: `once`, `pre-line`, `line`, `syl`, `furi`, `char`, plus karaOK's `word`, `lword`, `lsyl`, `lchar`, `furichar`.
- **Name**, for named `line`/`pre-line` templates.
- **Matching**: the Style (stock), `all`/`anystyle`, a style pattern (karaOK), actor sets (0x), `fx`, `fxgroup`, `if`/`unless`.
- **Flags**: `keeptags`, `notext`, `noblank`, `multi`, `char`, plus 0x's `nok0`, `keepspace`, `nomerge`, `prefix`.
- **Loops**: one count (stock, karaOK) or named loops (0x).
- **Layer**, which is the starting Layer of the output.
- **Text**: the template or code body, with `$` and `!` kept verbatim.
- **Order**: file order matters for named-template joins and for code Lines (§1.2).
- **Target templater** (stock 2.1.7, karaOK, 0x, native), since the same modifiers mean different things: `noblank` skips zero-duration syllables in the stock templater but not in 0x's (`OX/doc/0x.KaraTemplater.md#L178-L189`).
- An Effect string that does not parse has to go somewhere too. Both Aegisub and karaOK only log "Unknown modifier" and carry on (`kara-templater.lua#L239`).

---

## 6. Motion-tracking data

### 6.1 The After Effects keyframe text that Mocha exports

- **No vendor spec was found.** Adobe does not publish this clipboard format. Below it is described from a sample file and from a-mo's parser.
- **Layout**, from `AM/tests/datasamples/movement.txt`:
  - line 1: `Adobe After Effects 6.0 Keyframe Data`, then a blank line;
  - tab-indented header rows: `Units Per Second` (23.976 in the sample), `Source Width`, `Source Height`, `Source Pixel Aspect Ratio`, `Comp Pixel Aspect Ratio`;
  - one section per property: a name line (`Position`, `Scale`, `Rotation`, and `Anchor Point` in other files), a column header (`Frame X pixels Y pixels Z pixels`), then one tab-separated row per frame;
  - the last line is `End of Keyframe Data`.
- **What a-mo reads** (`AM/src/DataHandler.moon#L32-L100`):
  - It refuses data whose first line does not match the title, and takes `Source Width`/`Source Height` from the 3rd and 4th lines.
  - Position is scaled by `PlayRes / Source` on each axis. Scale uses X only, for both axes. Rotation is negated.
  - Values may have exponents. Every series must have the same length.
- **Shake shape data** (`shake_shape_data 4.0`) is used for vector clips (`AM/src/ShakeShapeHandler.moon#L36`; sample `AM/tests/datasamples/movement.ssf`).
- The app's parity note records the same facts against its own fixtures, and its accepted departures ([motion-data-parity.md](motion-data-parity.md)).

### 6.2 What Aegisub-Motion stores

- **Per Line**: extradata key `a-mo` with `{ originalText, uuid }`, as JSON. A Line that already has it is marked `retrack` (`AM/Aegisub-Motion.moon#L314-L326`).
- **Revert** finds every Line with the same UUID, takes the earliest start and the latest end, restores `originalText` into the first one, and deletes the rest (`#L650-L700`). So the per-frame Lines are a function of the original Line plus the data and options, and the original survives in extradata.
- **Options** go to a config file, `aegisub-motion.json`, not into the subtitle file (`#L432`). So the data and options used are not recorded with the Lines (inference).
- **The options** (`#L88-L110`, main tab):

| Option | Default |
|---|---|
| `xPosition`, `yPosition` | on |
| `origin` (move `\org`) | off |
| `absPos` (exactly the track point) | off |
| `xScale` | on |
| `border`, `shadow`, `blur` (scale them) | on |
| `blurScale` | 1 |
| `zRotation` | off |
| `rectClip`, `vectClip` | on |
| `rcToVc` (rect clip to vector) | off |
| `killTrans` ("Interpolate transforms") | on |
| `relative` (start frame relative to the selection) | on |
| `startFrame` (−1 is the last frame) | 1 |
| `linear` (`\move` and `\t` instead of per frame) | off |
| `clipOnly` | off |
| `writeConf` | on |

  The clip tab repeats `xPosition`, `yPosition`, `xScale`, `zRotation`, `rectClip`, `vectClip`, `rcToVc` and `startFrame` for separate clip data (`#L112-L129`).

### 6.3 What regenerating per-frame Lines needs

- **Frame times.** a-mo turns frames into times with `aegisub.ms_from_frame`, rounded to centiseconds: `floor((max(0, ms_from_frame(frame)) + 5) / 10) * 10` (`AM/src/MotionHandler.moon#L35-L36`). So the output depends on the video's frame times or timecodes file (inference).
- **Rounding.** Positions, scales, blurs and rotations are rounded to 2 decimals and written with `%g` (`MotionHandler.moon#L255-L309`; `AM/src/Math.moon#L4-L6`). The app matches this ([motion-data-parity.md](motion-data-parity.md) "Tags, per frame").
- **The app's model** already lists the inputs: `MotionTrack` (x, y, scaleX, scaleY, rotation, fps, width, height), `MotionFollow` (relative frame, x, y, scale, rotation, rect clips, vector clips, rect-to-vector), and `MotionOptions` (absolute, origin, border, shadow, blur, blur scale, clips only, bake transforms, linear, a separate clip track and its own `MotionFollow`) (`src/application/include/hikari/application/motion_data.h:20-47`). It also takes `AegisubFrameTimes` (`:54-66`).
- **So a deterministic regeneration needs** (inference from the above):
  - the track itself (or a reference to a data file and its hash), including fps and source size;
  - the frame range it covers, and the reference frame;
  - the frame-time source (constant fps or a timecodes file);
  - the script's PlayRes at apply time, since positions are scaled to it;
  - every option above;
  - the original Line, which `.hss` stores anyway;
  - the rounding rule and the generator version.

---

## 7. Groups as ranges

### 7.1 Prior art for begin/end markers

- **C#.** "A `#region` block must be terminated with an `#endregion` directive. A `#region` block can't overlap with an `#if` block". They nest. They only drive the editor's outlining ([C# preprocessor directives](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/preprocessor-directives), "Defining regions").
- **VS Code** folds "Regions ... defined by markers defined by each language", for example `#region`/`#endregion` and `//#region`/`//#endregion` ([VS Code basic editing](https://code.visualstudio.com/docs/editing/codebasics), "Folding").
- **Vim.**
  - Default markers are `{{{` and `}}}`. "Each "{{{" increases the fold level by one, each "}}}" decreases the fold level by one."
  - `{{{1` sets an explicit level. Levels are recommended partly to "avoid problems with non-matching marker pairs". "Be careful to keep the markers matching!" ([fold.txt](https://vimhelp.org/fold.txt.html), Vim 9.2).
- **Aegisub folds** (arch1t3cht's fork; not in upstream v3.5.1, which has no `fold_controller.cpp`):
  - Stored as extradata `_aegi_folddata` = `side;collapsed;id` on the first and last Line of the fold (`AF/src/fold_controller.cpp#L30`, `#L54-L58`). Ids come from a counter, `++max_fold_id`.
  - `CanAddFold` only allows a new fold when the range is balanced (`#L37-L51`).
  - `FixFolds` repairs the file on every load and structural commit (`#L91-L95`, `#L152-L247`):
    - a duplicate id gets a new one;
    - a second start with the same id is invalid;
    - an end with no start is invalid;
    - when an end matches a start further out, "all starters above it are invalid";
    - starts still open at the end of the file are invalid.
  - Invalid markers are kept, but after 100 failed checks the extradata is deleted (`#L67-L73`, `#L239-L246`).
- **Godot** has no ranges. Each node names its parent by path, so the tree is in every record (`G/engine_details/file_formats/tscn.rst#L126-L129`).

### 7.2 What can go wrong

- Begin and end are two separate lines. Git merges lines, not pairs, so nothing in a merge keeps them balanced or nested (inference from first note §3.1).
- Aegisub's repair rules show the failure kinds a reader has to handle: duplicate ids, a lone end, a lone start, crossing ranges (§7.1).
- Vim's numbered markers trade one problem for another: a missing `}}}` no longer shifts every later level, but every marker repeats its depth.

### 7.3 Experiment: merging range markers

Each case ran `git merge-file` on a base and two edited copies of a small `.hss`-like file, with blocks separated by blank lines, `[group gN] Intro` before a range and `[end gN]` after it. Exit 0 means a clean merge.

| Case | Ours / theirs | Result |
|---|---|---|
| 1 | wrap l2–l4 in a group / edit l3's text | clean |
| 2 | wrap l2–l4 / delete l4 | conflict |
| 3 | wrap l2–l4 / insert a Line right after l4 | conflict |
| 4 | wrap l2–l3 in g1 / wrap l3–l4 in g2 | **clean, and the result crosses**: `[group g1] … [group g2] l3 [end g1] l4 [end g2]` |
| 5 | wrap l1–l2 / wrap l4–l5 | clean |
| 6 | remove an existing group's markers / insert a Line before its `[end]` | conflict; taking "theirs" leaves a lone `[end g1]` |
| 7 | shrink a group (move `[end]` up) / edit the old last member | clean |
| 8 | add nested g2 around l2 / add nested g3 around l3, inside g1 | conflict between `[end g2]` and `[group g3]` |
| 9 | group as a `group: g1` field on l2 and l3 / edit l3's text | clean |

What follows (inference):

- A clean merge can produce a file no tree can hold (case 4). A reader then needs a repair rule like Aegisub's.
- Range edits conflict with edits to the first or last member's neighbours (cases 2, 3, 6, 8). The blank line between blocks does not help, because the marker is itself a block next to the member.
- A per-Line field cannot cross or go unbalanced. Its cost is that a group's Lines need not be contiguous, and a range's start and end are not marked in the file. Reordering is still a separate question (first note §3.4).
- Random ids (decided) avoid Aegisub's duplicate-id clashes. They do not help with balance or crossing.

---

## What this means for the design

These are open choices for the owner. Each lists the facts above that bear on it.

1. **Cache key for generated Lines.**
   - What goes in: the template and code text with order and modifiers; the karaoke Lines with their indices; styles; Script Info; video size and frame times; font files by content; the seed; the templater kind and version; the app version; LuaJIT's `jit.version`; and the audio for audio nodes (§1.2).
   - Whether to cache templates that read things outside the key (`_G`, `require`, unseeded `math.random`, libm) or to mark them uncacheable. Bazel and ccache both have documented gaps of this kind (§1.1).
   - Whether one key covers the whole file's output, or one per source Line, as `NodeEffectCache` does (§1.1). The stock templater's `line.i` and shared `math` state make per-Line keys unsound for Lua templates (§1.2, §2.2).
   - Hash function: the app uses FNV-1a 64 in two caches. The build tools use cryptographic hashes (SHA-256, BLAKE3, MD5) (§1.1).
2. **Cache location and pruning.**
   - In the project (`.hikari/` or beside the `.hss`, ignored like `.godot/`), or in the user cache (`$XDG_CACHE_HOME/hikarisub`, `%LOCALAPPDATA%/HikariSub/cache`), which already holds other caches (§1.3).
   - An in-project cache is shared by everyone who opens the folder and survives clones only if committed. A user cache is per machine.
   - Pruning: a size cap with LRU by mtime (ccache), age-based GC (Bazel), or none (Godot). Whether to add `CACHEDIR.TAG` (§1.3).
3. **The read-from-output flag and its stamp.**
   - Where the stamp sits in ASS: a `Key: value` in `[Script Info]` survives Aegisub. A `;` comment line or a new section does not. Per-Line extradata survives, but is cleaned when unused (§1.4).
   - What it holds: an input hash alone cannot detect hand edits to the generated Lines. Godot also stores an output hash (`dest_md5`) (§1.1, §1.4).
   - Whether a stamp counts as content for byte-stable compile. It is a function of the source, so it does not break reproducibility (§1.4).
   - What happens on a mismatch: regenerate (every build tool), or warn and keep the edited output.
4. **Seed model and PRNG.**
   - One master seed per file, per template, or per graph. Per-unit seeds by hashing identity, as the node engine does (graph seed, node, Line start and text, unit), or by draw order, as `math.random` does (§2.2, §2.3).
   - A Line's identity for seeding: its random id, its start and text, or its index. Start and text change with edits; the index changes with inserts; the id changes only on copy (inference).
   - What to do with `math.random` in Lua templates: leave it global as Aegisub does, reseed per run, per template or per Line from the master seed, or replace it. LuaJIT's sequence is portable for a given seed and state (§2.1). PUC 5.4 starts from the clock (§2.1).
   - C++ side: keep the SplitMix64-style mix already in `node_effects.cpp`, or adopt an engine. If an engine, avoid `std::*_distribution`, whose algorithms are implementation-defined (§2.4).
   - Floats: contraction is already off in the node engine. Lua's `math.sin` and friends use the platform libm, which differs by up to tenths of an ulp (§2.4). Whether "same `.hss`, same app version" also has to mean "same bytes on Linux and Windows".
5. **The comment marker.**
   - Whole-line only, or also trailing. Trailing comments need an escape in values, which verbatim values do not have; `configparser` turned inline comments off for this reason (§3.4).
   - The character: `#` and `;` appear in ASS text and fields, `//` in URLs. A `.hss` text line starts with `> `, so a marker at the start of a line clashes with no text line (§3.5).
   - Block comments (`/* */`, KDL's slashdash) or not (§3.1).
6. **Where comments attach, and what survives a rewrite.**
   - To the next block (rust-analyzer, ruamel `C_PRE`), to the previous one (Roslyn trailing trivia, ruamel `C_POST`), or split at a blank line (`C_SPLIT_ON_FIRST_BLANK`) (§3.2).
   - Comments inside a block the app rewrites (a style, template fields, motion options, a group name): keep them in the model, patch text in place, or drop them like Godot (§3.3).
   - What happens to a comment attached to a deleted or moved block.
7. **Comment Line vs disabled Line.**
   - ASS has one flag for both (§4). Whether `.hss` keeps one flag, or separates "note", "disabled" and "data Line" (template, code, graph).
   - Template, code and graph Lines are Comment Lines in ASS only so players ignore them. `.hss` has its own `[template]` and graph blocks (decided), so whether they also stay Comment Lines in compiled ASS is a compile rule (§4, §5).
   - Comment Lines in SRT, WebVTT and TTML exports: dropped (Aegisub, the app), or written as `NOTE` blocks and `ttm:desc` (§4).
8. **The `[template]` block's fields.** The candidate list is in §5.4. Open: one field per modifier, or keep the Effect string verbatim and parse it the way each templater does; how to name the target templater; what to do with an Effect that does not parse (the templaters log and carry on); whether `$` and `!` stay verbatim in the body.
9. **The motion block's fields.**
   - Inline track data (the AE text, about 60 rows per second of video) or a reference to a file plus its hash (first note §3.7).
   - The fields of §6.3: fps and source size, frame range and reference frame, frame-time source, PlayRes at apply time, every option, rounding and generator version.
   - Whether the original Line's text is the block's own Line, as a-mo's `originalText` is (§6.2).
10. **Range markers and merges.**
    - Begin/end markers can merge cleanly into crossing ranges, and conflict on edits next to the first or last member (§7.3). A reader then needs repair rules like Aegisub's `FixFolds` (§7.1).
    - A per-Line group field merges cleanly and cannot cross, but does not mark a range in the file (§7.3 case 9).
    - Nesting: allowed (C#, Vim, Aegisub folds) or not; and what a lone `[end]` or a never-closed `[group]` means on load.
