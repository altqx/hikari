# text_sm / text_xs sweep map (W15, #2340)

Run once after the #2340 integration lands: replace each call with `.type_role(TypeRole::X, cx)` (`hikari_theme::UiFontStyled`).
`TypeRole` scales from `program.fontSize` with the qt-final rule the QML used: `TypeRoles.sized` (`RoleScale::Reference`, body 13, floor 8 pt), `Math.round(pixelSize * f)` (`RoleScale::PixelFactor`; `NOTE` = 0.85, `NOTE_BOLD` for `MenuHeading`) or `Math.max(min, pixelSize - n)` (`TypeRole::pixels_less`). Text in `font.family: "monospace"` uses `.mono_font(cx)`.
Today `.text_xs()` = 12 px and `.text_sm()` = 14 px fixed; qt-final body is 13 px at the default 10 pt (Qt rounds 13.33 px to a whole pixel).

Rule: a surface whose qt-final QML sets no font size draws at body (BODY). Rows marked *check* are inferred from context and need a look during the sweep.

| Call site | Now | TypeRole | qt-final source | Context |
|---|---|---|---|---|
| `src/ai-ui/src/search_suggestions.rs:159` | 12px | px(14) literal (Qt pins 14 px, not a role) | SearchSuggestions.qml:pixelSize 14 | `` |
| `src/audio-panel/src/view.rs:1581` | 12px | BODY | AudioTapBar.qml (no override: body 13) | `child(summary` |
| `src/dock/src/sidebars.rs:654` | 12px | BODY | SideBar.qml (no override: body 13) | `` |
| `src/dock/src/sidebars.rs:734` | 12px | BODY | SideBar.qml (no override: body 13) | `child(labels.empty_sidebar.clone(` |
| `src/dock/src/floating.rs:220` | 14px | SMALL | DockFloatingWindow.qml, DockTitleBar.qml (TypeRoles.sized 12 for title) | `child(div(` |
| `src/editor/src/colour_popover.rs:1279` | 12px | BODY | ColourPopover.qml (no override: body 13) | `child( div(` |
| `src/editor/src/colour_popover.rs:1338` | 12px | BODY | ColourPopover.qml (no override: body 13) | `child( div(` |
| `src/editor/src/colour_popover.rs:1421` | 12px | BODY | ColourPopover.qml (no override: body 13) | `child(SharedString::from(self.ass_text.clone(` |
| `src/editor/src/panel.rs:3493` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(layer_val` |
| `src/editor/src/panel.rs:3508` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(start_val` |
| `src/editor/src/panel.rs:3524` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(end_val` |
| `src/editor/src/panel.rs:3539` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(duration_val` |
| `src/editor/src/panel.rs:3553` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(style_val` |
| `src/editor/src/panel.rs:3580` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(actor_val` |
| `src/editor/src/panel.rs:3591` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(margin_l_val` |
| `src/editor/src/panel.rs:3602` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(margin_r_val` |
| `src/editor/src/panel.rs:3613` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(margin_v_val` |
| `src/editor/src/panel.rs:3624` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(effect_val` |
| `src/editor/src/panel.rs:3635` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(alignment_val` |
| `src/editor/src/panel.rs:3646` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(chars_text` |
| `src/editor/src/panel.rs:3657` | 12px | BODY | LineEditorStrip.qml, LineEditor in Main.qml (no override: body 13) | `child(cps_text` |
| `src/editor/src/tag_buttons.rs:517` | 14px | BODY | TagButton.qml, TagButtonEditor.qml (no override: body 13) | `child(div(` |
| `src/editor/src/tag_buttons.rs:518` | 12px | BODY | TagButton.qml, TagButtonEditor.qml (no override: body 13) | `child(div(` |
| `src/editor/src/tag_buttons.rs:519` | 12px | BODY | TagButton.qml, TagButtonEditor.qml (no override: body 13) | `child(div(` |
| `src/editor/src/tag_buttons.rs:534` | 12px | BODY | TagButton.qml, TagButtonEditor.qml (no override: body 13) | `child( div(` |
| `src/editor/src/tag_popup.rs:319` | 12px | BODY | TagButtonEditor.qml (no override: body 13) | `child(div(` |
| `src/editor/src/tag_popup.rs:323` | 12px | BODY | TagButtonEditor.qml (no override: body 13) | `child( div(` |
| `src/editor/src/tag_popup.rs:339` | 12px | BODY | TagButtonEditor.qml (no override: body 13) | `child(SharedString::from(hover.text.clone(` |
| `src/node-panel/src/views.rs:293` | 14px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(div(` |
| `src/node-panel/src/views.rs:307` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(self.canvas.zoom_percent_text(` |
| `src/node-panel/src/views.rs:327` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(pill.label.clone(` |
| `src/node-panel/src/views.rs:343` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(if self.controller.comparing_source(` |
| `src/node-panel/src/views.rs:362` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `` |
| `src/node-panel/src/views.rs:387` | 12px | CAPTION | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: port label: sized(11) | `child(div(` |
| `src/node-panel/src/views.rs:394` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `` |
| `src/node-panel/src/views.rs:441` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(div(` |
| `src/node-panel/src/views.rs:452` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(tr(&self.i18n, cx, "node-effects-preview"` |
| `src/node-panel/src/views.rs:489` | 12px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child(SharedString::from(f.title.clone(` |
| `src/node-panel/src/views.rs:537` | 12px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child( div(` |
| `src/node-panel/src/views.rs:548` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(tr(&self.i18n, cx, "node-effects-bypassed"` |
| `src/node-panel/src/views.rs:575` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:596` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(inp.name.clone(` |
| `src/node-panel/src/views.rs:614` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(format!("{} ○", out.name` |
| `src/node-panel/src/views.rs:634` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(tr(&self.i18n, cx, "node-effects-minimap"` |
| `src/node-panel/src/views.rs:659` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:671` | 12px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child( div(` |
| `src/node-panel/src/views.rs:709` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(div(` |
| `src/node-panel/src/views.rs:719` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(div(` |
| `src/node-panel/src/views.rs:739` | 14px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child( div(` |
| `src/node-panel/src/views.rs:753` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(seg.text` |
| `src/node-panel/src/views.rs:760` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:803` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `` |
| `src/node-panel/src/views.rs:856` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `` |
| `src/node-panel/src/views.rs:906` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(value_label` |
| `src/node-panel/src/views.rs:922` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:937` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `"nodes-choice-search-placeholder"` |
| `src/node-panel/src/views.rs:940` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(search_placeholder` |
| `src/node-panel/src/views.rs:961` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(no_matches` |
| `src/node-panel/src/views.rs:974` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(row.label.clone(` |
| `src/node-panel/src/views.rs:1005` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `` |
| `src/node-panel/src/views.rs:1069` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(hl.label` |
| `src/node-panel/src/views.rs:1082` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:1089` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:1098` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:1115` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(tr(&self.i18n, cx, "node-effects-outputs"` |
| `src/node-panel/src/views.rs:1125` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(name.clone(` |
| `src/node-panel/src/views.rs:1332` | 14px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child(SharedString::from(heading` |
| `src/node-panel/src/views.rs:1357` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child( div(` |
| `src/node-panel/src/views.rs:1363` | 12px | BODY_STRONG | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: title/section: sized(13, DemiBold) | `child( div(` |
| `src/node-panel/src/views.rs:1375` | 12px | SMALL | NodeGraphCanvas.qml:802-819, NodeInspector.qml:26-35, NodeAddPopup.qml:361-422, NodeCanvasFrames.qml:135 *check*: inspector label: sized(12) | `child(SharedString::from(shortcut` |
| `src/plugins-ui/src/panel.rs:162` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child( div(` |
| `src/plugins-ui/src/panel.rs:171` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `"version"` |
| `src/plugins-ui/src/panel.rs:183` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child( div(` |
| `src/plugins-ui/src/panel.rs:190` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child(div(` |
| `src/plugins-ui/src/panel.rs:216` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `` |
| `src/plugins-ui/src/panel.rs:245` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `` |
| `src/plugins-ui/src/panel.rs:278` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `` |
| `src/plugins-ui/src/panel.rs:370` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `` |
| `src/plugins-ui/src/panel.rs:392` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `` |
| `src/plugins-ui/src/panel.rs:496` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child(row.name.clone(` |
| `src/plugins-ui/src/panel.rs:528` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child(retired.name.clone(` |
| `src/plugins-ui/src/panel.rs:544` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `"plugins-loading-the-marketplace"` |
| `src/plugins-ui/src/panel.rs:580` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child(row.name.clone(` |
| `src/plugins-ui/src/panel.rs:700` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `"heading"` |
| `src/plugins-ui/src/panel.rs:717` | 12px | BODY | PluginManagerDialog.qml, PluginList.qml (no font override: body 13) | `child(label` |
| `src/plugins-ui/src/settings_page.rs:96` | 12px | BODY | PluginManagerDialog.qml, SettingsRow.qml (no override: body 13) | `` |
| `src/plugins-ui/src/settings_page.rs:134` | 12px | BODY | PluginManagerDialog.qml, SettingsRow.qml (no override: body 13) | `` |
| `src/plugins-ui/src/settings_page.rs:186` | 12px | BODY | PluginManagerDialog.qml, SettingsRow.qml (no override: body 13) | `child(s.title.clone(` |
| `src/shell/src/hotkey_capture.rs:530` | 14px | BODY | HotkeyCapture.qml (no font override: body 13) | `child( div(` |
| `src/shell/src/hotkey_capture.rs:539` | 14px | BODY | HotkeyCapture.qml (no font override: body 13) | `child( div(` |
| `src/shell/src/hotkey_capture.rs:552` | 14px | BODY | HotkeyCapture.qml (no font override: body 13) | `child(SharedString::from(part.to_owned(` |
| `src/shell/src/hotkey_capture.rs:574` | 14px | BODY | HotkeyCapture.qml (no font override: body 13) | `child(div(` |
| `src/shell/src/hotkey_capture.rs:586` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `child( div(` |
| `src/shell/src/hotkey_capture.rs:608` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
| `src/shell/src/hotkey_capture.rs:631` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `child( div(` |
| `src/shell/src/hotkey_capture.rs:641` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `child( div(` |
| `src/shell/src/hotkey_capture.rs:661` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
| `src/shell/src/hotkey_capture.rs:680` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
| `src/shell/src/hotkey_capture.rs:699` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
| `src/shell/src/hotkey_capture.rs:727` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
| `src/shell/src/hotkey_capture.rs:747` | 12px | BODY | HotkeyCapture.qml (no font override: body 13) | `` |
