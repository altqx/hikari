# HikariSub

HikariSub edits subtitle documents and coordinates their text, timing, styles and media context. This glossary records the shared language of the app.

## Language

### Documents and lines

**Line**:
An entry in the subtitle list, including speech, a sign, drawing or comment. A visual text wrap is not another subtitle line.
_Avoid_: Dialogue or event as a universal name for a line.

**ASS event**:
A Dialogue or Comment record in an ASS document.
_Avoid_: Event as the generic name for lines in every subtitle format.

**Document**:
The subtitle content being edited, including lines, styles and script properties, distinct from its saved file and linked media.
_Avoid_: Project, tab or Workspace as synonyms for the content.

**Document tab**:
The navigation entry for an open Document.
_Avoid_: Tab as a synonym for the Document's content or Workspace.

**Session**:
A restorable set of open Documents and associated media, view positions and each tab's Workspace. Every tab belongs to a shell window; the Session does not yet record which ([MW4 #628](https://github.com/altqx/hikari/issues/628)).
_Avoid_: Project (the folder a window opened), Workspace layout or complete undo archive.

**Script properties**:
Document-level subtitle information, including title, credits, resolutions and ASS options. Script Info is the ASS section name.
_Avoid_: Script configuration when referring to these properties rather than automation.

**Line group**:
A description followed by contiguous member Lines, with expand/collapse behavior. Groups nest: a member can be the description of a group inside it ([#696](https://github.com/altqx/hikari/issues/696)).
_Avoid_: Tree when naming this feature.

**Grid filter**:
Criteria controlling which Lines are shown or exposed to a scoped operation. Hidden Lines still belong to the Document.
_Avoid_: Filter without qualification where automation or presentation is also discussed.

### Workspace and targeting

**Workspace**:
The arrangement of subtitle-editing panels and tools in a shell window and its floating panels. Each Document tab has its own, in its own window, and switching tabs shows that tab's ([ADR 0020](docs/adr/0020-per-document-tab-layouts.md)); it places panels and never changes which Document is the editing target.
_Avoid_: Document layout (the arrangement belongs to the tab, not to the Document's content); Workspace as a name for the set of open Documents or for an opened folder (a Project).

**Side bar**:
One of the two panel columns at a shell window's left and right edges, outside the docking area: an icon strip on top and one panel shown at a time ([ADR 0032](docs/adr/0032-side-bars.md)). The AI side bar holds the Agent and Review panels and the other the tools by default; any panel but the Grid, Video, Audio box and Line editor may go in either. Each window keeps its own side bars, and they don't change with the Document tab.
_Avoid_: Sidebar, rail, activity bar; Workspace (a side bar is not part of the tab's arrangement).

**Editing target**:
The subtitle document to which ordinary editing commands apply: the current tab of the shell window that was active last ([ADR 0025](docs/adr/0025-multiple-windows.md)). A tool with an explicit pinned target may name a different unprotected document. Within a window it is distinct from the control or panel that currently has keyboard focus; focus moving to another window makes that window's current tab the editing target.
_Avoid_: Focused panel as a synonym for the document receiving edits.

**Protected reference**:
A document shown for optional comparison whose content cannot be changed by editing-target commands.
_Avoid_: Second editing target.

**Tool target**:
The document explicitly named by a tool for inspection or an operation. It follows the editing target by default and can be pinned independently; a protected reference permits inspection but no content changes.
_Avoid_: Keyboard focus as a synonym for the tool target.

### Appearance and timing

**Style**:
A named set of subtitle appearance defaults used by Lines, distinct from inline overrides and the application's theme.
_Avoid_: Theme as a synonym for subtitle Style.

**Style catalogue**:
A reusable collection of Styles outside the current Document.
_Avoid_: Catalogue without qualification; Document styles as a synonym.

**Font catalogue**:
A named collection of font-family names.
_Avoid_: Style catalogue, embedded fonts or bundled font files.

**ASS override tag**:
An instruction within subtitle text that affects presentation or timing.
_Avoid_: Filter as a synonym.

**Visual tool**:
A tool for manipulating subtitle placement, motion, scale, rotation, clipping or drawings in the video view.
_Avoid_: Video effect.

**Keyframe**:
A video frame identified by media indexing or an imported keyframe list, usable for navigation or snapping.
_Avoid_: Scene cut or ASS animation point as an equivalent term.

**Ink bounds**:
The smallest rectangle, in video pixels, that holds every pixel the subtitle renderer draws for one Line, or for every Line, on a frame.
_Avoid_: A Line's box, which is where its layout places it whether or not anything is drawn.

**Render check**:
Drawing a typeset Line alone on its frame and comparing its ink bounds with where the sign is, before an AI's typesetting reaches the review.
_Avoid_: Render compare or preview as separate terms.

**Time shift**:
An offset or alignment of chosen Line start or end times.
_Avoid_: Timing postprocessor as a synonym.

**Timing postprocessor**:
Timing adjustment using lead-in/out, continuity and keyframe tolerances.
_Avoid_: Postprocessor without qualification.

### Translation and automation

**Translation mode**:
Editing original and translated text together within each Line.
_Avoid_: Document comparison as a synonym.

**Original text / Translated text**:
The two text roles in Translation mode, within the same Line and Document.
_Avoid_: Second Document or Protected reference as names for the Original text field.

**Unconfirmed**:
The existing flag marking a Line for translation review. It is independent of saved state, spelling and general approval.
_Avoid_: Doubtful, unsaved or uncommitted as the user-facing label for this flag.

**Automation macro**:
A script-provided editing command, distinct from the script that registers it.
_Avoid_: Script as an interchangeable name for one registered command.

**Automation export filter**:
A compatibility-API term for a script-defined export-processing operation.
_Avoid_: Grid filter as a synonym.

**Hikari API**:
The one typed, versioned set of operations over the running application that plugins, AI tools, the MCP server and node-editor nodes call.
_Avoid_: Automation API or Lua API, which name Aegisub automation's interface.

**Node effect**:
A graph of typed nodes that turns karaoke Lines into Generated Lines marked `fx <name>`. An `.ass` stores it as a `graph <name>` Comment Line; a HikariSub Source File stores it as a `[graph]` Block.
_Avoid_: Template or effector, which name the stock karaoke templater's Lines and Kara Effector.

**Node effects mode**:
The window mode that edits a Document's node effects on a canvas, with its own panel layout and a preview on the video.
_Avoid_: Node editor as the mode's name; it is one panel (Graph) of the mode.

**Plugin**:
A `.hikariplugin` package that extends HikariSub through the Hikari API, installed per user. Its code runs in its own helper (Lua) or as its own program; a data-only plugin runs none. ADR 0034 calls the whole system an extension system, but each package is a plugin.
_Avoid_: Automation script or macro, which name Aegisub automation; extension or add-on for a package.

**Data-only plugin**:
A plugin package with no code: no `main` and no programs. It only adds themes, icons or content such as Styles, presets, snippets, dictionaries and layouts, and never starts a helper ([ADR 0034](docs/adr/0034-plugins-grow-into-an-extension-system.md)).
_Avoid_: Theme pack or resource pack as separate kinds; they are plugins.

**Program**:
An outside program a plugin declares in its manifest, bundled or downloaded with a pinned SHA-256, that HikariSub starts in its sandbox: a language server, an MCP server or a tool.
_Avoid_: Process or binary for the declared thing; a program can run as several processes.

**Problem**:
One finding on a Line in the problems list, with a severity, a message and optional quick fixes, from a plugin, a language server or an open QC note; shown as a squiggle and a Grid mark too.
_Avoid_: Diagnostic or lint; QC note for a plugin's finding.

**Pinned key**:
The minisign public key HikariSub recorded at a plugin's first signed install; updates must be signed by it unless the user re-trusts another.
_Avoid_: Trusted key as a synonym; a pinned key says who signed before, not that the plugin is verified.

**Plugin marketplace**:
HikariSub's own signed index of plugins, run only by us, and the one source of listed plugins and their automatic updates ([ADR 0022](docs/adr/0022-hikarisub-plugins.md)).
_Avoid_: Store, feed or curated index; there are no third-party feeds.

**Install link**:
`hikarisub://plugin/install?id=<id>`, the marketplace website's Install in HikariSub. It only chooses a listing: the index, the download checks and the install question are HikariSub's own.
_Avoid_: Deep link or protocol handler as the product term; there are no other `hikarisub://` links.

**Unverified**:
A plugin sideloaded from a `.hikariplugin` file rather than installed from the Plugin marketplace, signed or not. It never updates by itself.

**Operation**:
One named, read- or write-marked entry of the Hikari API, with schemas for its parameters and result.
_Avoid_: Command, which names a menu, toolbar or shortcut action.

**AI tool**:
A function a model can call: an Operation offered under a model-safe name, or a search the AI sidecar answers itself. The core tools are always offered; the others are in groups that `search_tools` finds.
_Avoid_: Operation as a synonym; tool target, which names a tool's Document.

**Skill**:
A folder of instructions for one kind of work, with a `SKILL.md` whose name and description Hikari AI always sees and whose body it reads when the work matches ([AI skills](docs/ai-skills.md)). Built in, or the user's own from the User folder; it grants no permission.
_Avoid_: Plugin or macro, which run code; prompt or preset.

**Attached Document**:
A Document the user named with `@` in an AI thread. The AI's tools see it as well as the editing target.

**MCP server**:
HikariSub serving its AI tools and the open Documents over MCP to agents outside it, such as Claude Code. It is off until the user turns it on, and never on with AI off.
_Avoid_: MCP client, which is the sidecar reaching other servers.

### Files

**User folder**:
The one folder holding what a user may edit or keep: settings, automation scripts and modules, dictionaries, catalogues, presets, autosaves, recovery and logs. Automation's `?user` is this folder. Bundled scripts, modules and dictionaries are copied into it; caches live elsewhere.
_Avoid_: Settings folder, data folder or config folder as names for it; program folder for the bundled files' source.

**Project**:
A folder opened in a shell window as its context: the Explorer shows it, the AI may read inside it, and its Project tier applies to the window. A window has one Project or none, and a subtitle file opened by itself has none ([ADR 0030](docs/adr/0030-open-a-folder-as-a-project.md)). The Project is the folder; the Session is what is open in which window; a Workspace is how one tab's panels are arranged.
_Avoid_: Workspace or Session as names for the folder; Project as a name for the Document.

**Project file**:
The optional `.hikari/project.toml` in a Project. A Project exists without one; HikariSub writes it when a Project-level setting first changes.
_Avoid_: Session file.

**Project tier**:
Where a shared thing (a Style catalogue, a layout, dictionary words, a preset or a setting) is kept in the Project's `.hikari/` folder rather than the User folder. The UI marks the two tiers **Project** and **Yours**.
_Avoid_: Workspace settings; Mine or User as the UI's name for the user's tier.

**HikariSub Source File**:
HikariSub's own text file format, `.hss`: one subtitle track with everything about how it is made, in Blocks that diff and merge in Git. It stores the sources of Generated Lines, never the Lines themselves ([ADR 0036](docs/adr/0036-hss-is-the-native-source-format.md), [spec](docs/formats/hss.md)).
_Avoid_: Project file (`.hikari/project.toml`), HSS file, source file without "HikariSub".

**Block**:
One record of a HikariSub Source File: a head text line and its fields, ended by an empty text line. A Line, a style, a Karaoke block, a note, a group, a template, a graph, an Effect block, motion data, a Chapter and a Mux recipe's blocks are each a Block.
_Avoid_: Section (an ASS `[Section]`), entry, record or event.

**Karaoke block**:
A sung line in a HikariSub Source File: its syllables with their timing, furigana, highlights and inline-fx, its kanji pairing and translation. The Grid shows it as a row, and templates select it as a karaoke Line.
_Avoid_: Karaoke Line, which is the `\k` Line an `.ass` stores and a Karaoke block compiles to.

**Effect block**:
A Line-making tool's settings and its source Line (a gradient, glow layers or a frame split), kept in a HikariSub Source File and generated at Compile.
_Avoid_: Node effect (a graph), the Effect field of a Line, effector.

**Generated Line**:
A Line that a template, a Node effect, an Effect block or motion data makes from its source. It is previewed, read-only, folded under its source, and written only by Compile.
_Avoid_: fx Line or output Line as the general name.

**Rules level**:
The level of the rules that make Generated Lines which a HikariSub Source File was made under, its `engine:` header field. A newer HikariSub keeps a file's output as it was until **Update rules** raises the level.
_Avoid_: Engine version, generator version (a motion block's `generator:`), format version.

**Bake**:
Turning a source's Generated Lines into ordinary Lines in its place, cut loose from the source, which stops generating.
_Avoid_: Apply (the `.ass` templater run), flatten or freeze.

**Compile**:
Making a file in ASS or another format from a HikariSub Source File and its includes, with the Generated Lines, without changing the source. Export, `hikarisub compile` and Also write ASS on save compile.
_Avoid_: Build, render (what libass does) or save.

**Mux**:
Writing a video, its kept tracks, the subtitle tracks, their fonts and the chosen chapters into one MKV, run by mkvmerge ([ADR 0037](docs/adr/0037-the-mux-runs-mkvmerge-as-a-separate-program.md), [spec](docs/ux/mkv-mux.md)).
_Avoid_: Export (a subtitle file), merge (Git's), remux as the general name.

**Mux recipe**:
The concrete picks for one Mux: the source video, each track kept, added or dropped with its properties, attachments, the chapter source and the output name. A HikariSub Source File keeps it in `[mux]` blocks, and a plain `.ass` in the Project file.
_Avoid_: Preset, which holds rules for new sources; job (a recipe run in the Mux queue).

**Chapter**:
A named point in a video, with optional end, nesting and names per language, grouped in editions. A HikariSub Source File keeps its own as `[chapter]` Blocks, and each Mux picks `.hss` chapters, the video's, or none.
_Avoid_: Bookmark (a Line mark), marker or section.

### Source control

**Repository**:
A Git working tree with its `.git`, found in a Project's folder (nested ones and submodules too) or holding an open Document's file. A Project can hold several; each is shown on its own ([ADR 0035](docs/adr/0035-source-control-is-built-in-and-runs-the-git-cli.md)).
_Avoid_: Project (the folder a window opened), Workspace or repo as its name in the UI.

**Host**:
The service that keeps a Repository's remote with its Pull requests and Checks: GitHub, GitLab or Forgejo.
_Avoid_: Provider (an AI provider), remote (Git's name for the URL), forge.

**Host instance**:
One Host's site: github.com, gitlab.com, codeberg.org, or a self-hosted URL. Each has at most one Account, and is chosen by a remote URL's host name.
_Avoid_: Server or Host when one site is meant.

**Account** (**Host account**):
A user's sign-in on one Source Control Host instance (`github.com`, `gitlab.com`, `codeberg.org`, or self-hosted). Its token stays in the system keychain, and plugins act through it without seeing the token. Distinct from a **HikariSub account** ([ADR 0041](docs/adr/0041-accounts-and-sync.md)).
_Avoid_: Login, profile; Account for an AI provider sign-in.

**HikariSub account**:
An optional GitHub-backed sign-in to HikariSub's own service (`accounts.hikarisub.org`) for opt-in settings and plugin sync, Cloud styles, and cloning GitHub repositories ([ADR 0041](docs/adr/0041-accounts-and-sync.md)). Its token stays in the local non-roaming OS keychain, it has zero AI features, and it is never linked to crash reports or analytics.
_Avoid_: Host account (a Source Control Host sign-in); cloud profile.

**Cloud style**:
An ASS Style plus the names of its fonts stored in the user's HikariSub account (up to 100 per account) and shown in the Style manager's **Cloud** tier ([ADR 0041](docs/adr/0041-accounts-and-sync.md)). Font files are never uploaded.
_Avoid_: Style catalogue (a local or synced collection of styles); synced font.

**Pull request**:
A request on a Host to merge one branch into another, with its review, Checks and merge. It also means GitLab's merge request; on a GitLab Repository the UI says "merge request".
_Avoid_: PR or MR in UI text; Review (the AI's Review panel).

**Check**:
One result a Host reports for a commit: a GitHub check run or commit status, a GitLab pipeline job, or a Forgejo commit status or Actions run.
_Avoid_: CI, build or test as the general name; Problem (the problems list).
