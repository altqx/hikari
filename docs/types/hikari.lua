---@meta hikari
-- LuaLS annotations for the `hikari` global of HikariSub plugins, generated from api.json by
-- `hikarisub --export-docs`. Put this file in your workspace's library; don't edit it.

---JSON null, as `hikari.null` stands for it.
---@class hikari.Null

---An error from HikariSub: the Hikari API's `{code, message, data}`.
---@class hikari.Error
---@field code string
---@field message string
---@field data? any

---A file handle: the handle, the path asked for, and `"read"` or `"write"`.
---@class hikari.File
---@field file string
---@field name string
---@field access "read"|"write"

---A panel or dialog event.
---@class hikari.UiEvent
---@field kind string
---@field widget? string
---@field value? any
---@field panel? string
---@field dialog? string
---@field button? string
---@field values? table<string, any>
---@field files? hikari.File[]

---An icon button in a quick pick's title row or on its active item.
---@class hikari.QuickPickButton
---@field id string
---@field icon string
---@field tooltip string

---@class hikari.QuickPickItem
---@field kind? "item"|"separator"
---@field id? string Needed by every item but a separator.
---@field label string
---@field description? string
---@field detail? string
---@field icon? string
---@field picked? boolean
---@field always_show? boolean
---@field disabled? string Why the item can't be picked.
---@field buttons? hikari.QuickPickButton[]

---@class hikari.QuickPickSpec
---@field title? string
---@field placeholder? string
---@field value? string
---@field items? hikari.QuickPickItem[]
---@field many? boolean
---@field match_on? ("description"|"detail")[]
---@field keep_order? boolean
---@field step? { current: integer, total: integer }
---@field back? boolean
---@field buttons? hikari.QuickPickButton[]
---@field filter? "fuzzy"|"none"
---@field busy? boolean
---@field active? string

---@class hikari.InputBoxSpec
---@field title? string
---@field prompt? string
---@field placeholder? string
---@field value? string
---@field selection? { from: integer, to: integer }
---@field password? boolean
---@field validation? { pattern?: string, message: string, min_length?: integer, max_length?: integer }
---@field step? { current: integer, total: integer }
---@field back? boolean
---@field message? { severity: "error"|"warning"|"info", text: string }|hikari.Null
---@field busy? boolean

---An open quick pick's event.
---@class hikari.QuickPickEvent
---@field kind "value"|"active"|"accept"|"button"|"back"|"hide"
---@field pick string
---@field value? string
---@field item? string
---@field items? string[]
---@field button? string

---An open input box's event.
---@class hikari.InputBoxEvent
---@field kind "value"|"accept"|"back"|"hide"
---@field box string
---@field value? string

---Stages the edits of one `hikari.document.edit`.
---@class hikari.Change
local Change = {}
---@param line integer
---@param fields table
function Change:set_line(line, fields) end
---@param fields table
---@param where { after?: integer, before?: integer }
function Change:insert_line(fields, where) end
---@param line integer
function Change:delete_line(line) end
---@param line integer
---@param before integer?
function Change:move_line(line, before) end
---@param name string
---@param fields table
function Change:set_style(name, fields) end
---@param name string
function Change:delete_style(name) end
---@param key string
---@param value string?
function Change:set_info(key, value) end

---A snapshot of one Document, at one revision.
---@class hikari.Snapshot
---@field document integer
---@field revision integer
---@field title string
---@field format string
---@field lines hikari.Line[]
---@field styles hikari.Style[]
---@field info { key: string, value: string }[]

---An open Document, as documents.list gives it.
---@alias hikari.DocumentId integer

---A skill's name, which is its folder's.
---@alias hikari.SkillName string

---A Line's stable id: it survives edits, moves and undo, unlike its row.
---@alias hikari.LineId integer

---Counts the Document's committed changes; a write names the revision it was prepared against.
---@alias hikari.Revision integer

---@alias hikari.LineField "comment"|"layer"|"start"|"end"|"style"|"actor"|"marginL"|"marginR"|"marginV"|"effect"|"text"|"translation"|"unconfirmed"|"generatedFrom"|"kind"|"includedFrom"

---What a Line is for: a dialogue line, a comment, a karaoke line, the kanji or translation of a karaoke block, a line a template or graph generated, a karaoke template, its code or a node graph, or the name of a group. First in 0.1.0.
---@alias hikari.LineKind "line"|"comment"|"karaoke"|"karaoke_part"|"generated"|"template"|"group"

---Times are milliseconds. In translation mode text is the original and translation the translated text.
---@class hikari.Line
---@field id hikari.LineId
---@field row integer 1-based position among the Document's Lines.
---@field comment? boolean
---@field layer? integer
---@field start? integer
---@field end? integer
---@field style? string
---@field actor? string
---@field marginL? integer
---@field marginR? integer
---@field marginV? integer
---@field effect? string
---@field text? string
---@field translation? string
---@field unconfirmed? boolean
---@field generatedFrom? hikari.LineId|hikari.Null The karaoke Line a templater run generated this one from.
---@field kind? hikari.LineKind
---@field includedFrom? string|hikari.Null The file the Line is included from, relative to the open .hss, or null. First in 0.1.0.

---The kind of a .hss block, by the word the file has for it; line is a Line. First in 0.1.0.
---@alias hikari.BlockKind "style"|"group"|"line"|"karaoke"|"note"|"edition"|"chapter"|"template"|"graph"|"effect"|"motion"|"mux"|"mux-track"|"mux-attachment"|"plugin"|"ass"

---A .hss block's id, as the file has it.
---@alias hikari.BlockId string

---One item of a .hss block, by the name docs/formats/hss.md gives it, x- keys included. The keys >, ~, + and / are a text line, a syllable, a highlight and a word break.
---@class hikari.BlockField
---@field key string
---@field value string|boolean As the file writes it, a body's lines joined with line feeds; true for a flag.

---A block of an open .hss. Times are milliseconds.
---@class hikari.Block
---@field id hikari.BlockId|hikari.Null null for the kinds without one: style, mux, mux-track, mux-attachment, plugin and ass.
---@field kind hikari.BlockKind
---@field name string|hikari.Null The name of a style, group, graph or attachment, a track's key, a plugin's id or an effect's kind.
---@field start integer|hikari.Null Of a line, karaoke, chapter or note.
---@field end integer|hikari.Null Of a line or karaoke.
---@field line hikari.LineId|hikari.Null The Line a line, karaoke or group block shows in.
---@field includedFrom string|hikari.Null The file the block is included from, relative to the open .hss, or null.
---@field fields? hikari.BlockField[] In file order, without those at their default. Left out for an included file the caller may not read, and for a block with more than 4 MiB of them.

---An ASS v4+ Style. Text fields hold the field's ASS text; colours are &HAABBGGRR.
---@class hikari.Style
---@field name string
---@field fontname? string
---@field fontsize? string
---@field primaryColour? string
---@field secondaryColour? string
---@field outlineColour? string
---@field backColour? string
---@field bold? boolean
---@field italic? boolean
---@field underline? boolean
---@field strikeOut? boolean
---@field scaleX? string
---@field scaleY? string
---@field spacing? string
---@field angle? string
---@field borderStyle? 1|3|4
---@field outline? string
---@field shadow? string
---@field alignment? string
---@field marginL? string
---@field marginR? string
---@field marginV? string
---@field encoding? string

---Line fields to set; the others keep their values.
---@class hikari.LineFields
---@field comment? boolean
---@field layer? integer
---@field start? integer
---@field end? integer
---@field style? string
---@field actor? string
---@field marginL? integer
---@field marginR? integer
---@field marginV? integer
---@field effect? string
---@field text? string
---@field translation? string
---@field unconfirmed? boolean

---Style fields to set; name renames it. A new Style starts from Arial 48.
---@class hikari.StyleFields
---@field name? string
---@field fontname? string
---@field fontsize? string
---@field primaryColour? string
---@field secondaryColour? string
---@field outlineColour? string
---@field backColour? string
---@field bold? boolean
---@field italic? boolean
---@field underline? boolean
---@field strikeOut? boolean
---@field scaleX? string
---@field scaleY? string
---@field spacing? string
---@field angle? string
---@field borderStyle? 1|3|4
---@field outline? string
---@field shadow? string
---@field alignment? string
---@field marginL? string
---@field marginR? string
---@field marginV? string
---@field encoding? string

---@alias hikari.Edit { op: "set_line", line: hikari.LineId, fields: hikari.LineFields }|{ op: "insert_line", after?: hikari.LineId, before?: hikari.LineId, fields?: hikari.LineFields }|{ op: "delete_line", line: hikari.LineId }|{ op: "move_line", line: hikari.LineId, before: hikari.LineId|hikari.Null }|{ op: "set_style", name: string, fields?: hikari.StyleFields }|{ op: "delete_style", name: string }|{ op: "set_info", key: string, value: string|hikari.Null }

---@alias hikari.SettingValue boolean|integer|number|string|string[]

---@class hikari.NodePort
---@field name string
---@field type string

---@class hikari.GrantedFile
---@field file string The handle files.read and files.write take.
---@field name string
---@field access "read"|"write"

---@class hikari.GrantedFolder
---@field folder string The handle files.list, files.read and files.write take with a path.
---@field name string
---@field access "read"|"write"

---@class hikari.FolderEntry
---@field path string Relative to the granted folder, with / between its parts.
---@field folder boolean

---The Project of the window the user works in; null without one.
---@alias hikari.Project hikari.Null|{ name: string, trusted: boolean }

---@class hikari.DialogControl
---@field name string
---@field kind "edit"|"textbox"|"intedit"|"floatedit"|"dropdown"|"checkbox"|"color"|"coloralpha"|"alpha" The control's Lua class, lowercased.
---@field label? string A checkbox's text.
---@field hint? string
---@field items? string[] A dropdown's choices.
---@field min? number
---@field max? number
---@field step? number A floatedit's step; 0 for none.

---@class hikari.DialogAnswer
---@field key? string The dialog's key: its script and its controls' kinds and names, as Automation remembers answers by. When given, the key alone decides which dialog the answer fills.
---@field controls? hikari.DialogControl[] The dialog's value-bearing controls, in order. Without a key, the answer fills the dialog of the script being run whose controls have these kinds and names; the other fields don't count.
---@field values table<string, string|number|boolean> The answered values by control name.
---@field button? string The pressed button's label; empty when the dialog was closed.

---@class hikari.Problem
---@field id? string Given by problems.list; problems.set ignores it.
---@field line? hikari.LineId Absent only for a QC note that matches no Line.
---@field time? integer A QC note's time in milliseconds; problems.set ignores it.
---@field field? "text"|"translation" text when omitted.
---@field from? integer UTF-16 offset in the field; with to, the squiggle. The whole Line when omitted.
---@field to? integer
---@field severity "error"|"warning"|"info"|"hint"
---@field message string
---@field code? string The check's own name, such as a grammar rule.
---@field source? { kind: "qc"|"plugin"|"server", id: string, set?: string, name: string } Given by problems.list.
---@field fixes? { title: string, edits: { from: integer, to: integer, insert: string }[] }[]

---A theme role, so the mark follows the theme and high contrast.
---@alias hikari.MarkColour "accent"|"warning"|"danger"|"success"|"muted"

---A started program, such as p1.
---@alias hikari.ProgramProcess string

---A parse or compile diagnostic in a .hss document.
---@class hikari.HssDiagnostic
---@field line integer
---@field column integer
---@field severity "error"|"warning"|"info"
---@field code string
---@field message string
---@field excerpt? string

---One targeted edit to a .hss source document.
---@alias hikari.HssPatchEdit { op: "replace_block", id: string, source: string }|{ op: "upsert_block", source: string, id?: string, afterId?: string }|{ op: "delete_block", id: string }|{ op: "replace_lines", startLine: integer, endLine: integer, text: string }|{ op: "replace_text", search: string, replace: string, all?: boolean }

---An exact sRGB and ASS color sample with WCAG relative luminance.
---@class hikari.VisualColorSample
---@field srgb string Uppercase #RRGGBB hex string.
---@field ass string ASS BGR color tag value (&HBBGGRR&).
---@field r integer
---@field g integer
---@field b integer
---@field luminance number

---The params of documents.list.
---@alias hikari.DocumentsListParams table<string, any>

---The result of documents.list.
---@class hikari.DocumentsListResult
---@field documents { document?: hikari.DocumentId, title?: string, path?: string|hikari.Null, format?: string, revision?: hikari.Revision, editingTarget?: boolean, reference?: boolean, dirty?: boolean, readOnly?: boolean }[]

---The params of documents.get.
---@class hikari.DocumentsGetParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of documents.get.
---@class hikari.DocumentsGetResult
---@field document? hikari.DocumentId
---@field title? string
---@field path? string|hikari.Null
---@field format? string A formats.list id: ass, srt, tmplayer, microdvd, mpl2, text or plugin:<plugin id>/<format id>.
---@field revision? hikari.Revision
---@field editingTarget? boolean
---@field reference? boolean The protected comparison reference.
---@field dirty? boolean
---@field readOnly? boolean A macro holds it, or it is the protected reference.
---@field lineCount? integer
---@field styleCount? integer
---@field draftLine? hikari.LineId|hikari.Null The Line with uncommitted Line editor changes; a write commits them first.

---The params of lines.list.
---@class hikari.LinesListParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field offset? integer
---@field limit? integer 1000 when omitted.
---@field fields? hikari.LineField[] Only these fields besides id and row; all of them when omitted.

---The result of lines.list.
---@class hikari.LinesListResult
---@field revision hikari.Revision
---@field total? integer
---@field lines hikari.Line[]

---The params of lines.get.
---@class hikari.LinesGetParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field ids hikari.LineId[]
---@field fields? hikari.LineField[] Only these fields besides id and row; all of them when omitted.

---The result of lines.get.
---@class hikari.LinesGetResult
---@field revision hikari.Revision
---@field total? integer
---@field lines hikari.Line[]

---The params of lines.find.
---@class hikari.LinesFindParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field text? string A case-sensitive substring.
---@field regex? string A regular expression, as Find and replace takes it.
---@field ignoreCase? boolean For regex.
---@field in? "text"|"translation"|"actor"|"effect"|"style" Where text and regex look; text when omitted.
---@field style? string
---@field actor? string
---@field effect? string
---@field comment? boolean
---@field from? integer Lines ending after this time, in milliseconds.
---@field to? integer Lines starting before this time, in milliseconds.
---@field limit? integer 500 when omitted; total still counts every match.
---@field fields? hikari.LineField[] Only these fields besides id and row; all of them when omitted.

---The result of lines.find.
---@class hikari.LinesFindResult
---@field revision hikari.Revision
---@field total? integer
---@field lines hikari.Line[]

---The params of styles.list.
---@class hikari.StylesListParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of styles.list.
---@class hikari.StylesListResult
---@field revision hikari.Revision
---@field styles hikari.Style[]

---The params of info.list.
---@class hikari.InfoListParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of info.list.
---@class hikari.InfoListResult
---@field revision hikari.Revision
---@field info { key: string, value: string }[]

---The params of selection.get.
---@class hikari.SelectionGetParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of selection.get.
---@class hikari.SelectionGetResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field active hikari.LineId|hikari.Null
---@field selected hikari.LineId[]

---The params of api.version.
---@alias hikari.ApiVersionParams table<string, any>

---The result of api.version.
---@class hikari.ApiVersionResult
---@field version integer

---The params of commands.list.
---@class hikari.CommandsListParams
---@field window? "global"|"subtitles"|"editor"|"video"|"audio"|"node graph"
---@field query? string A case-insensitive part of the command id or its name.

---The result of commands.list.
---@class hikari.CommandsListResult
---@field commands { command: string, name: string, window: "global"|"subtitles"|"editor"|"video"|"audio"|"node graph", enabled: boolean, disabledReason?: string, keys: string[], kind?: "hotkey"|"macro"|"plugin", file?: string, macro?: string }[]

---The params of panels.list.
---@alias hikari.PanelsListParams table<string, any>

---The result of panels.list.
---@class hikari.PanelsListResult
---@field panels { panel: string, title: string, open: boolean, floating: boolean, focused: boolean }[]

---The params of settings.list.
---@class hikari.SettingsListParams
---@field prefix? string Only ids starting with it, e.g. grid.

---The result of settings.list.
---@class hikari.SettingsListResult
---@field settings { setting: string, type: "boolean"|"integer"|"number"|"string"|"stringList", scope: "profile"|"collections"|"workspace", default: hikari.SettingValue, value: hikari.SettingValue, title?: string, source?: string, projectable?: boolean }[]

---The params of settings.get.
---@class hikari.SettingsGetParams
---@field settings string[] Setting ids from settings.list; any other id answers not_found.

---The result of settings.get.
---@class hikari.SettingsGetResult
---@field values table<string, hikari.SettingValue>

---The params of commands.run.
---@class hikari.CommandsRunParams
---@field command string A command id from commands.list.

---The result of commands.run.
---@class hikari.CommandsRunResult
---@field command string
---@field ran true

---The params of panels.open.
---@class hikari.PanelsOpenParams
---@field panel string A panel id from panels.list.

---The result of panels.open.
---@class hikari.PanelsOpenResult
---@field panel string
---@field title string
---@field open boolean
---@field floating boolean
---@field focused boolean

---The params of panels.close.
---@class hikari.PanelsCloseParams
---@field panel string A panel id from panels.list.

---The result of panels.close.
---@class hikari.PanelsCloseResult
---@field panel string
---@field title string
---@field open boolean
---@field floating boolean
---@field focused boolean

---The params of panels.focus.
---@class hikari.PanelsFocusParams
---@field panel string A panel id from panels.list.

---The result of panels.focus.
---@class hikari.PanelsFocusResult
---@field panel string
---@field title string
---@field open boolean
---@field floating boolean
---@field focused boolean

---The params of settings.open.
---@class hikari.SettingsOpenParams
---@field setting? string A setting id from settings.list, such as appearance.theme or plugin.<plugin id>.<setting id>.
---@field scope? "yours"|"project" The tab; yours when omitted.

---The result of settings.open.
---@class hikari.SettingsOpenResult
---@field opened true

---The params of settings.set.
---@class hikari.SettingsSetParams
---@field setting string A setting id from settings.list; any other id answers not_found.
---@field value hikari.SettingValue

---The result of settings.set.
---@class hikari.SettingsSetResult
---@field setting string
---@field value hikari.SettingValue

---The params of document.apply.
---@class hikari.DocumentApplyParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision hikari.Revision The revision the edits were prepared against.
---@field name string A few words naming the change, as the user reads it in the review and in History after the caller's name.
---@field edits hikari.Edit[] Applied in order; any refusal leaves the Document as it was.

---The result of document.apply.
---@class hikari.DocumentApplyResult
---@field revision hikari.Revision
---@field inserted hikari.LineId[] New Lines, in edit order.
---@field changed boolean False when the edits changed nothing: no undo step was added.
---@field idleTemplates? hikari.LineId[] Edited Lines of a .hss that hold an ASS template, its code or a graph. There they are plain comments and make no Lines: a .hss runs only its own template and graph blocks. Given only when there are any.

---The params of selection.set.
---@class hikari.SelectionSetParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field selected hikari.LineId[]
---@field active? hikari.LineId|hikari.Null The first selected Line when omitted.

---The result of selection.set.
---@class hikari.SelectionSetResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field active hikari.LineId|hikari.Null
---@field selected hikari.LineId[]

---The params of document.group_begin.
---@class hikari.DocumentGroupBeginParams
---@field name string A few words naming the grouped step, as the user reads it in History after the caller's name.

---The result of document.group_begin.
---@class hikari.DocumentGroupBeginResult
---@field document hikari.DocumentId

---The params of document.group_end.
---@alias hikari.DocumentGroupEndParams table<string, any>

---The result of document.group_end.
---@class hikari.DocumentGroupEndResult
---@field steps integer How many steps became one; 0 when the group made none. A group someone else's step ended earlier is no longer open.

---The params of video.info.
---@alias hikari.VideoInfoParams table<string, any>

---The result of video.info.
---@class hikari.VideoInfoResult
---@field open boolean
---@field width? integer
---@field height? integer
---@field aspect? integer[]
---@field frameShown? integer
---@field keyframes? integer[]

---The params of video.frame_at_time.
---@class hikari.VideoFrameAtTimeParams
---@field time integer Milliseconds.

---The result of video.frame_at_time.
---@class hikari.VideoFrameAtTimeResult
---@field frame integer

---The params of video.time_of_frame.
---@class hikari.VideoTimeOfFrameParams
---@field frame integer

---The result of video.time_of_frame.
---@class hikari.VideoTimeOfFrameResult
---@field time integer

---The params of video.frame.
---@class hikari.VideoFrameParams
---@field frame? integer Default: the frame shown, or with line the Line's first frame when it is not on the frame shown.
---@field subtitles? boolean Render the subtitles on it. Default true.
---@field document? hikari.DocumentId line's Document. Defaults to the active Document.
---@field line? hikari.LineId Draw this Line alone.
---@field crop? { x: integer, y: integer, width: integer, height: integer }
---@field maxEdge? integer Default 1024.
---@field maxPixels? integer The most pixels the image may have. No limit when omitted.

---The result of video.frame.
---@class hikari.VideoFrameResult
---@field frame integer
---@field width integer
---@field height integer
---@field crop { x: integer, y: integer, width: integer, height: integer }
---@field format "bgra"
---@field data string width * 4 bytes per row, top row first, base64.

---The params of video.ink_bounds.
---@class hikari.VideoInkBoundsParams
---@field frame? integer Default: the frame shown, or with line the Line's first frame when it is not on the frame shown.
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line? hikari.LineId This Line alone. Every Line when omitted.

---The result of video.ink_bounds.
---@class hikari.VideoInkBoundsResult
---@field frame integer
---@field bounds { x: integer, y: integer, width: integer, height: integer }|hikari.Null Null when nothing is drawn.

---The params of video.colours.
---@class hikari.VideoColoursParams
---@field frame? integer Default: the frame shown.
---@field points { x: integer, y: integer }[]
---@field radius? integer Default 0, the pixel alone.
---@field subtitles? boolean Sample with the subtitles drawn. Default false.

---The result of video.colours.
---@class hikari.VideoColoursResult
---@field frame integer
---@field colours { x: integer, y: integer, colour: string }[]

---The params of video.keyframes.
---@class hikari.VideoKeyframesParams
---@field from? integer Milliseconds. Default 0.
---@field to? integer Milliseconds. Default: the end.
---@field startMs? integer Window start in milliseconds (alias for from).
---@field endMs? integer Window end in milliseconds (alias for to).
---@field limit? integer Maximum keyframes to return (default 500).
---@field includeDetails? boolean Include ptsMs and type fields on each keyframe entry.

---The result of video.keyframes.
---@class hikari.VideoKeyframesResult
---@field keyframes { frame: integer, time: integer, ptsMs?: integer, type?: "keyframe"|"scene_cut" }[]
---@field total integer Every keyframe in the range; the first 500 are listed.

---The params of video.frames.
---@class hikari.VideoFramesParams
---@field from integer
---@field to integer
---@field stride? integer Default 1, every frame.
---@field maxEdge? integer Default 64.
---@field format? "luma"|"bgra" Default luma, one byte per pixel.
---@field subtitles? boolean Render the subtitles on them. Default false.

---The result of video.frames.
---@class hikari.VideoFramesResult
---@field width integer
---@field height integer
---@field format "luma"|"bgra"
---@field frames { frame: integer, data: string }[]

---The params of video.set_keyframes.
---@class hikari.VideoSetKeyframesParams
---@field frames integer[]
---@field file? string A writable file handle, from files.pick or files.open.

---The result of video.set_keyframes.
---@class hikari.VideoSetKeyframesResult
---@field count integer
---@field file? string

---The params of audio.info.
---@alias hikari.AudioInfoParams table<string, any>

---The result of audio.info.
---@class hikari.AudioInfoResult
---@field open boolean
---@field ready? boolean
---@field duration? integer
---@field sampleRate? integer
---@field channels? integer

---The params of audio.peaks.
---@class hikari.AudioPeaksParams
---@field start? integer
---@field end? integer
---@field buckets? integer Default 256.
---@field startMs? integer Window start in milliseconds (alias for start).
---@field endMs? integer Window end in milliseconds (alias for end).
---@field includeDb? boolean Include peakDb and rmsDb dBFS arrays in the result.

---The result of audio.peaks.
---@class hikari.AudioPeaksResult
---@field start integer
---@field end integer
---@field min integer[]
---@field max integer[]
---@field peakDb? number[] Per-bucket peak amplitude in dBFS (floor -96).
---@field rmsDb? number[] Per-bucket RMS level in dBFS (floor -96).

---The params of files.list.
---@class hikari.FilesListParams
---@field folder? string A folder handle to list.
---@field path? string A folder inside it; default the folder itself.

---The result of files.list.
---@class hikari.FilesListResult
---@field files hikari.GrantedFile[]
---@field folders? hikari.GrantedFolder[]
---@field entries? hikari.FolderEntry[] With folder: in name order, at most 4096, without links that lead outside it.
---@field truncated? boolean Present when the folder holds more than 4096 entries.

---The params of files.read.
---@class hikari.FilesReadParams
---@field file? string A handle from files.list.
---@field folder? string Instead of file, a folder handle from files.list.
---@field path? string With folder, the file's path inside it, with / between its parts.
---@field encoding? "utf8"|"base64" Default utf8.

---The result of files.read.
---@class hikari.FilesReadResult
---@field file string
---@field size integer
---@field encoding "utf8"|"base64"
---@field data string

---The params of files.write.
---@class hikari.FilesWriteParams
---@field file? string A handle from files.list.
---@field folder? string Instead of file, a folder handle from files.list.
---@field path? string With folder, the file's path inside it, with / between its parts.
---@field encoding? "utf8"|"base64" Default utf8.
---@field data string

---The result of files.write.
---@class hikari.FilesWriteResult
---@field file string
---@field size integer
---@field staged? boolean True: waiting in the review, not on the disk yet.

---The params of skills.list.
---@alias hikari.SkillsListParams table<string, any>

---The result of skills.list.
---@class hikari.SkillsListResult
---@field skills { skill: hikari.SkillName, origin: "project"|"yours", files: string[] }[]

---The params of skills.read.
---@class hikari.SkillsReadParams
---@field skill hikari.SkillName
---@field file string A path skills.list gives, such as SKILL.md or references/tags.md.

---The result of skills.read.
---@class hikari.SkillsReadResult
---@field skill hikari.SkillName
---@field file string
---@field size integer
---@field data string

---The params of automation.macros.
---@class hikari.AutomationMacrosParams
---@field query? string Keep macros whose name, script or file name holds this, ignoring case.

---The result of automation.macros.
---@class hikari.AutomationMacrosResult
---@field macros { script: string, file: string, macro: string, ordinal: integer, description: string, enabled: boolean, disabledReason?: string }[]

---The params of automation.run_macro.
---@class hikari.AutomationRunMacroParams
---@field file string The script's file name.
---@field macro string
---@field answers? hikari.DialogAnswer[] One per dialog, in order, as macro.ran gives them.
---@field show? "never"|"prefilled" never (the default) answers a dialog whose key matches without showing it; prefilled shows it filled in. A dialog without a matching answer, and a question, is always shown.

---The result of automation.run_macro.
---@class hikari.AutomationRunMacroResult
---@field outcome "applied"|"refused"|"failed"|"cancelled"|"declined"|"stopped"|"lost"
---@field message string
---@field log string
---@field dialogs? hikari.DialogAnswer[] The answers its dialogs got, as macro.ran gives them; only when the caller sees the Document it ran on.

---The params of automation.run.
---@class hikari.AutomationRunParams
---@field name string The script's file name without .lua; an earlier script of that name is replaced.
---@field script string The whole Lua script, registering its macro with aegisub.register_macro.
---@field macro? string The macro to run, by its registered name; default the first.

---The result of automation.run.
---@class hikari.AutomationRunResult
---@field file string The saved script's file name.
---@field outcome "applied"|"refused"|"failed"|"cancelled"|"declined"|"stopped"|"lost"|"invalid"
---@field message string
---@field log string

---The params of translation.project.
---@class hikari.TranslationProjectParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of translation.project.
---@class hikari.TranslationProjectResult
---@field folder string|hikari.Null
---@field files { name: "PROJECT.md"|"GLOSSARY.md"|"CHARACTERS.md"|"STYLE.md", data: string }[]

---The params of translation.project_write.
---@class hikari.TranslationProjectWriteParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field file "PROJECT.md"|"GLOSSARY.md"|"CHARACTERS.md"|"STYLE.md"
---@field data string

---The result of translation.project_write.
---@class hikari.TranslationProjectWriteResult
---@field file "PROJECT.md"|"GLOSSARY.md"|"CHARACTERS.md"|"STYLE.md"
---@field size integer

---The params of nodes.catalogue.
---@class hikari.NodesCatalogueParams
---@field category? string

---The result of nodes.catalogue.
---@class hikari.NodesCatalogueResult
---@field nodes { id: string, category: string, summary: string, inputs: hikari.NodePort[], outputs: hikari.NodePort[], params: table<string, any>, since: integer }[]

---The params of nodes.validate.
---@class hikari.NodesValidateParams
---@field graph table<string, any>

---The result of nodes.validate.
---@class hikari.NodesValidateResult
---@field valid boolean
---@field problems { node?: string, port?: string, message: string }[]

---The params of effects.graphs.
---@class hikari.EffectsGraphsParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of effects.graphs.
---@class hikari.EffectsGraphsResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field graphs { line: hikari.LineId, name: string, style: string, valid: boolean }[]

---The params of effects.graph.
---@class hikari.EffectsGraphParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId

---The result of effects.graph.
---@class hikari.EffectsGraphResult
---@field line hikari.LineId
---@field name string
---@field style string
---@field revision hikari.Revision
---@field graph table<string, any>|hikari.Null Null when the Line's text is no graph.
---@field valid boolean
---@field problems { node?: string, port?: string, message: string }[]

---The params of effects.edit.
---@class hikari.EffectsEditParams
---@field graph table<string, any> A graph as effects.graph gives it; {"format": 1, "nodes": [], "wires": []} starts an empty one.
---@field steps { op: "add"|"connect"|"disconnect"|"remove"|"set", type?: string, node?: string, fields?: table<string, any>, from?: string, to?: string, field?: string, value?: any }[] Applied in order; a refused step changes nothing.

---The result of effects.edit.
---@class hikari.EffectsEditResult
---@field graph table<string, any>
---@field added string[] The ids of the nodes added, in step order.
---@field valid boolean
---@field problems { node?: string, port?: string, message: string }[]

---The params of effects.preview.
---@class hikari.EffectsPreviewParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line? hikari.LineId A graph Line: its graph, name and Style.
---@field graph? table<string, any> A graph to run in place of the Line's.
---@field style? string The Style whose karaoke Lines it runs on; needed without line.
---@field name? string The graph's name, which the Lines' Effect "fx <name>" carries.
---@field sources? hikari.LineId[] Only these karaoke Lines; all of them when omitted.
---@field limit? integer How many generated Lines to give; default 20.

---The result of effects.preview.
---@class hikari.EffectsPreviewResult
---@field ran boolean False when a problem stopped the run; applying it would change nothing.
---@field complete boolean
---@field sources integer How many karaoke Lines ran.
---@field generated integer How many Lines the run made.
---@field lines string[] The first generated Lines, as ASS Dialogue lines.
---@field problems { node?: string, line?: hikari.LineId, message: string }[]

---The params of effects.save.
---@class hikari.EffectsSaveParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field graph table<string, any>
---@field line? hikari.LineId The graph Line to replace; omit it to add a graph.
---@field name? string A new graph's name.
---@field style? string A new graph's Style: whose karaoke Lines it runs on.

---The result of effects.save.
---@class hikari.EffectsSaveResult
---@field line hikari.LineId
---@field revision hikari.Revision
---@field graph table<string, any>
---@field valid boolean
---@field problems { node?: string, port?: string, message: string }[]

---The params of effects.apply.
---@class hikari.EffectsApplyParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId The graph Line.
---@field sources? hikari.LineId[] Only these Lines. Without it, the graph's chosen Lines: a typesetting graph's sources, or a karaoke graph's karaoke Lines but those it skips.

---The result of effects.apply.
---@class hikari.EffectsApplyResult
---@field revision hikari.Revision
---@field generated integer
---@field sources integer How many karaoke Lines got Lines.
---@field changed boolean

---The params of plugins.list.
---@alias hikari.PluginsListParams table<string, any>

---The result of plugins.list.
---@class hikari.PluginsListResult
---@field plugins { id: string, name: string, version: string, description: string, source: "file"|"marketplace", signed: boolean, enabled: boolean, tier: "restricted"|"unrestricted", revoked: boolean, commands: { command: string, title: string }[] }[]

---The params of plugins.manifest.
---@class hikari.PluginsManifestParams
---@field plugin string

---The result of plugins.manifest.
---@class hikari.PluginsManifestResult
---@field plugin string
---@field manifest table<string, any>

---The params of plugins.scaffold.
---@class hikari.PluginsScaffoldParams
---@field plugin string Reverse-DNS, lowercase: com.example.sign-counter. An earlier scaffold of that id is replaced.
---@field name string
---@field version? string Semantic version; default 0.1.0.
---@field description? string
---@field tier? "restricted"|"unrestricted" restricted (default) runs in the sandbox without ffi, io, os and debug; unrestricted needs the user's full trust at install.
---@field permissions? table<string, any> The manifest's permissions: documents.all, network {hosts, reason}, files, vcs.read.
---@field commands { id: string, title: string }[]
---@field code? string main.lua, registering each command with hikari.commands.register; the guide's first plugin when omitted.
---@field files? { path: string, text: string }[] More files beside main.lua and hikari-plugin.json.

---The result of plugins.scaffold.
---@class hikari.PluginsScaffoldResult
---@field plugin string
---@field folder string
---@field package string The packed .hikariplugin.
---@field files string[]
---@field manifest table<string, any>

---The params of plugins.review.
---@class hikari.PluginsReviewParams
---@field plugin? string A plugin plugins.scaffold made.
---@field file? string A .hikariplugin the user granted, by its files.list handle.

---The result of plugins.review.
---@class hikari.PluginsReviewResult
---@field plugin string
---@field name string
---@field version string
---@field change "install"|"update"|"reinstall"|"downgrade"
---@field installedVersion string
---@field tier "restricted"|"unrestricted" unrestricted may show web view panels and needs the user's full trust.
---@field needsRetrust boolean The signing key changed, or an unsigned package replaces a signed one.
---@field keyId string The signing key; empty when unsigned.
---@field pinnedKeyId string
---@field permissions string[]
---@field commands string[] The titles of the commands it adds.
---@field files { path: string, text: string }[]
---@field digest string

---The params of plugins.install.
---@class hikari.PluginsInstallParams
---@field plugin? string A plugin plugins.scaffold made.
---@field file? string A .hikariplugin the user granted, by its files.list handle.

---The result of plugins.install.
---@class hikari.PluginsInstallResult
---@field plugin string
---@field name string
---@field version string
---@field change "install"|"update"|"reinstall"|"downgrade"
---@field installedVersion string
---@field tier "restricted"|"unrestricted" unrestricted may show web view panels and needs the user's full trust.
---@field needsRetrust boolean The signing key changed, or an unsigned package replaces a signed one.
---@field keyId string The signing key; empty when unsigned.
---@field pinnedKeyId string
---@field permissions string[]
---@field commands string[] The titles of the commands it adds.
---@field files { path: string, text: string }[]
---@field digest string
---@field installed true

---The params of plugins.run.
---@class hikari.PluginsRunParams
---@field plugin string
---@field command string The command's id within the plugin, as in its manifest.

---The result of plugins.run.
---@class hikari.PluginsRunResult
---@field ran true

---The params of status_items.set.
---@class hikari.StatusItemsSetParams
---@field item string An id from contributes.statusItems.
---@field text? string Empty: icon only.
---@field icon? string An icon role or own:<id>; empty: text only.
---@field tooltip? string
---@field tone? "normal"|"warning"|"danger"
---@field visible? boolean

---The result of status_items.set.
---@class hikari.StatusItemsSetResult
---@field item string

---The params of formats.list.
---@alias hikari.FormatsListParams table<string, any>

---The result of formats.list.
---@class hikari.FormatsListResult
---@field formats { id: string, title: string, extensions: string[], import: boolean, export: boolean, plugin?: string }[]

---The params of typeset.perspective.
---@class hikari.TypesetPerspectiveParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId
---@field quad { x: number, y: number }[] Script coordinates: top left, top right, bottom right, bottom left.
---@field origin? "center"|"nofax"|"keep" Where \org goes: the quad's centre (default), the centre without \fax, or where the Line has it.

---The result of typeset.perspective.
---@class hikari.TypesetPerspectiveResult
---@field line hikari.LineId
---@field text string
---@field transform table<string, any>

---The params of typeset.clip.
---@class hikari.TypesetClipParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId
---@field rect? { x1: number, y1: number, x2: number, y2: number } Script coordinates, rounded to whole units.
---@field vector? string ASS drawing commands such as "m 0 0 l 100 0 100 50 0 50"; empty removes the vector clip.
---@field inverse? boolean \iclip: draw outside the clip.

---The result of typeset.clip.
---@class hikari.TypesetClipResult
---@field line hikari.LineId
---@field text string The Line's text with the tags written; nothing is applied.

---The params of typeset.drawing.
---@class hikari.TypesetDrawingParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId
---@field shape string ASS drawing commands, in script units from the drawing's origin.
---@field position? { x: number, y: number }
---@field alignment? integer \an; 7 (top left) with position, else the Line's.

---The result of typeset.drawing.
---@class hikari.TypesetDrawingResult
---@field line hikari.LineId
---@field text string The Line's text with the tags written; nothing is applied.

---The params of typeset.shift.
---@class hikari.TypesetShiftParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[]
---@field dx number Script units.
---@field dy number
---@field kinds? ("position"|"move_start"|"move_end"|"clip"|"drawing"|"origin")[] What moves; every kind but drawing when omitted.

---The result of typeset.shift.
---@class hikari.TypesetShiftResult
---@field lines { line: hikari.LineId, text: string }[] The Lines the change alters, with their new text; nothing is applied.

---The params of typeset.hydra.
---@class hikari.TypesetHydraParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[] Multiply and the line gradients count them in this order.
---@field tag string A Hydra tag without the backslash: blur, bord, be, alpha, 1a, 3a, 4a, 1c (or c), 3c, 4c, fad, fax, fay, fs, fsp, shad, xbord, ybord, xshad, yshad, pos or t.
---@field change "set"|"add"|"multiply"|"gradient"
---@field values number[] set: the value; add: what to add; multiply: the start; gradient: the first value. Colours are R, G, B.
---@field perLine? number[] multiply: added for each Line.
---@field byLine? "set"|"add" multiply: set each Line's value, or add to it. Default set.
---@field to? number[] gradient: the last value.
---@field across? "characters"|"lines" gradient: default characters.
---@field decreasing? boolean gradient: run from the end.

---The result of typeset.hydra.
---@class hikari.TypesetHydraResult
---@field lines { line: hikari.LineId, text: string }[] The Lines the change alters, with their new text; nothing is applied.

---The params of typeset.check.
---@class hikari.TypesetCheckParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId
---@field text? string The proposed text; the Line's own when omitted.
---@field target { quad: { x: number, y: number }[] }|{ box: { x: number, y: number, width: number, height: number } } Where the Line's ink should land, in script coordinates: a quad or a box.
---@field frame? integer Default: the frame shown when the Line is on it, else the Line's first.
---@field tolerance? number Video pixels; default 4.

---The result of typeset.check.
---@class hikari.TypesetCheckResult
---@field line hikari.LineId
---@field frame integer
---@field pass boolean
---@field error number|hikari.Null The largest distance between an edge of the ink's bounds and the target's, in video pixels; null when nothing is drawn.
---@field ink { x: number, y: number, width: number, height: number }|hikari.Null
---@field target { x: number, y: number, width: number, height: number }

---The params of typeset.apply.
---@class hikari.TypesetApplyParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision hikari.Revision
---@field name string A few words naming the change, such as "Typeset the shop sign".
---@field lines { line: hikari.LineId, text: string, target: { quad: { x: number, y: number }[] }|{ box: { x: number, y: number, width: number, height: number } }, frame?: integer }[]
---@field tolerance? number Video pixels; default 4.

---The result of typeset.apply.
---@class hikari.TypesetApplyResult
---@field revision hikari.Revision
---@field inserted hikari.LineId[]
---@field changed boolean
---@field checks { line: hikari.LineId, frame: integer, pass: boolean, error: number|hikari.Null, ink: { x: number, y: number, width: number, height: number }|hikari.Null, target: { x: number, y: number, width: number, height: number } }[]

---The params of project.info.
---@alias hikari.ProjectInfoParams table<string, any>

---The result of project.info.
---@class hikari.ProjectInfoResult
---@field project hikari.Project

---The params of vcs.refs.
---@class hikari.VcsRefsParams
---@field document? hikari.DocumentId Defaults to the active Document; an unsaved one gives the Project's repository.
---@field limit? integer How many recent commits; 50 when left out.

---The result of vcs.refs.
---@class hikari.VcsRefsResult
---@field root string The repository's work tree.
---@field path string|hikari.Null The Document's path in the repository, '/'-separated; null for the Project's.
---@field head hikari.Null|{ ref: string|hikari.Null, commit: string } null before the first commit.
---@field branches { name: string, commit: string, current: boolean }[] At most 500, newest first.
---@field tags { name: string, commit: string }[] At most 500, newest first.
---@field commits { commit: string, summary: string, author: string, time: integer }[] The newest from HEAD.

---The params of vcs.show.
---@class hikari.VcsShowParams
---@field ref string A branch, tag, commit or revision such as HEAD~2.
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of vcs.show.
---@class hikari.VcsShowResult
---@field ref string
---@field commit string
---@field path string The Document's path in the repository, '/'-separated.
---@field text string The file at that commit, as UTF-8.

---The params of presence.set_text.
---@class hikari.PresenceSetTextParams
---@field text string Plain text; empty clears it.

---The result of presence.set_text.
---@alias hikari.PresenceSetTextResult table<string, any>

---The params of karaoke.syllables.
---@class hikari.KaraokeSyllablesParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId

---The result of karaoke.syllables.
---@class hikari.KaraokeSyllablesResult
---@field line hikari.LineId
---@field syllables { text: string, stripped: string, tag: string, start: integer, end: integer }[]

---The params of karaoke.split.
---@class hikari.KaraokeSplitParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[]
---@field bySyllable? boolean Default true: by syllable, with the language rules the user set; false: at spaces.

---The result of karaoke.split.
---@class hikari.KaraokeSplitResult
---@field lines { line: hikari.LineId, text: string }[] The Lines that change, with their new text; nothing is applied.

---The params of karaoke.time.
---@class hikari.KaraokeTimeParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId
---@field ends integer[] One per syllable, ascending, in ms from the video's start.

---The result of karaoke.time.
---@class hikari.KaraokeTimeResult
---@field line hikari.LineId
---@field text string The Line's text with the \k tags written; nothing is applied.

---The params of karaoke.onsets.
---@class hikari.KaraokeOnsetsParams
---@field start integer
---@field end integer

---The result of karaoke.onsets.
---@class hikari.KaraokeOnsetsResult
---@field onsets integer[]

---The params of karaoke.snap.
---@class hikari.KaraokeSnapParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[]
---@field window? integer Ms either side; default 100.

---The result of karaoke.snap.
---@class hikari.KaraokeSnapResult
---@field lines { line: hikari.LineId, text: string, moved?: integer }[] The Lines that change, with their new text; nothing is applied.

---The params of karaoke.kanji.
---@class hikari.KaraokeKanjiParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field romaji hikari.LineId
---@field kanji hikari.LineId
---@field multi? boolean Further syllables of a group become # syllables instead of joining the first.

---The result of karaoke.kanji.
---@class hikari.KaraokeKanjiResult
---@field line hikari.LineId
---@field text string
---@field clean boolean False when a group came out blank or the characters ran out: check it.

---The params of karaoke.furigana.
---@class hikari.KaraokeFuriganaParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId

---The result of karaoke.furigana.
---@class hikari.KaraokeFuriganaResult
---@field line hikari.LineId
---@field runs { base: string, reading: string }[]

---The params of karaoke.check.
---@class hikari.KaraokeCheckParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of karaoke.check.
---@class hikari.KaraokeCheckResult
---@field problems { line: hikari.LineId, kind: "unclosed"|"not_for_audio_editor"|"editor_only"|"total_not_duration"|"zero_length"|"outside_line", totalMs?: integer, durationMs?: integer, syllables?: integer[] }[]
---@field unlisted integer Problems past the listed ones.

---The params of karaoke.template_preview.
---@class hikari.KaraokeTemplatePreviewParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field line hikari.LineId

---The result of karaoke.template_preview.
---@class hikari.KaraokeTemplatePreviewResult
---@field line hikari.LineId
---@field lines { layer: integer, start: integer, end: integer, style: string, effect: string, text: string }[]

---The params of karaoke.apply_template.
---@class hikari.KaraokeApplyTemplateParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision hikari.Revision
---@field lines? hikari.LineId[] Default: every karaoke Line.
---@field name? string Default "Apply karaoke template".

---The result of karaoke.apply_template.
---@class hikari.KaraokeApplyTemplateResult
---@field revision hikari.Revision
---@field changed boolean

---The params of karaoke.align.
---@class hikari.KaraokeAlignParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[]
---@field program "whisperx"|"mfa"
---@field language? string WhisperX: a language code such as ja; default: it detects.
---@field dictionary? string MFA: the pronunciation dictionary, such as english_mfa.
---@field acousticModel? string MFA: the acoustic model, such as english_mfa.

---The result of karaoke.align.
---@class hikari.KaraokeAlignResult
---@field words { text: string, start: integer, end: integer }[]

---The params of marks.set.
---@class hikari.MarksSetParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field marks { line: hikari.LineId, colour: hikari.MarkColour, tooltip: string }[]

---The result of marks.set.
---@class hikari.MarksSetResult
---@field document hikari.DocumentId
---@field marked integer

---The params of marks.clear.
---@class hikari.MarksClearParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines? hikari.LineId[] These Lines only; every mark of the caller when omitted.

---The result of marks.clear.
---@class hikari.MarksClearResult
---@field document hikari.DocumentId

---The params of marks.list.
---@class hikari.MarksListParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of marks.list.
---@class hikari.MarksListResult
---@field document hikari.DocumentId
---@field marks { line: hikari.LineId, colour: hikari.MarkColour, tooltip: string }[]

---The params of problems.list.
---@class hikari.ProblemsListParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines? hikari.LineId[] These Lines only.
---@field severity? "error"|"warning"|"info"|"hint" This severity and worse only.
---@field source? string One source id only.

---The result of problems.list.
---@class hikari.ProblemsListResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field problems hikari.Problem[]

---The params of problems.set.
---@class hikari.ProblemsSetParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision hikari.Revision The revision the offsets were measured on; stale_revision when it moved.
---@field set? string The plugin's own name for this group of checks; default when omitted.
---@field problems hikari.Problem[]

---The result of problems.set.
---@class hikari.ProblemsSetResult
---@field document hikari.DocumentId
---@field count integer

---The params of problems.clear.
---@class hikari.ProblemsClearParams
---@field document? hikari.DocumentId Every Document when omitted.
---@field set? string Every set of the caller's when omitted.

---The result of problems.clear.
---@class hikari.ProblemsClearResult
---@field cleared integer

---The params of problems.fix.
---@class hikari.ProblemsFixParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field problem string An id from problems.list.
---@field fix integer The fix's index.

---The result of problems.fix.
---@class hikari.ProblemsFixResult
---@field revision hikari.Revision
---@field inserted hikari.LineId[] New Lines, in edit order.
---@field changed boolean False when the edits changed nothing: no undo step was added.
---@field idleTemplates? hikari.LineId[] Edited Lines of a .hss that hold an ASS template, its code or a graph. There they are plain comments and make no Lines: a .hss runs only its own template and graph blocks. Given only when there are any.

---The params of programs.run.
---@class hikari.ProgramsRunParams
---@field program string
---@field args? string[] ${file:N} becomes the path of files[N], which the program may then open.
---@field files? string[] Read-only unless the handle is writable.
---@field stdin? string
---@field encoding? "utf8"|"base64" Of stdin, stdout and stderr; utf8 when omitted.
---@field timeout? integer Milliseconds; 60000 when omitted.

---The result of programs.run.
---@class hikari.ProgramsRunResult
---@field exitCode integer
---@field stdout string
---@field stderr string
---@field encoding "utf8"|"base64"

---The params of programs.start.
---@class hikari.ProgramsStartParams
---@field program string
---@field args? string[]
---@field files? string[]
---@field encoding? "utf8"|"base64" Of what program.output carries and programs.send takes.

---The result of programs.start.
---@class hikari.ProgramsStartResult
---@field process hikari.ProgramProcess

---The params of programs.send.
---@class hikari.ProgramsSendParams
---@field process hikari.ProgramProcess
---@field data? string
---@field close? boolean

---The result of programs.send.
---@class hikari.ProgramsSendResult
---@field process hikari.ProgramProcess

---The params of programs.stop.
---@class hikari.ProgramsStopParams
---@field process hikari.ProgramProcess

---The result of programs.stop.
---@class hikari.ProgramsStopResult
---@field process hikari.ProgramProcess

---The params of vcs.status.
---@class hikari.VcsStatusParams
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.status.
---@class hikari.VcsStatusResult
---@field repositories string[] The folders of the repositories that are open.
---@field repository string The folder of the one this is about.
---@field trusted boolean In an untrusted folder Git only reads.
---@field branch string|hikari.Null
---@field commit string|hikari.Null
---@field operation? "merge"|"rebase" What waits for its conflicts.
---@field conflicts { path: string, change: "modified"|"added"|"new"|"deleted"|"renamed"|"conflict" }[]
---@field staged { path: string, change: "modified"|"added"|"new"|"deleted"|"renamed"|"conflict" }[]
---@field changes { path: string, change: "modified"|"added"|"new"|"deleted"|"renamed"|"conflict" }[]
---@field leftOut integer How many files are left out because of ai.exclude.
---@field leftOutBecause? string Why all files of a Project are left out, when its settings can't be read.
---@field branches { name: string, current: boolean, upstream?: string, ahead?: integer, behind?: integer }[]
---@field remotes string[]
---@field tags string[]
---@field stashes { stash: string, message: string, time: integer }[]

---The params of vcs.diff.
---@class hikari.VcsDiffParams
---@field paths? string[] Only these files, or the files in these folders.
---@field staged? boolean What the next commit would change.
---@field commit? string What this commit changed.
---@field since? string What changed from this branch, tag or commit to the last commit.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.diff.
---@class hikari.VcsDiffResult
---@field text string Each file with its changes. #12 is a Line's number.
---@field leftOut integer How many files are left out because of ai.exclude.
---@field shortened boolean Some changes didn't fit.
---@field leftOutBecause? string Why all files of a Project are left out, when its settings can't be read.

---The params of vcs.log.
---@class hikari.VcsLogParams
---@field path? string Only the commits that changed this file.
---@field branch? string A branch, tag or commit. Defaults to the last commit.
---@field limit? integer 30 when omitted.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.log.
---@class hikari.VcsLogResult
---@field commits { commit: string, summary: string, author: string, time: integer }[]

---The params of vcs.line_history.
---@class hikari.VcsLineHistoryParams
---@field line hikari.LineId
---@field document? hikari.DocumentId Defaults to the active Document.
---@field limit? integer 20 when omitted.

---The result of vcs.line_history.
---@class hikari.VcsLineHistoryResult
---@field uncommitted boolean The Line has changes that aren't committed.
---@field entries { commit: string, summary: string, author: string, time: integer, path: string, number: integer, added: boolean, before?: string, after: string }[]
---@field end "file_created"|"not_found_before"|"more_before"|"shallow_clone"|"kept_from_ai" Why it goes no further back.
---@field leftOutBecause? string Why all files of a Project are left out, when its settings can't be read.

---The params of vcs.stage.
---@class hikari.VcsStageParams
---@field paths string[] Paths from vcs.status, '/'-separated.
---@field loses? string[] The files whose staged version the user agreed to lose. HikariSub sets it.
---@field resolves? string[] The files in conflict that the user agreed to call resolved. HikariSub sets it.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.stage.
---@alias hikari.VcsStageResult table<string, any>

---The params of vcs.unstage.
---@class hikari.VcsUnstageParams
---@field paths string[] Paths from vcs.status, '/'-separated.
---@field loses? string[] The files whose staged version the user agreed to lose. HikariSub sets it.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.unstage.
---@alias hikari.VcsUnstageResult table<string, any>

---The params of vcs.discard.
---@class hikari.VcsDiscardParams
---@field paths string[] Paths from vcs.status, '/'-separated.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.discard.
---@alias hikari.VcsDiscardResult table<string, any>

---The params of vcs.commit.
---@class hikari.VcsCommitParams
---@field message string The first line is a summary.
---@field amend? boolean Replaces the last commit.
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field staged? string[] The files that have to be the staged ones.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.commit.
---@class hikari.VcsCommitResult
---@field commit string

---The params of vcs.branch_create.
---@class hikari.VcsBranchCreateParams
---@field name string The branch's name.
---@field from? string The branch to start from. Defaults to the last commit.
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.branch_create.
---@alias hikari.VcsBranchCreateResult table<string, any>

---The params of vcs.switch.
---@class hikari.VcsSwitchParams
---@field branch string The branch's name.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.switch.
---@alias hikari.VcsSwitchResult table<string, any>

---The params of vcs.stash_push.
---@class hikari.VcsStashPushParams
---@field message? string
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.stash_push.
---@alias hikari.VcsStashPushResult table<string, any>

---The params of vcs.stash_apply.
---@class hikari.VcsStashApplyParams
---@field stash string From vcs.status.
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.stash_apply.
---@class hikari.VcsStashApplyResult
---@field staged boolean What was staged is staged again.

---The params of vcs.fetch.
---@class hikari.VcsFetchParams
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.fetch.
---@alias hikari.VcsFetchResult table<string, any>

---The params of vcs.pull.
---@class hikari.VcsPullParams
---@field rebase? boolean Puts the user's commits on top instead of merging.
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.pull.
---@alias hikari.VcsPullResult table<string, any>

---The params of vcs.push.
---@class hikari.VcsPushParams
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field head? string The commit that has to be the last one of the current branch.
---@field to? string Where it has to go, such as origin/signs.
---@field address? string The address the remote has to have.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.push.
---@class hikari.VcsPushResult
---@field remote string
---@field branch string

---The params of hosts.pull_requests.
---@class hikari.HostsPullRequestsParams
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.pull_requests.
---@class hikari.HostsPullRequestsResult
---@field pullRequests { number: integer, title: string, state: "open"|"draft"|"merged"|"closed", author: string, url: string, branch: string, target: string, checks?: "passed"|"failed"|"running"|"neutral", review?: "approved"|"changes_requested"|"waiting" }[]
---@field waiting integer[] The numbers of the ones that wait for the user's review.
---@field more boolean The site has more than these.

---The params of hosts.pull_request.
---@class hikari.HostsPullRequestParams
---@field number integer
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.pull_request.
---@class hikari.HostsPullRequestResult
---@field number integer
---@field title string
---@field state "open"|"draft"|"merged"|"closed"
---@field author string
---@field url string
---@field branch string The branch it comes from.
---@field target string The branch it goes into.
---@field checks? "passed"|"failed"|"running"|"neutral" All its Checks together, when it has any.
---@field review? "approved"|"changes_requested"|"waiting"
---@field body string
---@field events { author: string, time: integer, kind: "comment"|"review"|"commit"|"note", verdict?: "approved"|"changes_requested"|"commented"|"dismissed", text: string }[]
---@field threads { thread: string, path: string, line?: integer, resolved: boolean, outdated: boolean, comments: { author: string, text: string }[] }[]
---@field leftOut integer How many threads are left out because of ai.exclude.
---@field leftOutBecause? string Why all files of a Project are left out, when its settings can't be read.
---@field runs { name: string, status: "passed"|"failed"|"running"|"neutral", url?: string }[] Its Checks.

---The params of hosts.pull_request_create.
---@class hikari.HostsPullRequestCreateParams
---@field title string
---@field body? string
---@field target? string The branch it goes into. Defaults to the repository's default branch.
---@field draft? boolean
---@field current? string The branch that has to be checked out. Without it, the current one.
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.pull_request_create.
---@class hikari.HostsPullRequestCreateResult
---@field number integer
---@field url string

---The params of vcs.repositories.
---@alias hikari.VcsRepositoriesParams table<string, any>

---The result of vcs.repositories.
---@class hikari.VcsRepositoriesResult
---@field repositories { repository: string, trusted: boolean, branch?: string }[]

---The params of vcs.stashes.
---@class hikari.VcsStashesParams
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.stashes.
---@class hikari.VcsStashesResult
---@field stashes { stash: string, message: string, time: integer }[]

---The params of vcs.remotes.
---@class hikari.VcsRemotesParams
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.remotes.
---@class hikari.VcsRemotesResult
---@field remotes { name: string, fetch: string, push: string }[]

---The params of vcs.branch_delete.
---@class hikari.VcsBranchDeleteParams
---@field branch string The branch's name.
---@field force? boolean
---@field tip? string The commit that has to be the branch's last one.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.branch_delete.
---@alias hikari.VcsBranchDeleteResult table<string, any>

---The params of vcs.stash_drop.
---@class hikari.VcsStashDropParams
---@field stash string From vcs.stashes.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.stash_drop.
---@alias hikari.VcsStashDropResult table<string, any>

---The params of vcs.init.
---@class hikari.VcsInitParams
---@field gitignore? boolean Adds a .gitignore that leaves out video, audio and HikariSub's own temporary files.

---The result of vcs.init.
---@class hikari.VcsInitResult
---@field repository string Its folder.

---The params of vcs.clone.
---@class hikari.VcsCloneParams
---@field address string A user name or password in it is left out.
---@field folder string The full path of the folder to make. The one around it has to exist.

---The result of vcs.clone.
---@class hikari.VcsCloneResult
---@field repository string Its folder.

---The params of vcs.merge_resolve.
---@class hikari.VcsMergeResolveParams
---@field path string From vcs.status's conflicts.
---@field take? "yours"|"theirs" Whose version wins where both changed the same. Yours is the current branch's.
---@field text? string The whole merged file, instead of take. Only for a file in UTF-8.
---@field seen? string What tells the conflict and the file from later ones.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of vcs.merge_resolve.
---@alias hikari.VcsMergeResolveResult table<string, any>

---The params of hosts.instances.
---@alias hikari.HostsInstancesParams table<string, any>

---The result of hosts.instances.
---@class hikari.HostsInstancesResult
---@field instances { host: string, kind: "github"|"gitlab"|"forgejo", user?: string }[]

---The params of hosts.comment.
---@class hikari.HostsCommentParams
---@field number integer The pull request's number.
---@field text string
---@field thread? string The thread to reply in.
---@field path? string The file to comment on, with line or oldLine.
---@field line? integer The text line after the change.
---@field oldLine? integer The text line before the change. A line that didn't change has both.
---@field oldPath? string Where the file was before, if it was renamed.
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field head? string The commit that has to be the last one of the pull request.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.comment.
---@alias hikari.HostsCommentResult table<string, any>

---The params of hosts.review_submit.
---@class hikari.HostsReviewSubmitParams
---@field number integer The pull request's number.
---@field verdict "comment"|"approve"|"request_changes"
---@field text? string
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field head? string The commit that has to be the last one of the pull request.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.review_submit.
---@alias hikari.HostsReviewSubmitResult table<string, any>

---The params of hosts.thread_resolve.
---@class hikari.HostsThreadResolveParams
---@field number integer The pull request's number.
---@field thread string
---@field resolved? boolean true when omitted.
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.thread_resolve.
---@alias hikari.HostsThreadResolveResult table<string, any>

---The params of hosts.merge.
---@class hikari.HostsMergeParams
---@field number integer The pull request's number.
---@field method? "merge"|"squash"|"rebase" Defaults to the first way the site allows.
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field head? string The commit that has to be the last one of the pull request.
---@field target? string The branch it has to go into.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.merge.
---@alias hikari.HostsMergeResult table<string, any>

---The params of hosts.checks.
---@class hikari.HostsChecksParams
---@field commit? string Defaults to the last commit of the current branch that is pushed.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.checks.
---@class hikari.HostsChecksResult
---@field commit string
---@field checks { name: string, status: "passed"|"failed"|"running"|"neutral", url?: string }[]

---The params of hosts.checks_rerun.
---@class hikari.HostsChecksRerunParams
---@field commit? string Defaults to the last commit of the current branch that is pushed.
---@field to? string Where it has to go, such as github.com/fansub/show.
---@field repository? string The folder of one of vcs.status's repositories. Defaults to the Project's, or the active Document's.

---The result of hosts.checks_rerun.
---@alias hikari.HostsChecksRerunResult table<string, any>

---The params of blocks.list.
---@class hikari.BlocksListParams
---@field document? hikari.DocumentId Active Document if omitted.
---@field kinds? hikari.BlockKind[] Filter by block kind.
---@field ids? hikari.BlockId[] Filter by block id.
---@field offset? integer
---@field limit? integer Default 1000; 4 MiB page cap.
---@field path? string Confined .hss path.
---@field folder? string Folder for path.

---The result of blocks.list.
---@class hikari.BlocksListResult
---@field revision hikari.Revision
---@field total integer How many blocks match, on all pages.
---@field blocks hikari.Block[]
---@field path? string Relative path inspected when path was supplied.

---The params of generated.bake.
---@class hikari.GeneratedBakeParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines? hikari.LineId[] The source Lines. Without it, every source of the file whose Lines are made and that no included file has.

---The result of generated.bake.
---@class hikari.GeneratedBakeResult
---@field revision hikari.Revision
---@field baked { source: hikari.LineId, lines: hikari.LineId[] }[] The new Lines of each source, in the order they were generated.
---@field left integer How many sources with generated Lines weren't baked.

---The params of generated.remove.
---@class hikari.GeneratedRemoveParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines hikari.LineId[] The source Lines.

---The result of generated.remove.
---@class hikari.GeneratedRemoveResult
---@field revision hikari.Revision
---@field removed integer How many blocks went.

---The params of generated.reroll.
---@class hikari.GeneratedRerollParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lines? hikari.LineId[] The source Lines. A block's other sources change too. Without it, the file's own seed and that of each block that has one.

---The result of generated.reroll.
---@class hikari.GeneratedRerollResult
---@field revision hikari.Revision

---The params of generated.update_rules.
---@class hikari.GeneratedUpdateRulesParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of generated.update_rules.
---@class hikari.GeneratedUpdateRulesResult
---@field revision hikari.Revision
---@field changed boolean False when the file has them already.

---The params of fonts.list.
---@class hikari.FontsListParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field sources? ("system"|"project"|"attached")[] Filter by source tier; defaults to all tiers.
---@field family? string Optional case-insensitive family substring filter.
---@field offset? integer Defaults to 0.
---@field limit? integer Defaults to 200.

---The result of fonts.list.
---@class hikari.FontsListResult
---@field total integer
---@field truncated boolean
---@field projectFolders string[]
---@field faces { family: string, families: string[], style: string, postscriptName: string, weight: integer, width: integer, italic: boolean, monospace: boolean, category: "serif"|"sans"|"monospace"|"display"|"script"|"unknown", source: "system"|"project"|"attached", file: string, faceIndex: integer, variableAxes: { tag: string, name: string, min: number, default: number, max: number }[], scripts: string[] }[]

---The params of fonts.audit.
---@class hikari.FontsAuditParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field includeUnusedStyles? boolean Also audit styles with no dialogue lines; defaults to true.
---@field maxMissingGlyphs? integer Cap on missing glyph entries returned; defaults to 200.
---@field path? string Relative path to a confined .ass or .hss file inside folder; mutually exclusive with document.
---@field folder? string Granted folder handle for path; defaults to project.

---The result of fonts.audit.
---@class hikari.FontsAuditResult
---@field document hikari.DocumentId|hikari.Null Open Document id, or null when auditing a disk path.
---@field revision hikari.Revision
---@field ok boolean
---@field summary { stylesCount: integer, usedFamiliesCount: integer, missingFamiliesCount: integer, missingGlyphsCount: integer, fauxStylesCount: integer, attachedFontsCount: integer, unusedAttachmentsCount: integer }
---@field usedFonts { family: string, styles: string[], lineCount: integer, available: boolean, sources: string[], variants: { bold: integer, italic: boolean, lineCount: integer, fauxBold: boolean, fauxItalic: boolean }[] }[]
---@field missingFamilies { family: string, styles: string[], lineIds: hikari.LineId[], lineCount: integer, suggestions?: { family: string, sources: string[], matchKind: "canonical_alias"|"normalized_exact"|"stem_exact"|"token_overlap", coversUsedText: boolean }[] }[]
---@field missingGlyphs { family: string, codepoint: string, char: string, lineIds: hikari.LineId[], count: integer }[]
---@field scriptMismatches? { family: string, script: string, styles: string[], lineIds: hikari.LineId[], missingCount: integer, totalScriptChars: integer, sampleMissingChars: string[], suggestedFamilies: string[] }[]
---@field fauxStyles { family: string, requestedWeight: integer, requestedItalic: boolean, fauxBold: boolean, fauxItalic: boolean, styles: string[], lineIds: hikari.LineId[] }[]
---@field attachedFonts { name: string, families: string[], size: integer, used: boolean }[]
---@field unusedAttachments { name: string, families: string[], size: integer }[]
---@field path? string Relative path audited when path was supplied.

---The params of fonts.check_coverage.
---@class hikari.FontsCheckCoverageParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field families string[] Candidate font family names to check.
---@field text? string Text whose distinct characters to verify.
---@field scripts? string[] Named Unicode scripts to verify (e.g. latin, vietnamese, cjk, thai, cyrillic, symbols).
---@field bold? boolean Prefer a bold face when selecting among variants.
---@field italic? boolean Prefer an italic face when selecting among variants.

---The result of fonts.check_coverage.
---@class hikari.FontsCheckCoverageResult
---@field checkedCount integer
---@field results { family: string, available: boolean, source?: "system"|"project"|"attached", coversAll: boolean, coverageRatio: number, coveredCount: integer, missingCount: integer, coveredCodepoints: { codepoint: string, char: string }[], missingCodepoints: { codepoint: string, char: string }[], scriptsCovered: string[], scriptsMissing: string[] }[]

---The params of fonts.search.
---@class hikari.FontsSearchParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field query? string Optional family or style substring query.
---@field text? string Optional text that matching fonts should cover.
---@field scripts? string[] Optional required script names (e.g. latin, cjk, thai, vietnamese, symbols).
---@field sources? ("system"|"project"|"attached")[]
---@field minWeight? integer
---@field maxWeight? integer
---@field italic? boolean
---@field monospace? boolean
---@field category? "serif"|"sans"|"monospace"|"display"|"script"
---@field requireFullCoverage? boolean When true (default), exclude fonts missing any requested text or script character.
---@field limit? integer Defaults to 25.

---The result of fonts.search.
---@class hikari.FontsSearchResult
---@field total integer
---@field truncated boolean
---@field matches { family: string, families: string[], style: string, postscriptName: string, weight: integer, width: integer, italic: boolean, monospace: boolean, category: "serif"|"sans"|"monospace"|"display"|"script"|"unknown", source: "system"|"project"|"attached", file: string, faceIndex: integer, variableAxes: { tag: string, name: string, min: number, default: number, max: number }[], scripts: string[], score: integer, coverageRatio: number, missingCount: integer }[]

---The params of fonts.collect.
---@class hikari.FontsCollectParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field families? string[] Specific families to collect; defaults to all fonts used by the Document.
---@field directory? string Relative directory inside the workspace project folder. Absolute paths and traversal are refused.
---@field folder? string Granted folder handle; defaults to project.
---@field overwrite? boolean Overwrite existing files with the same name; defaults to false.
---@field dryRun? boolean Plan collection without writing or staging files; defaults to false.

---The result of fonts.collect.
---@class hikari.FontsCollectResult
---@field directory string
---@field staged boolean
---@field dryRun boolean
---@field collected { family: string, file: string, relativePath: string, source: "system"|"project"|"attached", size: integer, sha256: string, status: "written"|"staged"|"skipped_exists"|"planned" }[]
---@field missingFamilies string[]
---@field warnings string[]

---The params of fonts.attach.
---@class hikari.FontsAttachParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Optional concurrency check against the current revision.
---@field name? string History and AI review label for the undo step.
---@field families? string[] Discovered project or system font families to attach.
---@field attachUsed? boolean Attach all available families used by the Document; defaults to false.
---@field files? string[] Relative font file paths inside the confined workspace folder. Traversal and non-font files are refused.
---@field folder? string Granted folder handle for relative file entries; defaults to project.
---@field pruneUnused? boolean Remove embedded font attachments whose families are not used by the Document; defaults to false.
---@field remove? string[] Exact embedded font attachment names to remove.
---@field replaceExisting? boolean Replace existing font attachments with the same name; defaults to false.

---The result of fonts.attach.
---@class hikari.FontsAttachResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field changed boolean
---@field attached { name: string, family: string, source: "project"|"system"|"workspace", size: integer, sha256: string }[]
---@field removed string[]
---@field skipped { name: string, reason: string }[]
---@field missingFamilies string[]
---@field warnings string[]

---The params of hss.inspect.
---@class hikari.HssInspectParams
---@field document? hikari.DocumentId Defaults to the active Document.

---The result of hss.inspect.
---@class hikari.HssInspectResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field isHss boolean
---@field source string|hikari.Null
---@field blocks hikari.Block[]
---@field diagnostics { severity: "error"|"warning"|"info", kind: string, message: string, file?: string, line?: integer, column?: integer }[]

---The params of media.active.
---@alias hikari.MediaActiveParams table<string, any>

---The result of media.active.
---@class hikari.MediaActiveResult
---@field video { open: boolean, path?: string, width?: integer, height?: integer, aspect?: integer[], fps?: number, frameCount?: integer, duration?: integer, frameShown?: integer, keyframes?: integer[], renderer?: string, streams: { index: integer, kind: string, codec?: string, language?: string, title?: string }[] }
---@field audio { open: boolean, ready?: boolean, path?: string, duration?: integer, sampleRate?: integer, channels?: integer }

---The params of hss.check.
---@class hikari.HssCheckParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field source? string Optional candidate .hss source to validate instead of the open Document.
---@field path? string Relative path to a confined .hss file inside folder; mutually exclusive with source, document, and paths.
---@field paths? string[] Up to 64 relative paths to confined .hss files inside folder; mutually exclusive with source, document, and path.
---@field folder? string Granted folder handle for path or paths; defaults to project.
---@field checkTemplates? boolean When true on a trusted document or project, evaluate [template] and generator blocks to report real compiledLines; untrusted documents skip Lua with templatesSkipped: "lua_untrusted".

---The result of hss.check.
---@class hikari.HssCheckResult
---@field revision? hikari.Revision
---@field valid boolean
---@field diagnostics hikari.HssDiagnostic[]
---@field blockCount integer
---@field compiledLines? integer
---@field luaEvaluated? boolean Whether Lua [template] or generator blocks were evaluated during this check.
---@field templatesSkipped? "not_evaluated"|"lua_untrusted" Present when generator blocks exist in the document or its includes and were not evaluated.
---@field path? string Relative path checked when path was supplied.
---@field totalFiles? integer Total files checked in a batch paths call.
---@field passedFiles? integer Number of valid files in a batch paths call.
---@field failedFiles? integer Number of invalid files in a batch paths call.
---@field results? { path: string, valid: boolean, diagnostics: hikari.HssDiagnostic[], blockCount: integer, compiledLines?: integer, luaEvaluated: boolean, templatesSkipped?: "not_evaluated"|"lua_untrusted" }[] Per-file check results when paths was supplied.

---The params of hss.patch.
---@class hikari.HssPatchParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Expected revision; defaults to current.
---@field name? string Undo step label.
---@field edits hikari.HssPatchEdit[] Ordered block, line-range, or text edits.
---@field allow_errors? boolean Apply even when compile diagnostics contain errors.
---@field dry_run? boolean Validate and return diagnostics without mutating the Document.
---@field dryRun? boolean Alias for dry_run: validate edits and return diagnostics without modifying the Document.

---The result of hss.patch.
---@class hikari.HssPatchResult
---@field revision hikari.Revision
---@field applied boolean
---@field changed boolean
---@field valid boolean
---@field diagnostics hikari.HssDiagnostic[]
---@field blockCount integer
---@field compiledLines? integer
---@field luaEvaluated? boolean Whether Lua [template] or generator blocks were evaluated during patch validation.
---@field templatesSkipped? "not_evaluated"|"lua_untrusted" Present when generator blocks exist in the patched document or its includes and were not evaluated.

---The params of media.inspect.
---@class hikari.MediaInspectParams
---@field file? string A granted file handle.
---@field folder? string A granted folder handle.
---@field path? string A relative file path inside folder.
---@field includeKeyframes? boolean Include active video keyframes when available.
---@field includeChapters? boolean Include container chapters (default true).

---The result of media.inspect.
---@class hikari.MediaInspectResult
---@field source string
---@field container string
---@field title? string|hikari.Null
---@field durationMs? integer|hikari.Null
---@field width? integer|hikari.Null
---@field height? integer|hikari.Null
---@field fps? number|hikari.Null
---@field tracks { id: integer, type: string, codec: string, name?: string, language?: string, default?: boolean, forced?: boolean, width?: integer, height?: integer, fps?: number, sampleRate?: integer, channels?: integer, bytes?: integer }[]
---@field chapters { startMs: integer, endMs?: integer|hikari.Null, title?: string }[]
---@field attachments { id: integer, fileName: string, contentType: string, size: integer, description?: string }[]
---@field embeddedSubtitles { id: integer, type: string, codec: string, name?: string, language?: string, default?: boolean, forced?: boolean }[]
---@field keyframes? integer[]

---The params of media.extract_audio.
---@class hikari.MediaExtractAudioParams
---@field startMs integer Clip start timestamp in milliseconds.
---@field endMs integer Clip end timestamp in milliseconds.
---@field format? "wav"|"mp3"|"opus" Output audio format (default wav).
---@field track? integer Zero-based audio stream index.
---@field sampleRate? integer Optional output sample rate in Hz.
---@field channels? integer Optional channel count (1 or 2).
---@field inlineAudio? boolean Include base64 audio bytes when clip size is at most 8 MiB.
---@field file? string Optional granted media file handle.
---@field folder? string Optional granted folder handle.
---@field path? string Relative media path inside folder.

---The result of media.extract_audio.
---@class hikari.MediaExtractAudioResult
---@field clipId string
---@field uri string
---@field mimeType string
---@field durationMs integer
---@field bytes integer
---@field format "wav"|"mp3"|"opus"
---@field data? string

---The params of mux.plan.
---@class hikari.MuxPlanParams
---@field folder? string Optional granted output folder handle.
---@field path? string Optional relative output .mkv/.webm path inside folder.
---@field document? hikari.DocumentId Subtitle Document to include (defaults to active).
---@field videoFile? string Optional granted source video file handle.
---@field videoFolder? string Optional granted folder handle for the source video.
---@field videoPath? string Relative source video path inside videoFolder.
---@field subtitleLanguage? string BCP 47 / ISO 639 subtitle track language.
---@field subtitleName? string Subtitle track name.
---@field title? string Output Matroska segment title.
---@field includeFonts? boolean Collect and attach fonts used by the subtitles (default true).
---@field chapters? "video"|"none" Chapter source selection.
---@field startMs? integer Optional cut start timestamp in milliseconds.
---@field endMs? integer Optional cut end timestamp in milliseconds.
---@field split? string Optional mkvmerge --split expression.
---@field keepSourceSubtitles? boolean Keep existing subtitle tracks from source video.
---@field trackIds? integer[] Explicit source track IDs to keep.

---The result of mux.plan.
---@class hikari.MuxPlanResult
---@field outputPath string
---@field container string
---@field sourceContainer? string
---@field isCut boolean
---@field split? string|hikari.Null
---@field tracks { sourceTrackId: integer, type: string, codec: string, keep: boolean, fromSource: boolean, language?: string, name?: string }[]
---@field attachments { name: string, mimeType: string, isFont: boolean, keep: boolean }[]
---@field missingFonts string[]
---@field warnings string[]
---@field argv string[]

---The params of mux.cut.
---@class hikari.MuxCutParams
---@field folder string Granted writable output folder handle.
---@field path string Relative output .mkv/.webm path inside folder.
---@field startMs integer Segment start timestamp in milliseconds.
---@field endMs integer Segment end timestamp in milliseconds.
---@field document? hikari.DocumentId Subtitle Document to include (defaults to active).
---@field videoFile? string Optional granted source video file handle.
---@field videoFolder? string Optional granted folder handle for the source video.
---@field videoPath? string Relative source video path inside videoFolder.
---@field subtitleLanguage? string BCP 47 / ISO 639 subtitle track language.
---@field subtitleName? string Subtitle track name.
---@field title? string Output Matroska segment title.
---@field includeFonts? boolean Collect and attach fonts used by the subtitles (default true).
---@field chapters? "video"|"none" Chapter source selection.
---@field keepSourceSubtitles? boolean Keep existing subtitle tracks from source video.
---@field trackIds? integer[] Explicit source track IDs to keep.
---@field overwrite? boolean Allow replacing an existing output file (default false).

---The result of mux.cut.
---@class hikari.MuxCutResult
---@field outputPath string
---@field outputs string[]
---@field bytes integer
---@field durationMs? integer
---@field split? string
---@field warnings string[]
---@field crc32? string|hikari.Null
---@field trackCount integer
---@field attachmentCount integer

---The params of mux.run.
---@class hikari.MuxRunParams
---@field folder string Granted writable output folder handle.
---@field path string Relative output .mkv/.webm path inside folder.
---@field document? hikari.DocumentId Subtitle Document to include (defaults to active).
---@field videoFile? string Optional granted source video file handle.
---@field videoFolder? string Optional granted folder handle for the source video.
---@field videoPath? string Relative source video path inside videoFolder.
---@field subtitleLanguage? string BCP 47 / ISO 639 subtitle track language.
---@field subtitleName? string Subtitle track name.
---@field title? string Output Matroska segment title.
---@field includeFonts? boolean Collect and attach fonts used by the subtitles (default true).
---@field chapters? "video"|"none" Chapter source selection.
---@field startMs? integer Optional cut start timestamp in milliseconds.
---@field endMs? integer Optional cut end timestamp in milliseconds.
---@field split? string Optional mkvmerge --split expression.
---@field keepSourceSubtitles? boolean Keep existing subtitle tracks from source video.
---@field trackIds? integer[] Explicit source track IDs to keep.
---@field overwrite? boolean Allow replacing an existing output file (default false).

---The result of mux.run.
---@class hikari.MuxRunResult
---@field outputPath string
---@field outputs string[]
---@field bytes integer
---@field durationMs? integer
---@field split? string
---@field warnings string[]
---@field crc32? string|hikari.Null
---@field trackCount integer
---@field attachmentCount integer

---The params of media.burn_clip.
---@class hikari.MediaBurnClipParams
---@field startMs integer Clip start timestamp in milliseconds.
---@field endMs integer Clip end timestamp in milliseconds.
---@field maxDurationMs? integer Optional duration cap override up to 180000 ms (default 60000).
---@field document? hikari.DocumentId Subtitle Document to burn (defaults to active).
---@field line? hikari.LineId Burn only this Line when given.
---@field renderer? "active"|"libass"|"vsfiltermod"|"ffmpeg-libass" Subtitle renderer to use (default active).
---@field mode? "exact"|"fast" exact pipes HikariSub's renderer into ffmpeg for 100% viewport parity; fast uses ASCII-staged ffmpeg ass filter (libass only).
---@field format? "mp4"|"webm" Output container format (default mp4).
---@field maxHeight? integer Maximum output height in pixels (default 720).
---@field includeAudio? boolean Include sliced source audio in the clip (default true).
---@field file? string Optional granted video file handle.
---@field folder? string Optional granted folder handle.
---@field path? string Relative video path inside folder.

---The result of media.burn_clip.
---@class hikari.MediaBurnClipResult
---@field clipId string
---@field uri string
---@field mimeType string
---@field durationMs integer
---@field bytes integer
---@field width? integer
---@field height? integer
---@field fps? number
---@field renderer string
---@field mode "exact"|"fast"
---@field format "mp4"|"webm"

---The params of clips.list.
---@alias hikari.ClipsListParams table<string, any>

---The result of clips.list.
---@class hikari.ClipsListResult
---@field clips { clipId: string, uri: string, mimeType: string, durationMs: integer, bytes: integer, renderer?: string, width?: integer, height?: integer }[]

---The params of clips.read.
---@class hikari.ClipsReadParams
---@field clipId string Clip identifier from ai/clips/.

---The result of clips.read.
---@class hikari.ClipsReadResult
---@field clipId string
---@field uri string
---@field mimeType string
---@field durationMs integer
---@field bytes integer
---@field renderer? string
---@field width? integer
---@field height? integer
---@field data string

---The params of audio.silence_segments.
---@class hikari.AudioSilenceSegmentsParams
---@field startMs? integer Window start in milliseconds; defaults to 0.
---@field endMs? integer Window end in milliseconds; defaults to audio duration.
---@field thresholdDb? number Silence threshold in dBFS; defaults to -40.
---@field minSilenceMs? integer Minimum silence interval duration in milliseconds; defaults to 300.
---@field minSpeechMs? integer Minimum speech interval duration in milliseconds; defaults to 100.
---@field windowMs? integer Analysis bucket duration in milliseconds; defaults to 20.
---@field kind? "all"|"silence"|"speech" Filter returned segments; defaults to all.
---@field limit? integer Maximum segments to return; defaults to 500.

---The result of audio.silence_segments.
---@class hikari.AudioSilenceSegmentsResult
---@field startMs integer
---@field endMs integer
---@field thresholdDb number
---@field minSilenceMs integer
---@field minSpeechMs integer
---@field windowMs integer
---@field segments { kind: "silence"|"speech", startMs: integer, endMs: integer, durationMs: integer, peakDb: number, rmsDb: number }[]
---@field total integer
---@field truncated boolean

---The params of timing.snap_to_keyframes.
---@class hikari.TimingSnapToKeyframesParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Optional concurrency check against the current revision.
---@field name? string History and AI review label for the undo step.
---@field dryRun? boolean Preview changes without modifying the Document; defaults to false.
---@field lines? hikari.LineId[] Explicit Line ids to target.
---@field scope? "selected"|"all" Target selected Lines or all Lines when lines is omitted.
---@field styles? string[] Optional style names filter.
---@field actors? string[] Optional actor names filter.
---@field includeComments? boolean Include commented Lines; defaults to false.
---@field startMs? integer Only include Lines overlapping at or after this millisecond timestamp.
---@field endMs? integer Only include Lines overlapping at or before this millisecond timestamp.
---@field maxSnapMs? integer Symmetric default keyframe snap distance in ms; defaults to 250.
---@field beforeStartMs? integer Max ms before start to snap; defaults to maxSnapMs.
---@field afterStartMs? integer Max ms after start to snap; defaults to maxSnapMs.
---@field beforeEndMs? integer Max ms before end to snap; defaults to maxSnapMs.
---@field afterEndMs? integer Max ms after end to snap; defaults to maxSnapMs.
---@field leadInMs? integer Extra lead-in search window before start in ms; defaults to 0.
---@field leadOutMs? integer Extra lead-out search window after end in ms; defaults to 0.
---@field edges? "both"|"start"|"end" Which edges to snap; defaults to both.
---@field minDurationMs? integer Minimum preserved Line duration in ms; defaults to 100.

---The result of timing.snap_to_keyframes.
---@class hikari.TimingSnapToKeyframesResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field dryRun boolean
---@field changed boolean
---@field scannedCount integer
---@field affectedCount integer
---@field snappedStarts integer
---@field snappedEnds integer
---@field truncated boolean
---@field changes { line: hikari.LineId, beforeStartMs: integer, beforeEndMs: integer, afterStartMs: integer, afterEndMs: integer, startKeyframe?: integer, endKeyframe?: integer }[]

---The params of timing.fix_overlaps.
---@class hikari.TimingFixOverlapsParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Optional concurrency check against the current revision.
---@field name? string History and AI review label for the undo step.
---@field dryRun? boolean Preview changes without modifying the Document; defaults to false.
---@field lines? hikari.LineId[] Explicit Line ids to target.
---@field scope? "selected"|"all" Target selected Lines or all Lines when lines is omitted.
---@field styles? string[] Optional style names filter.
---@field actors? string[] Optional actor names filter.
---@field includeComments? boolean Include commented Lines; defaults to false.
---@field startMs? integer Only include Lines overlapping at or after this millisecond timestamp.
---@field endMs? integer Only include Lines overlapping at or before this millisecond timestamp.
---@field strategy? "trim_previous"|"trim_next"|"midpoint"|"shift_next" Overlap resolution strategy; defaults to trim_previous.
---@field minGapMs? integer Minimum gap to enforce between consecutive Lines in ms; defaults to 0.
---@field maxOverlapMs? integer Only fix overlaps up to this duration in ms, leaving larger simultaneous overlaps untouched.
---@field minDurationMs? integer Minimum preserved Line duration in ms; defaults to 100.
---@field sameStyleOnly? boolean Only resolve overlaps between Lines sharing the same style; defaults to false.
---@field sameLayerOnly? boolean Only resolve overlaps on the same layer; defaults to true.

---The result of timing.fix_overlaps.
---@class hikari.TimingFixOverlapsResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field dryRun boolean
---@field changed boolean
---@field scannedCount integer
---@field overlapsFound integer
---@field overlapsFixed integer
---@field overlapsSkipped integer
---@field affectedCount integer
---@field truncated boolean
---@field changes { line: hikari.LineId, beforeStartMs: integer, beforeEndMs: integer, afterStartMs: integer, afterEndMs: integer }[]

---The params of timing.apply_lead.
---@class hikari.TimingApplyLeadParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Optional concurrency check against the current revision.
---@field name? string History and AI review label for the undo step.
---@field dryRun? boolean Preview changes without modifying the Document; defaults to false.
---@field lines? hikari.LineId[] Explicit Line ids to target.
---@field scope? "selected"|"all" Target selected Lines or all Lines when lines is omitted.
---@field styles? string[] Optional style names filter.
---@field actors? string[] Optional actor names filter.
---@field includeComments? boolean Include commented Lines; defaults to false.
---@field startMs? integer Only include Lines overlapping at or after this millisecond timestamp.
---@field endMs? integer Only include Lines overlapping at or before this millisecond timestamp.
---@field leadInMs? integer Milliseconds to extend start earlier (negative trims later); defaults to 0.
---@field leadOutMs? integer Milliseconds to extend end later (negative trims earlier); defaults to 0.
---@field shiftMs? integer Uniform shift applied to both start and end in ms; defaults to 0.
---@field minGapMs? integer Minimum gap to enforce between consecutive Lines in ms.
---@field maxGapCloseMs? integer Close gaps between consecutive Lines up to this duration in ms.
---@field preventOverlaps? boolean Clamp lead-in and lead-out against non-overlapping neighbours; defaults to true.
---@field minDurationMs? integer Minimum preserved Line duration in ms; defaults to 100.
---@field shiftTagTimes? boolean Adjust \move, \t, and \fad tag timings when lead-in shifts line start; defaults to false.

---The result of timing.apply_lead.
---@class hikari.TimingApplyLeadResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field dryRun boolean
---@field changed boolean
---@field scannedCount integer
---@field affectedCount integer
---@field truncated boolean
---@field changes { line: hikari.LineId, beforeStartMs: integer, beforeEndMs: integer, afterStartMs: integer, afterEndMs: integer }[]

---The params of align.run.
---@class hikari.AlignRunParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Optional concurrency check against the current revision.
---@field name? string History and AI review label for the undo step.
---@field dryRun? boolean Preview changes without modifying the Document; defaults to false.
---@field lines? hikari.LineId[] Explicit Line ids to target.
---@field scope? "selected"|"all" Target selected Lines or all Lines when lines is omitted.
---@field styles? string[] Optional style names filter.
---@field actors? string[] Optional actor names filter.
---@field includeComments? boolean Include commented Lines; defaults to false.
---@field startMs? integer Only include Lines overlapping at or after this millisecond timestamp.
---@field endMs? integer Only include Lines overlapping at or before this millisecond timestamp.
---@field program? "auto"|"whisperx"|"mfa" External aligner binary to invoke; defaults to auto.
---@field language? string WhisperX language code such as ja or en.
---@field dictionary? string MFA pronunciation dictionary name.
---@field acousticModel? string MFA acoustic model name.
---@field paddingMs? integer Optional padding added before start and after end in ms; defaults to 0.
---@field minDurationMs? integer Minimum preserved Line duration in ms; defaults to 100.

---The result of align.run.
---@class hikari.AlignRunResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field program "whisperx"|"mfa"
---@field dryRun boolean
---@field changed boolean
---@field scannedCount integer
---@field affectedCount integer
---@field truncated boolean
---@field words { text: string, startMs: integer, endMs: integer }[]
---@field changes { line: hikari.LineId, beforeStartMs: integer, beforeEndMs: integer, afterStartMs: integer, afterEndMs: integer, matchedWords?: integer }[]

---The params of qc.audit.
---@class hikari.QcAuditParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lineIds? hikari.LineId[] Restrict reported findings to these Line ids.
---@field offset? integer Zero-based starting Line index when lineIds is omitted.
---@field limit? integer Maximum number of Lines to inspect when lineIds is omitted.
---@field maxFindings? integer Maximum number of findings returned (default 200).
---@field categories? ("cps"|"cpl"|"max_lines"|"flash_duration"|"short_duration"|"long_duration"|"overlap"|"malformed_tags"|"missing_style"|"out_of_frame"|"duplicate_consecutive"|"problem")[] Limit checks to these categories.
---@field minSeverity? "error"|"warning"|"info"|"hint" Return findings at or above this severity.
---@field includeComments? boolean Include commented Lines in per-line checks (default false).
---@field thresholds? { cpsWarning?: number, cpsError?: number, maxCpl?: integer, maxLines?: integer, flashDurationMs?: integer, minDurationMs?: integer, maxDurationMs?: integer, allCharsForCps?: boolean, allCharsForWraps?: boolean }
---@field path? string Relative path to a confined subtitle file inside folder; mutually exclusive with document.
---@field folder? string Granted folder handle for path; defaults to project.
---@field excludeKaraoke? boolean Exclude karaoke, template, and generated FX lines from dialogue rules (cps, cpl, max_lines, duration, overlap, duplicate_consecutive); defaults to true.
---@field excludeDrawings? boolean Exclude ASS vector drawing (\p1+) lines from dialogue rules; defaults to true.
---@field excludePositionedSigns? boolean Exclude positioned sign lines (\pos, \move, \org) from dialogue rules; defaults to false.
---@field excludeStyles? string[] Style names to exclude from QC findings (case-insensitive).

---The result of qc.audit.
---@class hikari.QcAuditResult
---@field document hikari.DocumentId|hikari.Null Open Document id, or null when auditing a disk path.
---@field revision hikari.Revision
---@field inspectedLines integer
---@field totalFindings integer
---@field truncated boolean
---@field thresholds { cpsWarning: number, cpsError: number, maxCpl: integer, maxLines: integer, flashDurationMs: integer, minDurationMs: integer, maxDurationMs: integer, playResX: integer, playResY: integer }
---@field summary { bySeverity: { error: integer, warning: integer, info: integer, hint: integer }, byCategory: table<string, integer> }
---@field findings { lineId: hikari.LineId, lineIndex: integer, severity: "error"|"warning"|"info"|"hint", category: "cps"|"cpl"|"max_lines"|"flash_duration"|"short_duration"|"long_duration"|"overlap"|"malformed_tags"|"missing_style"|"out_of_frame"|"duplicate_consecutive"|"problem", metric: number, threshold: number, detail: string }[]
---@field path? string Relative path audited when path was supplied.

---The params of spelling.check.
---@class hikari.SpellingCheckParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lineIds? hikari.LineId[]
---@field offset? integer
---@field limit? integer Maximum Lines to check (default 200).
---@field language? string Optional installed dictionary code such as en_US.
---@field field? "text"|"translation" Line text field to check (default text).
---@field includeComments? boolean
---@field ignoreUppercase? boolean
---@field maxSuggestions? integer Maximum suggestions per word (default 5).
---@field maxFindings? integer Maximum findings returned (default 200).
---@field path? string Relative path to a confined subtitle file inside folder; mutually exclusive with document.
---@field folder? string Granted folder handle for path; defaults to project.

---The result of spelling.check.
---@class hikari.SpellingCheckResult
---@field document hikari.DocumentId|hikari.Null Open Document id, or null when checking a disk path.
---@field revision hikari.Revision
---@field language string
---@field availableLanguages string[]
---@field inspectedLines integer
---@field totalFindings integer
---@field truncated boolean
---@field findings { lineId: hikari.LineId, lineIndex: integer, word: string, start: integer, end: integer, byteStart: integer, byteEnd: integer, rawByteStart: integer, rawByteEnd: integer, ruleId: string, suggestions: string[] }[]
---@field path? string Relative path checked when path was supplied.

---The params of grammar.check.
---@class hikari.GrammarCheckParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lineIds? hikari.LineId[]
---@field offset? integer
---@field limit? integer Maximum Lines to check (default 50).
---@field dialect? string Optional grammar dialect code.
---@field field? "text"|"translation"
---@field includeComments? boolean
---@field rules? string[] Filter findings to these rule IDs.
---@field maxFindings? integer Maximum findings returned (default 200).
---@field path? string Relative path to a confined subtitle file inside folder; mutually exclusive with document.
---@field folder? string Granted folder handle for path; defaults to project.
---@field language? string Optional language tag override; non-English documents and karaoke romaji lines are skipped unless force is true or an English language is specified.
---@field force? boolean Force running English Harper rules even on non-English documents, non-Latin lines, or karaoke lines (default false).

---The result of grammar.check.
---@class hikari.GrammarCheckResult
---@field document hikari.DocumentId|hikari.Null Open Document id, or null when checking a disk path.
---@field revision hikari.Revision
---@field dialect string
---@field inspectedLines integer
---@field totalFindings integer
---@field truncated boolean
---@field findings { lineId: hikari.LineId, lineIndex: integer, ruleId: string, message: string, text: string, start: integer, end: integer, byteStart: integer, byteEnd: integer, rawByteStart: integer, rawByteEnd: integer, suggestions: string[] }[]
---@field path? string Relative path checked when path was supplied.
---@field language? string Resolved document or requested language tag, when known.
---@field skippedLines? integer Number of non-English or karaoke lines skipped by language-aware filtering.

---The params of japanese.tokenize.
---@class hikari.JapaneseTokenizeParams
---@field text? string Japanese text to tokenize directly (mutually exclusive with lineIds).
---@field document? hikari.DocumentId Defaults to the active Document when lineIds is given.
---@field lineIds? hikari.LineId[] Lines to tokenize (mutually exclusive with text).
---@field field? "text"|"translation"

---The result of japanese.tokenize.
---@class hikari.JapaneseTokenizeResult
---@field document? hikari.DocumentId
---@field revision? hikari.Revision
---@field items { lineId?: hikari.LineId, lineIndex?: integer, text: string, tokens: { surface: string, reading: string, hiragana: string, lemma: string, pos: string, start: integer, end: integer, byteStart: integer, byteEnd: integer }[], furigana: { base: string, reading: string, start: integer, end: integer, karaoke: string[] }[], syllables: { base: string, reading: string, karaoke: string }[] }[]

---The params of document.compare.
---@class hikari.DocumentCompareParams
---@field document? hikari.DocumentId Base Document (defaults to the active Document).
---@field otherDocumentId? hikari.DocumentId Another open Document to compare against (mutually exclusive with otherPath).
---@field otherPath? string Confined workspace subtitle file path to compare against (mutually exclusive with otherDocumentId).
---@field otherFolder? string Granted folder handle for relative otherPath (defaults to the active project or granted folders).
---@field compareBy? ("times"|"styles"|"visible")[] Optional subtitle alignment constraints; omit for semantic Myers diff.
---@field translationMode? boolean
---@field ignoreComments? boolean
---@field ignoreTagOnly? boolean Compare visible text without ASS override tags.
---@field offset? integer
---@field limit? integer Maximum change entries returned (default 100).

---The result of document.compare.
---@class hikari.DocumentCompareResult
---@field base { documentId: hikari.DocumentId, title: string, format: string, lineCount: integer }
---@field other { documentId?: hikari.DocumentId, path?: string, title: string, format: string, lineCount: integer }
---@field summary { unchanged: integer, added: integer, removed: integer, modified: integer, totalChanges: integer }
---@field truncated boolean
---@field changes { kind: "added"|"removed"|"modified", baseLineId?: hikari.LineId, baseIndex?: integer, otherLineId?: hikari.LineId, otherIndex?: integer, fields?: { field: string, before: string|integer|boolean, after: string|integer|boolean }[], textDiff?: { baseSpans: integer[][], otherSpans: integer[][] }, line?: { comment: boolean, layer: integer, start: integer, end: integer, style: string, actor: string, text: string } }[]

---The params of visual.sample_frame_color.
---@class hikari.VisualSampleFrameColorParams
---@field frame? integer 0-based frame index; mutually exclusive with timeMs. Defaults to the shown frame.
---@field timeMs? integer Video timestamp in milliseconds; mutually exclusive with frame.
---@field x? integer Pixel X coordinate for single-pixel sampling.
---@field y? integer Pixel Y coordinate for single-pixel sampling.
---@field rect? { x: integer, y: integer, width: integer, height: integer } Bounded sampling rectangle inside the decoded frame.
---@field subtitles? boolean Composite subtitles before sampling; defaults to false.
---@field compareColor? string Optional foreground color (#RRGGBB or &HBBGGRR&) for WCAG contrast checks.

---The result of visual.sample_frame_color.
---@class hikari.VisualSampleFrameColorResult
---@field frame integer
---@field timeMs integer|hikari.Null
---@field frameWidth integer
---@field frameHeight integer
---@field mode "pixel"|"rect"
---@field sampleCount integer
---@field region { x: integer, y: integer, width: integer, height: integer }
---@field exact hikari.VisualColorSample
---@field average hikari.VisualColorSample
---@field median hikari.VisualColorSample
---@field dominant hikari.VisualColorSample
---@field contrast { relativeLuminance: number, againstWhite: number, againstBlack: number, recommendedText: "#FFFFFF"|"#000000", recommendedAssText: "&HFFFFFF&"|"&H000000&", againstCompare?: number, passesAA?: boolean, passesAALarge?: boolean, passesAAA?: boolean }

---The params of visual.measure_text_bbox.
---@class hikari.VisualMeasureTextBboxParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field lineId? hikari.LineId Existing Line to render (optionally overridden by text/style).
---@field text? string Candidate ASS Line text to measure offscreen.
---@field style? string Optional Style override for candidate measurement.
---@field layer? integer
---@field marginL? integer
---@field marginR? integer
---@field marginV? integer
---@field startMs? integer
---@field endMs? integer
---@field frame? integer 0-based frame index; mutually exclusive with timeMs.
---@field timeMs? integer Render timestamp in milliseconds; mutually exclusive with frame.
---@field againstLineId? hikari.LineId Optional existing Line id to test pixel collision against.
---@field againstRect? { x: integer, y: integer, width: integer, height: integer } Optional script-resolution rectangle to test collision against.

---The result of visual.measure_text_bbox.
---@class hikari.VisualMeasureTextBboxResult
---@field document hikari.DocumentId
---@field playResX integer
---@field playResY integer
---@field renderer string|hikari.Null
---@field frame integer|hikari.Null
---@field timeMs integer|hikari.Null
---@field empty boolean
---@field bounds { x: integer, y: integer, width: integer, height: integer }|hikari.Null
---@field baseline number|hikari.Null
---@field overflowsFrame boolean
---@field overflowEdges { left: boolean, top: boolean, right: boolean, bottom: boolean }
---@field collision? { collides: boolean, intersection: { x: integer, y: integer, width: integer, height: integer }|hikari.Null, overlapArea: integer, overlapRatio: number, minDistancePx: number|hikari.Null, otherBounds: { x: integer, y: integer, width: integer, height: integer }|hikari.Null }

---The params of visual.solve_perspective.
---@class hikari.VisualSolvePerspectiveParams
---@field corners { x: number, y: number }[] Four target quad corners ordered top-left, top-right, bottom-right, bottom-left.
---@field width? number Source rectangle width in script pixels.
---@field height? number Source rectangle height in script pixels.
---@field sourceRect? { x?: number, y?: number, width: number, height: number } Explicit source bounding rectangle.
---@field document? hikari.DocumentId Optional Document for PlayRes/LayoutResY and lineId lookup.
---@field lineId? hikari.LineId Optional existing Line to measure as source geometry.
---@field originMode? "center"|"nofax"|"keep" How org is chosen; defaults to center.
---@field origin? { x: number, y: number }
---@field alignment? integer
---@field screenZ? number Optional camera focal distance override.

---The result of visual.solve_perspective.
---@class hikari.VisualSolvePerspectiveResult
---@field pos { x: number, y: number }
---@field org { x: number, y: number }
---@field frx number
---@field fry number
---@field frz number
---@field fax number
---@field fay number
---@field fscx number
---@field fscy number
---@field alignment integer
---@field screenZ number
---@field overrideBlock string
---@field reprojectedCorners { x: number, y: number }[]
---@field maxReprojectionErrorPx number

---The params of motion.inspect.
---@class hikari.MotionInspectParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field trackId? string Optional track id filter.
---@field includeFrames? boolean Include per-frame samples; defaults to false.
---@field maxFrames? integer Cap on returned frames when includeFrames is true; defaults to 120.

---The result of motion.inspect.
---@class hikari.MotionInspectResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field total integer
---@field tracks { id: string, name: string, source: string, kind: "transform"|"perspective", frameCount: integer, firstFrame?: integer|hikari.Null, lastFrame?: integer|hikari.Null, fps?: number|hikari.Null, width?: integer, height?: integer, sourceLineIds: hikari.LineId[], channels: table<string, any>, stats: table<string, any>, frames?: any[] }[]

---The params of motion.apply_tracking.
---@class hikari.MotionApplyTrackingParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Expected revision; defaults to current.
---@field lineIds hikari.LineId[] Target Line ids to track.
---@field trackId? string Id of an attached or document motion track.
---@field trackData? string Raw After Effects 6.0 keyframe data or CC Power Pin 4-point corner data.
---@field keyframes? table<string, any>[] Inline 2D transform frames ({x, y, scaleX?, scaleY?, rotation?}) or 4-point quads ({corners}).
---@field mode? "auto"|"transform"|"perspective" Tracking engine mode; defaults to auto.
---@field channels? { x?: boolean, y?: boolean, scale?: boolean, rotation?: boolean, rectClips?: boolean, vectorClips?: boolean, rectToVector?: boolean, clipsOnly?: boolean, absolute?: boolean, origin?: boolean, border?: boolean, shadow?: boolean, blur?: boolean, linear?: boolean, originMode?: "keep"|"center"|"nofax", fitFlat?: boolean, scaleBorders?: boolean }
---@field referenceFrame? integer 1-based reference frame inside the track; defaults to 1.
---@field fps? number Optional constant frame rate override when no video is open.
---@field sourceWidth? integer
---@field sourceHeight? integer
---@field dryRun? boolean Preview tracked lines without mutating the Document.
---@field name? string Undo step label.

---The result of motion.apply_tracking.
---@class hikari.MotionApplyTrackingResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field applied boolean
---@field dryRun boolean
---@field mode "transform"|"perspective"
---@field trackFrames integer
---@field sourceLines integer
---@field generatedLines integer
---@field sampleLines { id: hikari.LineId, startMs: integer, endMs: integer, text: string }[]

---The params of node.trace_image.
---@class hikari.NodeTraceImageParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Expected revision; defaults to current.
---@field file? string Granted file handle for the image.
---@field folder? string Granted folder handle containing path.
---@field path? string Relative path to the image inside folder (or the project folder).
---@field outputMode? "drawing"|"graph" Emit ASS vector drawing lines or a node-effect graph block; defaults to drawing.
---@field channel? "luma"|"alpha"|"red"|"green"|"blue" Image channel to trace; defaults to luma.
---@field mode? "threshold"|"levels" Single-threshold silhouette or multi-level posterization; defaults to threshold.
---@field threshold? number
---@field levels? integer
---@field banded? boolean
---@field cell? number
---@field tolerance? number
---@field blocky? boolean
---@field invert? boolean
---@field scale? number
---@field drawingScale? integer
---@field position? { x: number, y: number }
---@field style? string
---@field startMs? integer
---@field endMs? integer
---@field targetLineId? hikari.LineId Optional Line id to replace in single-layer drawing mode.
---@field graphName? string Optional name for the node graph block in graph mode.
---@field dryRun? boolean Trace and return preview without mutating the Document.
---@field name? string Undo step label.

---The result of node.trace_image.
---@class hikari.NodeTraceImageResult
---@field document hikari.DocumentId|hikari.Null
---@field revision hikari.Revision
---@field applied boolean
---@field dryRun boolean
---@field outputMode "drawing"|"graph"
---@field image { path: string, width: integer, height: integer, scaledWidth: number, scaledHeight: number, sha256: string }
---@field drawingScale integer
---@field layers { level: integer, threshold: number, contours: integer, drawingBytes: integer, drawing: string, assText: string }[]
---@field graphName? string
---@field graphValid? boolean
---@field graph? table<string, any>
---@field graphLineId? hikari.LineId
---@field lineIds hikari.LineId[]

---The params of project.status.
---@alias hikari.ProjectStatusParams table<string, any>

---The result of project.status.
---@class hikari.ProjectStatusResult
---@field project { name: string, root: string, trusted: boolean }|hikari.Null
---@field activeDocument hikari.DocumentId|hikari.Null
---@field tabs { id: hikari.DocumentId, title: string, path: string|hikari.Null, kind: string, dirty: boolean, active: boolean, reference: boolean, readOnly: boolean, revision: hikari.Revision }[]
---@field media { video: { open: boolean, path?: string, width?: integer, height?: integer, fps?: number, frameCount?: integer, durationMs?: integer }, audio: { open: boolean, path?: string, ready?: boolean, sampleRate?: integer, channels?: integer, durationMs?: integer }, keyframesCount?: integer }
---@field fonts { projectFolders: string[], attached: string[] }
---@field grantedFolders { folder: string, name: string, access: "read"|"write" }[]

---The params of project.list_files.
---@class hikari.ProjectListFilesParams
---@field folder? string Granted folder handle; defaults to project.
---@field path? string Relative subfolder inside the granted folder; defaults to the folder root.
---@field maxDepth? integer Maximum directory traversal depth (default 3).
---@field limit? integer Maximum number of entries to return (default 200).
---@field extensions? string[] Optional file extension filter (case-insensitive, e.g. hss, ass, srt).
---@field includeDirectories? boolean Include directory entries in results (default true when extensions is omitted).

---The result of project.list_files.
---@class hikari.ProjectListFilesResult
---@field folder string
---@field path string
---@field entries { path: string, kind: "file"|"directory", category?: "subtitle"|"video"|"audio"|"font"|"other", size?: integer }[]
---@field truncated boolean

---The params of project.open_document.
---@class hikari.ProjectOpenDocumentParams
---@field document? hikari.DocumentId Already-open document tab id to activate.
---@field path? string Relative path to a subtitle file inside the granted folder.
---@field folder? string Granted folder handle for path; defaults to project.

---The result of project.open_document.
---@class hikari.ProjectOpenDocumentResult
---@field opened boolean
---@field alreadyOpen boolean
---@field queued boolean
---@field document hikari.DocumentId|hikari.Null
---@field path string|hikari.Null

---The params of document.resample.
---@class hikari.DocumentResampleParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field revision? hikari.Revision Expected document revision for conflict checking.
---@field width integer Target PlayResX.
---@field height integer Target PlayResY.
---@field fromWidth? integer Optional source PlayResX override.
---@field fromHeight? integer Optional source PlayResY override.
---@field resample? boolean Scale styles, margins, tags, and drawings (default true; false updates PlayRes headers only).
---@field stretch? boolean Stretch aspect ratio instead of preserving proportions (default false).
---@field aspectMode? "keep"|"add_borders"|"crop"|"stretch" Aspect-ratio adaptation mode when explicit borders are omitted.
---@field borders? { left?: integer, right?: integer, top?: integer, bottom?: integer } Pixels added (+) or cropped (-) on each edge before scaling.
---@field matrix? "TV.601"|"PC.601"|"TV.709"|"PC.709"|"TV.FCC"|"PC.FCC"|"TV.240M"|"PC.240M" Target YCbCr Matrix for color conversion.
---@field adjustRotations? boolean Preserve 3D rotated line shapes across aspect or layout changes (default true).
---@field layoutWidth? integer Optional target LayoutResX (requires layoutHeight).
---@field layoutHeight? integer Optional target LayoutResY (requires layoutWidth).
---@field dryRun? boolean Preview resample counts and sample diffs without mutating the document (default false).
---@field name? string Optional undo step label.

---The result of document.resample.
---@class hikari.DocumentResampleResult
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field applied boolean
---@field dryRun boolean
---@field from { width: integer, height: integer, matrix?: string }
---@field to { width: integer, height: integer, matrix?: string }
---@field scaleX number
---@field scaleY number
---@field borders { left: integer, right: integer, top: integer, bottom: integer }
---@field stylesChanged integer
---@field linesChanged integer
---@field sampleChanges { line: hikari.LineId, row: integer, beforeText: string, afterText: string }[]
---@field unscaledWarnings { row: integer, value: string, tag: string }[]
---@field unadjustedRotations integer[]

---The params of document.export.
---@class hikari.DocumentExportParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field format "ass"|"srt"|"vtt"|"ttml"|"srv3" Target subtitle export format.
---@field path string Relative output path inside the granted folder with an extension matching format.
---@field folder? string Granted folder handle; defaults to project.
---@field overwrite? boolean Allow replacing an existing output file (default false).
---@field dryRun? boolean Compile and report export stats without writing or staging output (default false).
---@field filters? { stripComments?: boolean, stripEmpty?: boolean, stripTags?: boolean, fixStyles?: boolean, mergeOverlaps?: boolean, srtFontColour?: boolean, srtAlignmentTags?: boolean, vttPositions?: boolean, vttStyles?: boolean, vttKaraoke?: boolean, vttNotes?: boolean, forcedOnly?: boolean, noSdh?: boolean, lineIds?: hikari.LineId[] } Optional export filter settings.

---The result of document.export.
---@class hikari.DocumentExportResult
---@field document hikari.DocumentId
---@field format "ass"|"srt"|"vtt"|"ttml"|"srv3"
---@field path string
---@field bytes integer
---@field linesWritten integer
---@field commentsSkipped integer
---@field emptySkipped integer
---@field lossCount integer
---@field losses string[]
---@field warnings string[]
---@field exists boolean
---@field written boolean
---@field staged boolean
---@field dryRun boolean

---The params of hss.convert.
---@class hikari.HssConvertParams
---@field document? hikari.DocumentId Open .ass Document to convert; defaults to the active Document when path is omitted.
---@field path? string Relative path to a confined .ass file inside folder; mutually exclusive with document.
---@field folder? string Granted folder handle for path; defaults to project.
---@field stripFx? boolean Drop lines whose effect is "fx" before converting (default false).
---@field karaokeBlocks? boolean Convert karaoke and template lines into canonical [karaoke] and [template] blocks (default true).
---@field extractStylesPath? string Optional relative .hss include path (e.g. "styles.hss") to split [style] blocks into a separate stylesHss payload.

---The result of hss.convert.
---@class hikari.HssConvertResult
---@field hss string Converted canonical .hss UTF-8 source.
---@field stylesHss? string Extracted styles .hss source when extractStylesPath was set.
---@field stylesInclude? string Relative include path inserted for stylesHss.
---@field addedFiles? { path: string, bytes: integer }[] Metadata for embedded attachments that would be written alongside the .hss file.
---@field notCarried { kind: string, detail: string }[] ASS elements that .hss conversion does not carry over.
---@field notes integer
---@field groups integer
---@field undrawnReadings integer
---@field strippedFxLines integer
---@field scripts string[]
---@field document? hikari.DocumentId
---@field path? string

---The params of document.reload.
---@class hikari.DocumentReloadParams
---@field document? hikari.DocumentId Defaults to the active Document.
---@field force? boolean Discard unsaved edits and pending AI review changes when reloading (default false; disallowed over external MCP).

---The result of document.reload.
---@class hikari.DocumentReloadResult
---@field document hikari.DocumentId
---@field reloaded boolean
---@field unchanged boolean
---@field revision hikari.Revision
---@field lines? integer
---@field path? string

---The window the user works in opened or closed a Project, or the user moved to a window with another one.
---@class hikari.ProjectChangedData
---@field project hikari.Project

---A Document's content changed: a commit, Undo or Redo.
---@class hikari.DocumentChangedData
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field step string The History step now current.

---The problems on a Document changed: a source set or cleared them, an edit or a deleted Line dropped some, a plugin stopped, or the open QC notes changed.
---@class hikari.ProblemsChangedData
---@field document hikari.DocumentId
---@field sources string[] The ids of the sources whose problems changed: qc or a plugin id.

---A started program wrote to stdout or stderr. Only its plugin hears it, in order and never merged.
---@class hikari.ProgramOutputData
---@field process hikari.ProgramProcess
---@field stream "stdout"|"stderr"
---@field data string
---@field encoding "utf8"|"base64"

---A started program ended. Only its plugin hears it.
---@class hikari.ProgramExitedData
---@field process hikari.ProgramProcess
---@field exitCode integer
---@field stopped boolean true when programs.stop or the plugin's end stopped it.

---A Document was written to a file: Save, Save as, Save all or Save translation. Nothing comes for a save that was cancelled or failed.
---@class hikari.DocumentSavedData
---@field document hikari.DocumentId
---@field path string The file it was written to, as documents.list gives paths.
---@field revision hikari.Revision The revision that was written.

---The selected or the active Line changed.
---@class hikari.SelectionChangedData
---@field document hikari.DocumentId
---@field revision hikari.Revision
---@field active hikari.LineId|hikari.Null
---@field selected hikari.LineId[]

---A Document opened or closed, or another became active.
---@class hikari.DocumentsChangedData
---@field documents hikari.DocumentId[]
---@field editingTarget hikari.DocumentId|hikari.Null

---A panel opened, closed, floated, docked or took the focus.
---@class hikari.PanelChangedData
---@field panel string
---@field title string
---@field open boolean
---@field floating boolean
---@field focused boolean

---A command was triggered, from a menu, a key, the API or anywhere else. It reports the trigger, not the outcome: a Save that opens a dialog or a question comes before anything is written, and even when it is then cancelled; document.saved reports the write.
---@class hikari.CommandRanData
---@field command string
---@field ok boolean False when it was refused or failed.

---An Automation macro run ended, from the menu, a key, Repeat last run or the API, with the answers its dialogs got, in the form automation.run_macro takes.
---@class hikari.MacroRanData
---@field document hikari.DocumentId
---@field file string The script's file name.
---@field macro string
---@field outcome "applied"|"refused"|"failed"|"cancelled"|"declined"|"stopped"|"lost"
---@field ok boolean True when it applied.
---@field dialogs hikari.DialogAnswer[]

---The status, the branches or the last commit of an open Git repository changed. Only plugins with vcs.read hear it.
---@class hikari.VcsChangedData
---@field repository string Its folder.

---The list of a repository's pull requests changed: one was opened, closed or merged, or its reviews or Checks changed. Only plugins with hosts hear it.
---@class hikari.HostsPullRequestsChangedData
---@field repository string Its folder.


hikari = {}

---The Hikari API number.
---@type integer
hikari.api_version = 1

---JSON `null`.
---@type hikari.Null
hikari.null = nil

---Marks a table as a JSON array, so `{}` goes as `[]`.
---@generic T: table
---@param t T
---@return T
function hikari.array(t) end

---A toast and a Log panel entry under the plugin's name.
---@param text string
---@param level? "info"|"warning"|"error"
function hikari.notify(text, level) end

hikari.plugin = {}
---@type string
hikari.plugin.id = ""
---@type string
hikari.plugin.version = ""

hikari.commands = {}
---Gives a command from `contributes.commands` its handler, once.
---@param id string
---@param fn fun(args: any): any
function hikari.commands.register(id, fn) end
---Runs a HikariSub command, as `commands.run` does.
---@param id string
---@return hikari.CommandsRunResult? result
---@return hikari.Error? error
function hikari.commands.run(id) end

hikari.settings = {}
---@param id string
---@return any
function hikari.settings.get(id) end
---Keeps a setting's value; one that doesn't fit the setting raises an error.
---@param id string
---@param value any
function hikari.settings.set(id, value) end

hikari.i18n = {}
---The UI language, such as `"pt_BR"` or `"en"`.
---@type string
hikari.i18n.locale = ""
---The text for `key` from the plugin's `i18n/` files; `%1` to `%9` take the arguments.
---@param key string
---@param ... any
---@return string
function hikari.i18n.t(key, ...) end

hikari.project = {}
---@return hikari.Project? project
---@return hikari.Error? error
function hikari.project.info() end

hikari.document = {}
---@return { document?: hikari.DocumentId, title?: string, path?: string|hikari.Null, format?: string, revision?: hikari.Revision, editingTarget?: boolean, reference?: boolean, dirty?: boolean, readOnly?: boolean }[]? documents
---@return hikari.Error? error
function hikari.document.list() end
---@param document? integer
---@return hikari.Snapshot? snapshot
---@return hikari.Error? error
function hikari.document.read(document) end
---Makes one change, applied as one undo step named "<plugin name>: <name>".
---@param name string
---@param fn fun(doc: hikari.Snapshot, change: hikari.Change)
---@param options? { document?: integer }
---@return { revision: integer, inserted: integer[], changed: boolean }? result
---@return hikari.Error? error
function hikari.document.edit(name, fn, options) end
---Every step `fn` commits becomes one undo step; returns `{steps}`, then what `fn` returned.
---@param name string
---@param fn fun(): ...
---@return { steps: integer }? group
---@return any ...
function hikari.document.group(name, fn) end

hikari.selection = {}
---@param document? integer
---@return hikari.SelectionGetResult? selection
---@return hikari.Error? error
function hikari.selection.get(document) end
---@param selected integer[]
---@param active? integer
---@param document? integer
---@return hikari.SelectionSetResult? result
---@return hikari.Error? error
function hikari.selection.set(selected, active, document) end

hikari.panels = {}
---Draws a panel from `contributes.panels` from a tree of widgets.
---@param panel string
---@param tree table
function hikari.panels.render(panel, tree) end
---@param panel string
function hikari.panels.show(panel) end
---@param panel string
---@param fn fun(event: hikari.UiEvent)
function hikari.panels.on(panel, fn) end
---Sends `data` to a QML panel's `api.received`; false when the panel isn't loaded.
---@param panel string
---@param data any
---@return boolean
function hikari.panels.post(panel, data) end

hikari.dialogs = {}
---@param dialog string
---@param spec { title: string, body: table, buttons: table[], width?: integer, height?: integer }
function hikari.dialogs.show(dialog, spec) end
---Opens a dialog and waits: the button pressed and the values, or nil when it was closed without one.
---@param dialog string
---@param spec { title: string, body: table, buttons: table[], width?: integer, height?: integer }
---@return string? button
---@return table<string, any>? values
function hikari.dialogs.ask(dialog, spec) end
---@param dialog string
function hikari.dialogs.close(dialog) end
---@param dialog string
---@param fn fun(event: hikari.UiEvent)
function hikari.dialogs.on(dialog, fn) end

hikari.quick_pick = {}
---Shows the list and waits: the picked ids, or nil and `"back"`, or nil, `"button"` and the button's id.
---@param spec hikari.QuickPickSpec
---@return string[]? items
---@return ("back"|"button")? why
---@return string? button
function hikari.quick_pick.ask(spec) end
---Shows the list and answers its id at once; its events reach `hikari.quick_pick.on`.
---@param spec? hikari.QuickPickSpec
---@return string pick
function hikari.quick_pick.open(spec) end
---@param pick string
---@param fields hikari.QuickPickSpec
function hikari.quick_pick.update(pick, fields) end
---@param pick string
function hikari.quick_pick.close(pick) end
---@param pick string
---@param fn fun(event: hikari.QuickPickEvent)
function hikari.quick_pick.on(pick, fn) end

hikari.input_box = {}
---Shows the box and waits: the text, or nil (and `"back"` after Back).
---@param spec? hikari.InputBoxSpec
---@return string? value
---@return "back"? why
function hikari.input_box.ask(spec) end
---Shows the box and answers its id at once; its events reach `hikari.input_box.on`.
---@param spec? hikari.InputBoxSpec
---@return string box
function hikari.input_box.open(spec) end
---@param box string
---@param fields hikari.InputBoxSpec
function hikari.input_box.update(box, fields) end
---@param box string
function hikari.input_box.close(box) end
---@param box string
---@param fn fun(event: hikari.InputBoxEvent)
function hikari.input_box.on(box, fn) end

hikari.files = {}
---@param place string `"data"`, `"cache"`, `"project"` or a folder id
---@param path string
---@return hikari.File? file
---@return hikari.Error? error
function hikari.files.open(place, path) end
---@param place string
---@param path string
---@return { name: string, folder: boolean }[]? entries
---@return hikari.Error? error
function hikari.files.entries(place, path) end
---@param options? { title?: string, save?: boolean, name?: string, filters?: { name: string, patterns: string[] }[] }
---@return hikari.File? file
---@return hikari.Error? error
function hikari.files.pick(options) end
---Asks the user for the folder the first time; whether the plugin has it.
---@param id string
---@return boolean? granted
---@return hikari.Error? error
function hikari.files.folder(id) end
---@return hikari.GrantedFile[]? files
---@return hikari.Error? error
function hikari.files.list() end
---@param file string
---@param encoding? "text"|"base64"
---@return string? data
---@return hikari.Error? error
function hikari.files.read(file, encoding) end
---@param file string
---@param data string
---@param encoding? "text"|"base64"
---@return true? written
---@return hikari.Error? error
function hikari.files.write(file, data, encoding) end

hikari.net = {}
---An HTTPS request HikariSub makes to a host from the manifest.
---@param request string|{ url: string, method?: "GET"|"HEAD"|"POST"|"PUT"|"PATCH"|"DELETE", headers?: table<string, string>, body?: string, encoding?: "text"|"base64" }
---@return { status: integer, headers: table<string, string>, body: string }? response
---@return hikari.Error? error
function hikari.net.fetch(request) end

hikari.job = {}
---@param options { title: string }
---@return true? begun
---@return hikari.Error? error
function hikari.job.begin(options) end
---@param fraction number? nil for a bar without a fraction
---@param text? string
---@return true? shown
---@return hikari.Error? error
function hikari.job.progress(fraction, text) end
---@return boolean
function hikari.job.cancelled() end

hikari.timer = {}
---@param ms integer
---@param fn fun()
---@return integer? id
---@return hikari.Error? error
function hikari.timer.after(ms, fn) end
---@param ms integer
---@param fn fun()
---@return integer? id
---@return hikari.Error? error
function hikari.timer.every(ms, fn) end
---@param id integer
---@return true? cancelled
---@return hikari.Error? error
function hikari.timer.cancel(id) end

hikari.marks = {}
---@param marks { line: integer, colour: "accent"|"warning"|"danger"|"success"|"muted", tooltip?: string }[]
---@param document? integer
---@return hikari.MarksSetResult? result
---@return hikari.Error? error
function hikari.marks.set(marks, document) end
---@param lines? integer[]
---@param document? integer
---@return hikari.MarksClearResult? result
---@return hikari.Error? error
function hikari.marks.clear(lines, document) end
---@param document? integer
---@return { line: hikari.LineId, colour: hikari.MarkColour, tooltip: string }[]? marks
---@return hikari.Error? error
function hikari.marks.list(document) end

hikari.vcs = {}
---@param options? hikari.VcsRefsParams
---@return hikari.VcsRefsResult? refs
---@return hikari.Error? error
function hikari.vcs.refs(options) end
---@param ref string
---@param document? integer
---@return string? text
---@return hikari.VcsShowResult|hikari.Error shown
function hikari.vcs.show(ref, document) end

hikari.programs = {}
---Runs a program the manifest declares and waits for it to end.
---@param program string
---@param options? { args?: string[], files?: (hikari.File|string)[], stdin?: string, encoding?: "text"|"base64", timeout?: integer }
---@return hikari.ProgramsRunResult? result
---@return hikari.Error? error
function hikari.programs.run(program, options) end
---Starts a program the manifest declares: its process.
---@param program string
---@param options? { args?: string[], files?: (hikari.File|string)[], encoding?: "text"|"base64" }
---@return string? process
---@return hikari.Error? error
function hikari.programs.start(program, options) end
---@param process string
---@param data? string
---@param close? boolean
---@return true? sent
---@return hikari.Error? error
function hikari.programs.send(process, data, close) end
---@param process string
---@return true? stopped
---@return hikari.Error? error
function hikari.programs.stop(process) end

hikari.formats = {}
---Writes a format from `contributes.formats`: the file as text, or as base64 with `"base64"` second.
---@param id string
---@param fn fun(doc: hikari.Snapshot, options: { frameRate?: number, video?: string, path?: string }): string, "base64"?
function hikari.formats.exporter(id, fn) end
---Reads a format from `contributes.formats`: Lines as `insert_line` fields, Styles as `set_style` fields, Script Info by key.
---@param id string
---@param fn fun(data: string, name: string): { lines: table[], styles?: table[], info?: table<string, string> }
function hikari.formats.importer(id, fn) end

---@class hikari.ProviderRequest
---@field document integer
---@field line integer
---@field field string
---@field text string
---@field offset integer UTF-16 offset of the caret in `text`.
---@field trigger? string The trigger character typed; nil for Ctrl+Space and hovers.

---@class hikari.CompletionItem
---@field label string
---@field insert? string Defaults to `label`.
---@field detail? string
---@field from? integer Defaults to the request's `offset`.
---@field to? integer
---@field snippet? boolean `insert` has tab stops such as `${1:200}`.

---@class hikari.Hover
---@field text string
---@field from? integer
---@field to? integer

hikari.providers = {}
---Answers completions for `contributes.providers.completion`, at most 200 items within 1 second.
---@param fn fun(request: hikari.ProviderRequest): hikari.CompletionItem[]?
function hikari.providers.completion(fn) end
---Answers hovers for `contributes.providers.hover` within 1 second.
---@param fn fun(request: hikari.ProviderRequest): hikari.Hover?
function hikari.providers.hover(fn) end

hikari.problems = {}
---@param problems hikari.Problem[]
---@param options { revision: integer, set?: string, document?: integer }
---@return hikari.ProblemsSetResult? result
---@return hikari.Error? error
function hikari.problems.set(problems, options) end
---@param options? { document?: integer, set?: string }
---@return integer? cleared
---@return hikari.Error? error
function hikari.problems.clear(options) end
---@param options? hikari.ProblemsListParams
---@return hikari.Problem[]? problems
---@return hikari.Error? error
function hikari.problems.list(options) end
---@param problem string
---@param fix integer
---@param document? integer
---@return hikari.ProblemsFixResult? result
---@return hikari.Error? error
function hikari.problems.fix(problem, fix, document) end

hikari.status = {}
---Changes one of the plugin's `contributes.statusItems`.
---@param item string
---@param fields? { text?: string, icon?: string, tooltip?: string, tone?: "normal"|"warning"|"danger", visible?: boolean }
---@return hikari.StatusItemsSetResult? result
---@return hikari.Error? error
function hikari.status.set(item, fields) end

hikari.presence = {}
---The plugin's text for `{plugin}` in the user's Discord status; nil or empty clears it.
---@param text? string
---@return hikari.PresenceSetTextResult? result
---@return hikari.Error? error
function hikari.presence.set_text(text) end

---Calls a Hikari API operation as the plugin: the result, or nil and the error.
---@overload fun(operation: "documents.list", params?: hikari.DocumentsListParams): hikari.DocumentsListResult?, hikari.Error?
---@overload fun(operation: "documents.get", params?: hikari.DocumentsGetParams): hikari.DocumentsGetResult?, hikari.Error?
---@overload fun(operation: "lines.list", params?: hikari.LinesListParams): hikari.LinesListResult?, hikari.Error?
---@overload fun(operation: "lines.get", params: hikari.LinesGetParams): hikari.LinesGetResult?, hikari.Error?
---@overload fun(operation: "lines.find", params?: hikari.LinesFindParams): hikari.LinesFindResult?, hikari.Error?
---@overload fun(operation: "styles.list", params?: hikari.StylesListParams): hikari.StylesListResult?, hikari.Error?
---@overload fun(operation: "info.list", params?: hikari.InfoListParams): hikari.InfoListResult?, hikari.Error?
---@overload fun(operation: "selection.get", params?: hikari.SelectionGetParams): hikari.SelectionGetResult?, hikari.Error?
---@overload fun(operation: "api.version", params?: hikari.ApiVersionParams): hikari.ApiVersionResult?, hikari.Error?
---@overload fun(operation: "commands.list", params?: hikari.CommandsListParams): hikari.CommandsListResult?, hikari.Error?
---@overload fun(operation: "panels.list", params?: hikari.PanelsListParams): hikari.PanelsListResult?, hikari.Error?
---@overload fun(operation: "settings.list", params?: hikari.SettingsListParams): hikari.SettingsListResult?, hikari.Error?
---@overload fun(operation: "settings.get", params: hikari.SettingsGetParams): hikari.SettingsGetResult?, hikari.Error?
---@overload fun(operation: "commands.run", params: hikari.CommandsRunParams): hikari.CommandsRunResult?, hikari.Error?
---@overload fun(operation: "panels.open", params: hikari.PanelsOpenParams): hikari.PanelsOpenResult?, hikari.Error?
---@overload fun(operation: "panels.close", params: hikari.PanelsCloseParams): hikari.PanelsCloseResult?, hikari.Error?
---@overload fun(operation: "panels.focus", params: hikari.PanelsFocusParams): hikari.PanelsFocusResult?, hikari.Error?
---@overload fun(operation: "settings.open", params?: hikari.SettingsOpenParams): hikari.SettingsOpenResult?, hikari.Error?
---@overload fun(operation: "settings.set", params: hikari.SettingsSetParams): hikari.SettingsSetResult?, hikari.Error?
---@overload fun(operation: "document.apply", params: hikari.DocumentApplyParams): hikari.DocumentApplyResult?, hikari.Error?
---@overload fun(operation: "selection.set", params: hikari.SelectionSetParams): hikari.SelectionSetResult?, hikari.Error?
---@overload fun(operation: "document.group_begin", params: hikari.DocumentGroupBeginParams): hikari.DocumentGroupBeginResult?, hikari.Error?
---@overload fun(operation: "document.group_end", params?: hikari.DocumentGroupEndParams): hikari.DocumentGroupEndResult?, hikari.Error?
---@overload fun(operation: "video.info", params?: hikari.VideoInfoParams): hikari.VideoInfoResult?, hikari.Error?
---@overload fun(operation: "video.frame_at_time", params: hikari.VideoFrameAtTimeParams): hikari.VideoFrameAtTimeResult?, hikari.Error?
---@overload fun(operation: "video.time_of_frame", params: hikari.VideoTimeOfFrameParams): hikari.VideoTimeOfFrameResult?, hikari.Error?
---@overload fun(operation: "video.frame", params?: hikari.VideoFrameParams): hikari.VideoFrameResult?, hikari.Error?
---@overload fun(operation: "video.ink_bounds", params?: hikari.VideoInkBoundsParams): hikari.VideoInkBoundsResult?, hikari.Error?
---@overload fun(operation: "video.colours", params: hikari.VideoColoursParams): hikari.VideoColoursResult?, hikari.Error?
---@overload fun(operation: "video.keyframes", params?: hikari.VideoKeyframesParams): hikari.VideoKeyframesResult?, hikari.Error?
---@overload fun(operation: "video.frames", params: hikari.VideoFramesParams): hikari.VideoFramesResult?, hikari.Error?
---@overload fun(operation: "video.set_keyframes", params: hikari.VideoSetKeyframesParams): hikari.VideoSetKeyframesResult?, hikari.Error?
---@overload fun(operation: "audio.info", params?: hikari.AudioInfoParams): hikari.AudioInfoResult?, hikari.Error?
---@overload fun(operation: "audio.peaks", params?: hikari.AudioPeaksParams): hikari.AudioPeaksResult?, hikari.Error?
---@overload fun(operation: "files.list", params?: hikari.FilesListParams): hikari.FilesListResult?, hikari.Error?
---@overload fun(operation: "files.read", params?: hikari.FilesReadParams): hikari.FilesReadResult?, hikari.Error?
---@overload fun(operation: "files.write", params: hikari.FilesWriteParams): hikari.FilesWriteResult?, hikari.Error?
---@overload fun(operation: "skills.list", params?: hikari.SkillsListParams): hikari.SkillsListResult?, hikari.Error?
---@overload fun(operation: "skills.read", params: hikari.SkillsReadParams): hikari.SkillsReadResult?, hikari.Error?
---@overload fun(operation: "automation.macros", params?: hikari.AutomationMacrosParams): hikari.AutomationMacrosResult?, hikari.Error?
---@overload fun(operation: "automation.run_macro", params: hikari.AutomationRunMacroParams): hikari.AutomationRunMacroResult?, hikari.Error?
---@overload fun(operation: "automation.run", params: hikari.AutomationRunParams): hikari.AutomationRunResult?, hikari.Error?
---@overload fun(operation: "translation.project", params?: hikari.TranslationProjectParams): hikari.TranslationProjectResult?, hikari.Error?
---@overload fun(operation: "translation.project_write", params: hikari.TranslationProjectWriteParams): hikari.TranslationProjectWriteResult?, hikari.Error?
---@overload fun(operation: "nodes.catalogue", params?: hikari.NodesCatalogueParams): hikari.NodesCatalogueResult?, hikari.Error?
---@overload fun(operation: "nodes.validate", params: hikari.NodesValidateParams): hikari.NodesValidateResult?, hikari.Error?
---@overload fun(operation: "effects.graphs", params?: hikari.EffectsGraphsParams): hikari.EffectsGraphsResult?, hikari.Error?
---@overload fun(operation: "effects.graph", params: hikari.EffectsGraphParams): hikari.EffectsGraphResult?, hikari.Error?
---@overload fun(operation: "effects.edit", params: hikari.EffectsEditParams): hikari.EffectsEditResult?, hikari.Error?
---@overload fun(operation: "effects.preview", params?: hikari.EffectsPreviewParams): hikari.EffectsPreviewResult?, hikari.Error?
---@overload fun(operation: "effects.save", params: hikari.EffectsSaveParams): hikari.EffectsSaveResult?, hikari.Error?
---@overload fun(operation: "effects.apply", params: hikari.EffectsApplyParams): hikari.EffectsApplyResult?, hikari.Error?
---@overload fun(operation: "plugins.list", params?: hikari.PluginsListParams): hikari.PluginsListResult?, hikari.Error?
---@overload fun(operation: "plugins.manifest", params: hikari.PluginsManifestParams): hikari.PluginsManifestResult?, hikari.Error?
---@overload fun(operation: "plugins.scaffold", params: hikari.PluginsScaffoldParams): hikari.PluginsScaffoldResult?, hikari.Error?
---@overload fun(operation: "plugins.review", params?: hikari.PluginsReviewParams): hikari.PluginsReviewResult?, hikari.Error?
---@overload fun(operation: "plugins.install", params?: hikari.PluginsInstallParams): hikari.PluginsInstallResult?, hikari.Error?
---@overload fun(operation: "plugins.run", params: hikari.PluginsRunParams): hikari.PluginsRunResult?, hikari.Error?
---@overload fun(operation: "status_items.set", params: hikari.StatusItemsSetParams): hikari.StatusItemsSetResult?, hikari.Error?
---@overload fun(operation: "formats.list", params?: hikari.FormatsListParams): hikari.FormatsListResult?, hikari.Error?
---@overload fun(operation: "typeset.perspective", params: hikari.TypesetPerspectiveParams): hikari.TypesetPerspectiveResult?, hikari.Error?
---@overload fun(operation: "typeset.clip", params: hikari.TypesetClipParams): hikari.TypesetClipResult?, hikari.Error?
---@overload fun(operation: "typeset.drawing", params: hikari.TypesetDrawingParams): hikari.TypesetDrawingResult?, hikari.Error?
---@overload fun(operation: "typeset.shift", params: hikari.TypesetShiftParams): hikari.TypesetShiftResult?, hikari.Error?
---@overload fun(operation: "typeset.hydra", params: hikari.TypesetHydraParams): hikari.TypesetHydraResult?, hikari.Error?
---@overload fun(operation: "typeset.check", params: hikari.TypesetCheckParams): hikari.TypesetCheckResult?, hikari.Error?
---@overload fun(operation: "typeset.apply", params: hikari.TypesetApplyParams): hikari.TypesetApplyResult?, hikari.Error?
---@overload fun(operation: "project.info", params?: hikari.ProjectInfoParams): hikari.ProjectInfoResult?, hikari.Error?
---@overload fun(operation: "vcs.refs", params?: hikari.VcsRefsParams): hikari.VcsRefsResult?, hikari.Error?
---@overload fun(operation: "vcs.show", params: hikari.VcsShowParams): hikari.VcsShowResult?, hikari.Error?
---@overload fun(operation: "presence.set_text", params: hikari.PresenceSetTextParams): hikari.PresenceSetTextResult?, hikari.Error?
---@overload fun(operation: "karaoke.syllables", params: hikari.KaraokeSyllablesParams): hikari.KaraokeSyllablesResult?, hikari.Error?
---@overload fun(operation: "karaoke.split", params: hikari.KaraokeSplitParams): hikari.KaraokeSplitResult?, hikari.Error?
---@overload fun(operation: "karaoke.time", params: hikari.KaraokeTimeParams): hikari.KaraokeTimeResult?, hikari.Error?
---@overload fun(operation: "karaoke.onsets", params: hikari.KaraokeOnsetsParams): hikari.KaraokeOnsetsResult?, hikari.Error?
---@overload fun(operation: "karaoke.snap", params: hikari.KaraokeSnapParams): hikari.KaraokeSnapResult?, hikari.Error?
---@overload fun(operation: "karaoke.kanji", params: hikari.KaraokeKanjiParams): hikari.KaraokeKanjiResult?, hikari.Error?
---@overload fun(operation: "karaoke.furigana", params: hikari.KaraokeFuriganaParams): hikari.KaraokeFuriganaResult?, hikari.Error?
---@overload fun(operation: "karaoke.check", params?: hikari.KaraokeCheckParams): hikari.KaraokeCheckResult?, hikari.Error?
---@overload fun(operation: "karaoke.template_preview", params: hikari.KaraokeTemplatePreviewParams): hikari.KaraokeTemplatePreviewResult?, hikari.Error?
---@overload fun(operation: "karaoke.apply_template", params: hikari.KaraokeApplyTemplateParams): hikari.KaraokeApplyTemplateResult?, hikari.Error?
---@overload fun(operation: "karaoke.align", params: hikari.KaraokeAlignParams): hikari.KaraokeAlignResult?, hikari.Error?
---@overload fun(operation: "marks.set", params: hikari.MarksSetParams): hikari.MarksSetResult?, hikari.Error?
---@overload fun(operation: "marks.clear", params?: hikari.MarksClearParams): hikari.MarksClearResult?, hikari.Error?
---@overload fun(operation: "marks.list", params?: hikari.MarksListParams): hikari.MarksListResult?, hikari.Error?
---@overload fun(operation: "problems.list", params?: hikari.ProblemsListParams): hikari.ProblemsListResult?, hikari.Error?
---@overload fun(operation: "problems.set", params: hikari.ProblemsSetParams): hikari.ProblemsSetResult?, hikari.Error?
---@overload fun(operation: "problems.clear", params?: hikari.ProblemsClearParams): hikari.ProblemsClearResult?, hikari.Error?
---@overload fun(operation: "problems.fix", params: hikari.ProblemsFixParams): hikari.ProblemsFixResult?, hikari.Error?
---@overload fun(operation: "programs.run", params: hikari.ProgramsRunParams): hikari.ProgramsRunResult?, hikari.Error?
---@overload fun(operation: "programs.start", params: hikari.ProgramsStartParams): hikari.ProgramsStartResult?, hikari.Error?
---@overload fun(operation: "programs.send", params: hikari.ProgramsSendParams): hikari.ProgramsSendResult?, hikari.Error?
---@overload fun(operation: "programs.stop", params: hikari.ProgramsStopParams): hikari.ProgramsStopResult?, hikari.Error?
---@overload fun(operation: "vcs.status", params?: hikari.VcsStatusParams): hikari.VcsStatusResult?, hikari.Error?
---@overload fun(operation: "vcs.diff", params?: hikari.VcsDiffParams): hikari.VcsDiffResult?, hikari.Error?
---@overload fun(operation: "vcs.log", params?: hikari.VcsLogParams): hikari.VcsLogResult?, hikari.Error?
---@overload fun(operation: "vcs.line_history", params: hikari.VcsLineHistoryParams): hikari.VcsLineHistoryResult?, hikari.Error?
---@overload fun(operation: "vcs.stage", params: hikari.VcsStageParams): hikari.VcsStageResult?, hikari.Error?
---@overload fun(operation: "vcs.unstage", params: hikari.VcsUnstageParams): hikari.VcsUnstageResult?, hikari.Error?
---@overload fun(operation: "vcs.discard", params: hikari.VcsDiscardParams): hikari.VcsDiscardResult?, hikari.Error?
---@overload fun(operation: "vcs.commit", params: hikari.VcsCommitParams): hikari.VcsCommitResult?, hikari.Error?
---@overload fun(operation: "vcs.branch_create", params: hikari.VcsBranchCreateParams): hikari.VcsBranchCreateResult?, hikari.Error?
---@overload fun(operation: "vcs.switch", params: hikari.VcsSwitchParams): hikari.VcsSwitchResult?, hikari.Error?
---@overload fun(operation: "vcs.stash_push", params?: hikari.VcsStashPushParams): hikari.VcsStashPushResult?, hikari.Error?
---@overload fun(operation: "vcs.stash_apply", params: hikari.VcsStashApplyParams): hikari.VcsStashApplyResult?, hikari.Error?
---@overload fun(operation: "vcs.fetch", params?: hikari.VcsFetchParams): hikari.VcsFetchResult?, hikari.Error?
---@overload fun(operation: "vcs.pull", params?: hikari.VcsPullParams): hikari.VcsPullResult?, hikari.Error?
---@overload fun(operation: "vcs.push", params?: hikari.VcsPushParams): hikari.VcsPushResult?, hikari.Error?
---@overload fun(operation: "hosts.pull_requests", params?: hikari.HostsPullRequestsParams): hikari.HostsPullRequestsResult?, hikari.Error?
---@overload fun(operation: "hosts.pull_request", params: hikari.HostsPullRequestParams): hikari.HostsPullRequestResult?, hikari.Error?
---@overload fun(operation: "hosts.pull_request_create", params: hikari.HostsPullRequestCreateParams): hikari.HostsPullRequestCreateResult?, hikari.Error?
---@overload fun(operation: "vcs.repositories", params?: hikari.VcsRepositoriesParams): hikari.VcsRepositoriesResult?, hikari.Error?
---@overload fun(operation: "vcs.stashes", params?: hikari.VcsStashesParams): hikari.VcsStashesResult?, hikari.Error?
---@overload fun(operation: "vcs.remotes", params?: hikari.VcsRemotesParams): hikari.VcsRemotesResult?, hikari.Error?
---@overload fun(operation: "vcs.branch_delete", params: hikari.VcsBranchDeleteParams): hikari.VcsBranchDeleteResult?, hikari.Error?
---@overload fun(operation: "vcs.stash_drop", params: hikari.VcsStashDropParams): hikari.VcsStashDropResult?, hikari.Error?
---@overload fun(operation: "vcs.init", params?: hikari.VcsInitParams): hikari.VcsInitResult?, hikari.Error?
---@overload fun(operation: "vcs.clone", params: hikari.VcsCloneParams): hikari.VcsCloneResult?, hikari.Error?
---@overload fun(operation: "vcs.merge_resolve", params: hikari.VcsMergeResolveParams): hikari.VcsMergeResolveResult?, hikari.Error?
---@overload fun(operation: "hosts.instances", params?: hikari.HostsInstancesParams): hikari.HostsInstancesResult?, hikari.Error?
---@overload fun(operation: "hosts.comment", params: hikari.HostsCommentParams): hikari.HostsCommentResult?, hikari.Error?
---@overload fun(operation: "hosts.review_submit", params: hikari.HostsReviewSubmitParams): hikari.HostsReviewSubmitResult?, hikari.Error?
---@overload fun(operation: "hosts.thread_resolve", params: hikari.HostsThreadResolveParams): hikari.HostsThreadResolveResult?, hikari.Error?
---@overload fun(operation: "hosts.merge", params: hikari.HostsMergeParams): hikari.HostsMergeResult?, hikari.Error?
---@overload fun(operation: "hosts.checks", params?: hikari.HostsChecksParams): hikari.HostsChecksResult?, hikari.Error?
---@overload fun(operation: "hosts.checks_rerun", params?: hikari.HostsChecksRerunParams): hikari.HostsChecksRerunResult?, hikari.Error?
---@overload fun(operation: "blocks.list", params?: hikari.BlocksListParams): hikari.BlocksListResult?, hikari.Error?
---@overload fun(operation: "generated.bake", params?: hikari.GeneratedBakeParams): hikari.GeneratedBakeResult?, hikari.Error?
---@overload fun(operation: "generated.remove", params: hikari.GeneratedRemoveParams): hikari.GeneratedRemoveResult?, hikari.Error?
---@overload fun(operation: "generated.reroll", params?: hikari.GeneratedRerollParams): hikari.GeneratedRerollResult?, hikari.Error?
---@overload fun(operation: "generated.update_rules", params?: hikari.GeneratedUpdateRulesParams): hikari.GeneratedUpdateRulesResult?, hikari.Error?
---@overload fun(operation: "fonts.list", params?: hikari.FontsListParams): hikari.FontsListResult?, hikari.Error?
---@overload fun(operation: "fonts.audit", params?: hikari.FontsAuditParams): hikari.FontsAuditResult?, hikari.Error?
---@overload fun(operation: "fonts.check_coverage", params: hikari.FontsCheckCoverageParams): hikari.FontsCheckCoverageResult?, hikari.Error?
---@overload fun(operation: "fonts.search", params?: hikari.FontsSearchParams): hikari.FontsSearchResult?, hikari.Error?
---@overload fun(operation: "fonts.collect", params?: hikari.FontsCollectParams): hikari.FontsCollectResult?, hikari.Error?
---@overload fun(operation: "fonts.attach", params?: hikari.FontsAttachParams): hikari.FontsAttachResult?, hikari.Error?
---@overload fun(operation: "hss.inspect", params?: hikari.HssInspectParams): hikari.HssInspectResult?, hikari.Error?
---@overload fun(operation: "media.active", params?: hikari.MediaActiveParams): hikari.MediaActiveResult?, hikari.Error?
---@overload fun(operation: "hss.check", params?: hikari.HssCheckParams): hikari.HssCheckResult?, hikari.Error?
---@overload fun(operation: "hss.patch", params: hikari.HssPatchParams): hikari.HssPatchResult?, hikari.Error?
---@overload fun(operation: "media.inspect", params?: hikari.MediaInspectParams): hikari.MediaInspectResult?, hikari.Error?
---@overload fun(operation: "media.extract_audio", params: hikari.MediaExtractAudioParams): hikari.MediaExtractAudioResult?, hikari.Error?
---@overload fun(operation: "mux.plan", params?: hikari.MuxPlanParams): hikari.MuxPlanResult?, hikari.Error?
---@overload fun(operation: "mux.cut", params: hikari.MuxCutParams): hikari.MuxCutResult?, hikari.Error?
---@overload fun(operation: "mux.run", params: hikari.MuxRunParams): hikari.MuxRunResult?, hikari.Error?
---@overload fun(operation: "media.burn_clip", params: hikari.MediaBurnClipParams): hikari.MediaBurnClipResult?, hikari.Error?
---@overload fun(operation: "clips.list", params?: hikari.ClipsListParams): hikari.ClipsListResult?, hikari.Error?
---@overload fun(operation: "clips.read", params: hikari.ClipsReadParams): hikari.ClipsReadResult?, hikari.Error?
---@overload fun(operation: "audio.silence_segments", params?: hikari.AudioSilenceSegmentsParams): hikari.AudioSilenceSegmentsResult?, hikari.Error?
---@overload fun(operation: "timing.snap_to_keyframes", params?: hikari.TimingSnapToKeyframesParams): hikari.TimingSnapToKeyframesResult?, hikari.Error?
---@overload fun(operation: "timing.fix_overlaps", params?: hikari.TimingFixOverlapsParams): hikari.TimingFixOverlapsResult?, hikari.Error?
---@overload fun(operation: "timing.apply_lead", params?: hikari.TimingApplyLeadParams): hikari.TimingApplyLeadResult?, hikari.Error?
---@overload fun(operation: "align.run", params?: hikari.AlignRunParams): hikari.AlignRunResult?, hikari.Error?
---@overload fun(operation: "qc.audit", params?: hikari.QcAuditParams): hikari.QcAuditResult?, hikari.Error?
---@overload fun(operation: "spelling.check", params?: hikari.SpellingCheckParams): hikari.SpellingCheckResult?, hikari.Error?
---@overload fun(operation: "grammar.check", params?: hikari.GrammarCheckParams): hikari.GrammarCheckResult?, hikari.Error?
---@overload fun(operation: "japanese.tokenize", params?: hikari.JapaneseTokenizeParams): hikari.JapaneseTokenizeResult?, hikari.Error?
---@overload fun(operation: "document.compare", params?: hikari.DocumentCompareParams): hikari.DocumentCompareResult?, hikari.Error?
---@overload fun(operation: "visual.sample_frame_color", params?: hikari.VisualSampleFrameColorParams): hikari.VisualSampleFrameColorResult?, hikari.Error?
---@overload fun(operation: "visual.measure_text_bbox", params?: hikari.VisualMeasureTextBboxParams): hikari.VisualMeasureTextBboxResult?, hikari.Error?
---@overload fun(operation: "visual.solve_perspective", params: hikari.VisualSolvePerspectiveParams): hikari.VisualSolvePerspectiveResult?, hikari.Error?
---@overload fun(operation: "motion.inspect", params?: hikari.MotionInspectParams): hikari.MotionInspectResult?, hikari.Error?
---@overload fun(operation: "motion.apply_tracking", params: hikari.MotionApplyTrackingParams): hikari.MotionApplyTrackingResult?, hikari.Error?
---@overload fun(operation: "node.trace_image", params?: hikari.NodeTraceImageParams): hikari.NodeTraceImageResult?, hikari.Error?
---@overload fun(operation: "project.status", params?: hikari.ProjectStatusParams): hikari.ProjectStatusResult?, hikari.Error?
---@overload fun(operation: "project.list_files", params?: hikari.ProjectListFilesParams): hikari.ProjectListFilesResult?, hikari.Error?
---@overload fun(operation: "project.open_document", params?: hikari.ProjectOpenDocumentParams): hikari.ProjectOpenDocumentResult?, hikari.Error?
---@overload fun(operation: "document.resample", params: hikari.DocumentResampleParams): hikari.DocumentResampleResult?, hikari.Error?
---@overload fun(operation: "document.export", params: hikari.DocumentExportParams): hikari.DocumentExportResult?, hikari.Error?
---@overload fun(operation: "hss.convert", params?: hikari.HssConvertParams): hikari.HssConvertResult?, hikari.Error?
---@overload fun(operation: "document.reload", params?: hikari.DocumentReloadParams): hikari.DocumentReloadResult?, hikari.Error?
---@param operation string
---@param params? table
---@return any result
---@return hikari.Error? error
function hikari.call(operation, params) end

hikari.events = {}
---Calls `fn(data)` for each Hikari API event of that name.
---@overload fun(name: "project.changed", fn: fun(data: hikari.ProjectChangedData))
---@overload fun(name: "document.changed", fn: fun(data: hikari.DocumentChangedData))
---@overload fun(name: "problems.changed", fn: fun(data: hikari.ProblemsChangedData))
---@overload fun(name: "program.output", fn: fun(data: hikari.ProgramOutputData))
---@overload fun(name: "program.exited", fn: fun(data: hikari.ProgramExitedData))
---@overload fun(name: "document.saved", fn: fun(data: hikari.DocumentSavedData))
---@overload fun(name: "selection.changed", fn: fun(data: hikari.SelectionChangedData))
---@overload fun(name: "documents.changed", fn: fun(data: hikari.DocumentsChangedData))
---@overload fun(name: "panel.changed", fn: fun(data: hikari.PanelChangedData))
---@overload fun(name: "command.ran", fn: fun(data: hikari.CommandRanData))
---@overload fun(name: "macro.ran", fn: fun(data: hikari.MacroRanData))
---@overload fun(name: "vcs.changed", fn: fun(data: hikari.VcsChangedData))
---@overload fun(name: "hosts.pull_requests_changed", fn: fun(data: hikari.HostsPullRequestsChangedData))
---@param name string
---@param fn fun(data: any)
function hikari.events.on(name, fn) end
