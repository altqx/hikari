<p align="center">
  <img src="packaging/linux/icons/hicolor/scalable/apps/hikarisub.svg" width="96" alt="">
</p>

<h1 align="center">HikariSub</h1>

<p align="center">A subtitle editor for timing, translating, typesetting, karaoke and MKV muxing, with a frame-accurate video player, Projects, Git source control, WebAssembly plugins and Hikari AI.</p>

<p align="center"><a href="https://hikarisub.org">Website and user guide</a></p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/readme/hero-dark.webp">
  <source media="(prefers-color-scheme: light)" srcset="docs/readme/hero-light.webp">
  <img src="docs/readme/hero-dark.webp" alt="HikariSub editing Sprite Fright: the video with a subtitle, the audio waveform, the Line editor and the Grid">
</picture>
<p align="center"><sub><i>Sprite Fright</i> © Blender Foundation, <a href="https://studio.blender.org/films/sprite-fright/">studio.blender.org</a>, CC BY 4.0 · Subtitles: Wikimedia Commons TimedText contributors, CC BY-SA 4.0</sub></p>

This is HikariSub 0.1, on the `main` branch (developing `0.1.0-beta.9`, the native Rust + GPUI rewrite). The latest published release is [0.1.0-beta.8](https://github.com/altqx/hikari/releases/tag/v0.1.0-beta.8). The wxWidgets app it replaces, [HikariSub legacy](https://github.com/altqx/hikari/tree/legacy) (0.0.x), is still maintained.

## Features

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/projects-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/projects-light.webp">
        <img src="docs/readme/projects-dark.webp" alt="The Explorer panel showing a show folder with an episode group open beside the video">
      </picture>
      <p>Projects: open a folder and its subtitles, <code>.hss</code> source files, fonts, catalogues, presets and scripts are shared by everyone who opens it, with Explorer and built-in Git Source control side bars.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/windows-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/windows-light.webp">
        <img src="docs/readme/windows-dark.webp" alt="Two HikariSub windows side by side, each with its own tab and video">
      </picture>
      <p>Several windows, each with its own tabs, panels, video and audio. Drag a tab out to make a new one.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/ai-review-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/ai-review-light.webp">
        <img src="docs/readme/ai-review-dark.webp" alt="The Agent panel thread beside the Review panel, with one change kept, one undone and one still waiting">
      </picture>
      <p>Hikari AI works on your subtitles in threads and <code>$swarm</code> multi-agent runs, on your own provider or on Claude Code, Codex or an ACP agent. Every edit waits in the Review panel, with double-<code>Esc</code> checkpoint rewind and <code>Ctrl+K</code> quick actions.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/plugins-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/plugins-light.webp">
        <img src="docs/readme/plugins-dark.webp" alt="The plugin manager’s Marketplace view with the Macro chains plugin selected">
      </picture>
      <p>Sandboxed WebAssembly plugins add commands, panels, dialogs, themes, node effects and AI tools. Install them from the marketplace; permissions stay local and require approval on each machine.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/typesetting-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/typesetting-light.webp">
        <img src="docs/readme/typesetting-dark.webp" alt="A sign typeset on the video with the visual tool strip on the left">
      </picture>
      <p>Visual typesetting on the video: position, rotation, perspective, clips, drawings, gradients and text on a path, each with exact values in an inspector bar.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/motion-tracking-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/motion-tracking-light.webp">
        <img src="docs/readme/motion-tracking-dark.webp" alt="A sign that follows the scene, applied from tracking data">
      </picture>
      <p>Motion and perspective tracking: apply After Effects keyframe data from Mocha or Blender, or Power-Pin data, to the selected lines.</p>
    </td>
  </tr>
  <tr>
    <td colspan="2">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/node-effects-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/node-effects-light.webp">
        <img src="docs/readme/node-effects-dark.webp" alt="Node effects mode: a graph that builds a sign from its source tags and several tags, its preview on the video, and the Node panel">
      </picture>
      <p>Node effects build karaoke and typesetting effects as a graph of nodes, including procedural textures and <code>textures.image</code> tracing. Preview them on the video, compare with the source, then apply them or export them as a karaoke template.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/audio-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/audio-light.webp">
        <img src="docs/readme/audio-dark.webp" alt="The audio spectrum with the selected line and keyframe markers">
      </picture>
      <p>Waveform or spectrum, with keyframes, karaoke syllables you split and time on the audio, tap to time and onset snap.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/translation-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/translation-light.webp">
        <img src="docs/readme/translation-dark.webp" alt="Translation mode with the English original above the Thai translation being typed">
      </picture>
      <p>Translation mode keeps the original text beside your translation, on the video too if you want.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/checking-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/checking-light.webp">
        <img src="docs/readme/checking-dark.webp" alt="The Spellchecker’s Grammar tab suggesting “should have” for “should of”">
      </picture>
      <p>Spelling in every installed dictionary at once and an offline grammar check for English, with QC notes kept in the file.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/layouts-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/layouts-light.webp">
        <img src="docs/readme/layouts-dark.webp" alt="The Typesetting layout with the Styles panel, video, audio, Line editor and Grid">
      </picture>
      <p>Dockable panels and side bars with Editing, Timing, Translation, Typesetting and Karaoke layouts. Each tab keeps its own.</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/readme/themes.webp" alt="The same window in the Light, Dark, High contrast white and High contrast black themes">
      <p>Light, Dark and two high-contrast themes, with seven accent colours.</p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/readme/fullscreen-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="docs/readme/fullscreen-light.webp">
        <img src="docs/readme/fullscreen-dark.webp" alt="Full-screen playback with the player bar">
      </picture>
      <p>A full-screen player, with libass or FreeType VSFilterMod rendering every frame.</p>
    </td>
  </tr>
</table>
<p align="center"><sub><i>Sprite Fright</i> © Blender Foundation, <a href="https://studio.blender.org/films/sprite-fright/">studio.blender.org</a>, CC BY 4.0 · Subtitles: Wikimedia Commons TimedText contributors, CC BY-SA 4.0</sub></p>

<details>
<summary><b>Every feature</b></summary>

### Projects, accounts and windows

- Open a folder as a Project. Its `.hikari` folder keeps what a show shares: settings, fonts, dictionary words, style and font catalogues, layouts, presets, scripts, plugin settings, skills and AI keys. A Project that brings scripts asks you to trust it first.
- The Explorer panel opens, renames, trashes and adds subtitle files in the Project.
- Several windows, each with its own tabs, panels, layout, video and audio. Sessions bring every window back.
- Side bars at the window's edges: AI on the left, tools on the right.
- Five built-in layouts and your own saved ones, which you can lock. A tab's layout is also kept in the ASS file.
- Optional **HikariSub Accounts** ([docs/accounts.md](docs/accounts.md)): sign in with GitHub for opt-in Settings Sync (settings, shortcuts, layouts, snippets and node library, presets, personal style catalogues and plugins with per-machine approval), up to 100 Cloud saved styles in the Style manager, and browsing/cloning your GitHub repositories. Account tokens stay in the local non-roaming OS keychain; everything works offline without an account.

### Source control

- Built-in Git through the **Source control** and **Pull requests** side bars ([docs/ux/source-control.md](docs/ux/source-control.md)), with per-line subtitle diffs, per-line conflict resolution in the Merge tab, Line history on hover and in the menu, Grid row marks against HEAD or any ref, branches and stashes.
- Host sign-in and in-app pull or merge request review for GitHub, GitLab and Forgejo, including Checks and inline review threads.
- **File > Clone repository…** clones any Git URL, or lists your public and (with the read-only `hikarisub-clone` GitHub App) private GitHub repositories.
- Git and Git LFS are bundled on Windows; Linux uses the system `git`.

### Files and `.hss`

- Native **HikariSub Source Files (`.hss`)** ([docs/formats/hss.md](docs/formats/hss.md)): plain-text, Git-friendly subtitle source files storing lines, styles, groups, notes, karaoke blocks, templates, node graphs, effects, motion, chapters, editions and mux recipes. Generated lines update live as you edit, with per-line `[change]` overrides, `include:` for shared styles or series files, Reroll and Bake.
- Opens `.hss`, ASS, SSA, SRT, MicroDVD, MPL2, TMPlayer, TTML, YouTube timed text (srv3) and plain text. Saving as ASS lists what changes first.
- Exports a copy as ASS, SRT, WebVTT, YouTube SBV, plain text, MicroDVD, MPL2, TMPlayer, TTML (IMSC1), DFXP or srv3, with a report of what each format can't carry.
- Imports word-timed lyrics (enhanced LRC, TTML, and decoded KRC and QRC) as karaoke lines.
- Loads subtitle tracks from MKV files, compressed ones included, and extracts their attached fonts for live preview.
- Autosaves, a browser for them, last-session restore and crash recovery.
- Every command can have its own shortcut, and menus show the current one.
- Imports the settings of HikariSub legacy, with a review of conflicts and a roll back.
- Interface in English, Korean, Polish, Tamil and Thai.

### MKV muxing and chapters

- **File > Mux to MKV…** ([docs/ux/mkv-mux.md](docs/ux/mkv-mux.md)) muxes video, compiled `.hss` or `.ass` subtitles, chapters, attachments and collected fonts into one MKV, with Simple and Advanced views, optional font subsetting, deterministic output, post-mux read-back checks, in-place header edits (`mkvpropedit`), Project templates, MKVToolNix `.mtxcfg` import, a persistent **Mux queue** and `hikarisub mux` for the command line.
- **Chapters** panel and chapter editor with Matroska editions, nested chapters, per-language names and frame-snapped times.
- MKVToolNix is bundled on Windows; Linux uses the system installation.

### Editing

- A Grid with filters, line groups inside line groups, sorting, hidden columns, joins, splits, and position, alignment, line-break and case commands.
- A Line editor with tag highlighting, a tag button strip, and characters-per-second and line-length counters.
- Styles panel and style manager with Project, personal and Cloud style catalogues and a live preview.
- One Find panel for this document, the open documents or a folder; select lines, resample and script properties.
- Subtitle comparison and a reference document.
- Hunspell spelling in every installed dictionary at once, and Harper's offline grammar check for English.
- QC notes kept in the subtitle file, with Note Browser and mpvQC import.
- Font collector and font catalogues.

### Hikari AI

- Dock-aware adaptive **AI Panel** with a collapsible **Thread Rail**, virtualized timeline, domain `@` mentions, context budget bar and multi-queue steering ([docs/ai-agent.md](docs/ai-agent.md)). Works on your own provider (OpenAI, Anthropic, Google Gemini, OpenRouter or custom OpenAI-compatible endpoints) or on Claude Code, Codex or an ACP agent.
- **MCP `2026-07-28` server** ([docs/ai-mcp.md](docs/ai-mcp.md)) over stdio (`hikarisub --mcp`) and Streamable HTTP: progressive disclosure over 170 HA1 operations (127 exposed across core tools offered up front and 15 searchable MCP groups: `typeset`, `visual`, `fonts`, `qc`, `translate`, `karaoke`, `timing`, `automation`, `hss`, `effects`, `plugins`, `git`, `media`, `workspace`, `app`), live `hikari://` resources and `hikari://spec/*` reference docs, plus MCP Tasks for async media operations (video/audio inspect, cut-and-mux and dual-renderer `media_burn_clip`).
- **9 bundled SEP-2640 Skills** ([docs/ai-skills.md](docs/ai-skills.md)): `bulk-code-edit`, `episode-swarm`, `fonts-and-typography`, `hss-authoring`, `karaoke-templater`, `node-editor`, `translation`, `typesetting` and `video-cut-mux-burn`, alongside user and Project skills.
- Sandboxed zero-IO **`document_script`** (Code Mode) for bulk JS/TS document edits with `dry_run` preview, plus structured `hss_patch` and `hss_check`.
- **Multimodal video and audio models**: OpenAI `gpt-6.3-astra` local `video_read`, Gemini File API relay streaming, OpenRouter multimodal routing, and automatic timestamped PNG filmstrip plus audio peaks fallback for vision-only models.
- **`$swarm` multi-agent episode workflow** and integrated **Swarm UI** (**Thread | Overview | Board**, Honya Bible and Visual QA timeline) for parallelizing translation, timing, typesetting and QC across an episode.
- **Live Follow AI** spotlight mode tracks the lines and video frames the agent inspects or edits; every edit waits in the Review panel, Grid and Line editor until you keep or undo it. Each thread has a permission mode and a cost cap.
- Double-`Esc` / `/rewind` **Checkpoint Rewind** in three scopes (**Subtitles and chat**, **Subtitles only**, or **Fork thread here**).
- **`Ctrl+K` quick actions** on the current selection, right-click AI actions (Rewrite, Shorten to 15 CPS, Fix spelling and grammar, Translate) and saved/synced **AI workflow templates** (built-in, synced user and Project).
- All AI features can be turned off in one place.

### Translation

- Translation mode with an Original text panel, the original shown on the video if you want, and jumps to untranslated lines.
- Tags from original gives the translation the original's tags.
- Thai marks stay on their letters in splits, karaoke, templates and scripts.

### Timing and audio

- Waveform, spectrum and speech-enhanced spectrum, with keyframe and second markers and cached rendering.
- Shift times and the Timing postprocessor as two panels with presets, timing helpers and a timing assistant.
- Native audio output through `cpal`, with a choice of output device and mono playback.

### Karaoke

- Karaoke mode on the audio: split and join syllables, and time them on the waveform.
- Auto split by language, Thai included.
- Tap to time, with slowed playback from 25 % to 100 % that keeps the pitch.
- Syllable boundaries that snap to vocal onsets.
- Kanji timer, which copies syllable timing from romaji lines onto kanji lines.
- Check karaoke, which lists timing problems.
- The karaoke templater, built in, which also runs karaOK templates and comes with ten presets and the `ln.kara` library.
- Node effects ([docs/node-effects.md](docs/node-effects.md)): build karaoke and typesetting effects as a graph with procedural textures (noise, patterns, cells, texture levels) and `textures.image` raster image tracing into ASS vector drawings, previewed live on the video and exported as template lines.

### Video and performance

- Frame-accurate decoding with FFMS2 in a separate helper process, WebM, VP8, VP9 and AV1 included, with hardware decoding (NVDEC including MPEG-4, VA-API on Linux, D3D11VA on Windows) and automatic CPU fallback.
- Rendering with libass from the [altqx/libass](https://github.com/altqx/libass) fork, using a parallel blend pool and zero-copy RGBA8 dirty rectangles. Cross-platform FreeType VSFilterMod (including a zero-MFC Windows DirectShow filter) from the [altqx/VSFilterMod](https://github.com/altqx/VSFilterMod) fork is shipped on both Windows and Linux.
- Retained panel caching for audio, dock and AI views, a compact 296-byte `Line` representation, returning freed memory to the system when files close, and a memory pressure watcher that evicts caches and trims heap memory under OS memory pressure.
- Zoom and pan as in Aegisub 3.5, scroll-wheel video panel resizing, full screen, chapters, keyframes, timecodes and a dummy video.
- Saves a frame as PNG or copies it, with or without subtitles.

### Visual typesetting

Position, positioning in a rectangle, move, scale, Z rotation, X/Y rotation, perspective, rectangle and vector clips, vector drawings with shape presets, gradients, text on a path, the position shifter and Hydra (all tags), each with an inspector bar of exact values. Motion tracking, perspective tracking from Power-Pin data, Blur and glow layers, Remove tags and Interpolate across lines are built in.

### Automation and plugins

- Automation 4 on LuaJIT, with MoonScript, and Aegisub 3.5.1's Lua API with the additions of arch1t3cht's fork.
- Each script runs in its own helper process, outside the editor.
- DependencyControl with its native modules, and Aegisub-Motion bundled.
- An Automation panel with macro shortcuts, script dialogs with presets and repeat last run, and a progress card with a log for each run.
- Sandboxed WebAssembly plugins from the marketplace or a `.hikariplugin` file, signed with minisign, supporting themes, icons, commands, panels, dialogs, node effects and plugin AI tools; synced marketplace plugins with extra permissions or full trust wait for per-machine approval.
- The [Hikari API](https://hikarisub.org/en/docs/plugins/api-reference) for plugin authors: commands, panels, dialogs, node-effects nodes, long jobs, undo steps, Grid row marks, video frames, keyframes and git.

</details>

## Download

The latest published release is [0.1.0-beta.8](https://github.com/altqx/hikari/releases/tag/v0.1.0-beta.8). Each release publishes these on the [releases page](https://github.com/altqx/hikari/releases):

| System | Download |
| --- | --- |
| Windows 10 (1809) or 11, x64 | `HikariSub-<version>-windows-x64-setup.exe` installer (just for you or for all users) or `.zip` portable |
| Linux x86_64, glibc 2.34 or later | `.AppImage`, `.flatpak`, `.deb`, `.rpm` or `.tar.gz` portable (AUR: `hikarisub-stable-bin`, `hikarisub-beta-bin`) |

Nothing is code-signed. Each release lists SHA-256 sums in `SHA256SUMS`, signed with HikariSub's release key (minisign) in `SHA256SUMS.minisig`; [Checking a download](https://hikarisub.org/en/docs/get-started/install#checking-a-download) has the key and the commands. HikariSub legacy users are offered the update; moving is optional. [docs/distribution.md](docs/distribution.md) covers each package.

## Updates and privacy

HikariSub sends **anonymous usage data** to PostHog Cloud EU, through our own proxy at i.hikarisub.org, which forwards it and keeps no IP addresses or logs: which features and panels are used, errors and crashes, and how fast things open. It never sends your files, their names or paths, subtitle or script text, Style or font names, or anything you typed. Events go under a random install id, with no person profile and no location lookup, and the PostHog project discards IP addresses. Only release packages send. Turn it off in **Settings > Updates and privacy > Send anonymous usage data** or in Getting started; `DO_NOT_TRACK=1` turns it off for one run. [docs/analytics.md](docs/analytics.md) lists every event and property.

After a crash or a freeze, HikariSub shows the whole report it built: what crashed, your system, a settings summary and the last Log lines, with file names replaced. It is sent only when you press **Send report** (with usage data off too), or taken to a GitHub issue with **Open GitHub issue**; **Settings > Updates and privacy > Always send crash reports** sends it without asking. **Help > Report an issue…** fills in a GitHub issue form for a bug, a feature request or a question. [docs/crash-reports.md](docs/crash-reports.md) has the details.

**HikariSub Accounts** are optional and off until you sign in. Sync is opt-in after sign-in and covers settings, shortcuts, layouts, personal snippets and node library, presets, personal style catalogues, plugins and up to 100 Cloud styles (font family names only; font files are never uploaded). Secrets, local paths, trusted folders, recent files, open sessions, and AI keys, provider settings, threads and chat history never sync; saved user AI workflow templates sync under Presets with secrets and local paths stripped. Synced data and Cloud styles are encrypted at rest on HikariSub's servers using per-account envelope encryption with server-managed keys (not end-to-end encrypted) and decrypted in memory only when serving an authenticated request. Account tokens stay in your local non-roaming OS keychain, accounts are never linked to crash reports or anonymous usage data, and you can export or permanently delete all account data in **Settings > Account**. [docs/accounts.md](docs/accounts.md) has the full specification.

**Discord presence** is off by default. **Settings > Updates and privacy > Show what I am doing in Discord** puts "Editing subtitles", the mode and the elapsed time in your Discord status, through the Discord app on your computer; **Include the file name** adds the file name. It never shows the video, your subtitles or line counts. [docs/discord-presence.md](docs/discord-presence.md) lists what is sent.

HikariSub looks for updates only when you choose **Help > Check for updates**, or once a day at most after you turn on **Settings > Updates and privacy > Check for updates automatically** (settings imported from legacy keep legacy's choice). The installer, AppImage, deb and rpm download the update, check its signature and SHA-256, and install it when you choose Restart now or quit. Only signed releases are installed. On a beta, **Stable versions only** starts off, so the next beta is offered.

<details>
<summary>What the update check sends and how updates install</summary>

- The check asks `api.github.com` for the release list. GitHub sees your IP address. Downloads come only from `github.com` and its asset hosts.
- What's new reads the same release list, only while the check is on. It never loads the images or links in the notes.
- Windows: the installed program checks the download again against the release's `SHA256SUMS` before it runs the installer. An all-users installation asks for administrator rights for this.
- AppImage: the old image is kept until the new one starts, and it is put back if the new one does not open its window.
- deb and rpm: a helper installs the package after the system's password prompt (`pkexec`), and only when the file matches the release's `SHA256SUMS`.
- Portable copies only say a new version is out.
- Turn off "Install updates automatically" to get only the notice.

</details>

## Build from source

HikariSub `0.1.0-beta.9` is a Cargo workspace at the repository root (`Cargo.toml`, crates under `src/`), pinned to the Rust toolchain in [`rust-toolchain.toml`](rust-toolchain.toml):

```bash
git clone https://github.com/altqx/hikari.git
cd hikari
cargo build --bin hikarisub
cargo nextest run --workspace   # or: cargo test --workspace
```

Native C/C++ libraries (FFMS2, libass, PCRE2, MeCab, fontconfig, Hunspell, LuaJIT) are provisioned through vcpkg and enabled with `--features vcpkg`:

```bash
python3 tools/sdk/provision-vcpkg.py --sdk-dir out/sdk --install
cargo build --release -p hikari-app --features vcpkg
```

To export generated documentation from the binary, run `cargo run --bin hikarisub -- --export-docs <dir>`. `hikarisub --check-libraries` uses each linked C library once and fails when one is missing. Interface translations are Fluent `.ftl` files under [`i18n/locales/`](i18n/locales/). See [ADR 0040](docs/adr/0040-the-app-is-rust-on-gpui.md) and [docs/build.md](docs/build.md) for architecture and native dependency details.

## License

GNU GPL v3, see [LICENSE](LICENSE). HikariSub began as a fork of [Kainote](https://github.com/bjakja/Kainote) by Marcin Drob (from commit `6e1bbb15`) and was rewritten in Rust on GPUI.
