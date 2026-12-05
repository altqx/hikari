# Karaoke layout

The layout for timing syllables and running karaoke templates, in Quiet ([#1205](https://github.com/altqx/hikari/issues/1205)). The arrangement, its mode and the folding of generated Lines are [workspaces.md](workspaces.md)'s (KP1); the Template editor's behaviour is [karaoke-templater.md](../karaoke-templater.md#the-template-editor)'s (KE2). This document says how they look. Its Discord mode is Karaoke ([Discord presence settings](discord-presence.md#modes)).

The owner chose this design from the mode gate board on 2026-11-17 ("Lgtm", Q725–Q729; see [Decisions](#decisions)). The app doesn't change until the code card lands after the beta.4 tag.

## The window

| Region | Size | Holds |
| --- | --- | --- |
| Video, upper left | Half the width, about 46 % of the height | As in Editing |
| Template editor, upper right | The other half | Tabbed with the Line editor; see [The Template editor](#the-template-editor) |
| Audio | The full width | **Line \| Karaoke** in its header, then Split syllables and Tap to time; [the syllable bar](#the-syllable-bar) over the waveform; [the toolbar](editing-layout.md#the-audio-toolbar) |
| Grid | 200 high, the full width | Folded generated Lines; see [Folded rows](#folded-rows) |

## The Template editor

- **List and editor** (Q725). At the left, 220 wide, a list of the file's template and code Lines in Grid order: the Effect in semibold ("template syl", "code once"), under it in `muted` monospace the Style, then " · " and the Line's Actor when it has one ("Default · fade in"); a `code once` Line, which runs whatever the Style, shows its Actor alone, or nothing. The chosen one has the `select` fill. The file's counts and **New** sit under the list. At the right, its Effect, Style and Layer, the text in a monospace field with tags in `accent` and comments in `muted`, and the preview under them. There is no Comment box: every template and code Line is a Comment, as the templater skips Dialogue Lines.
- **Apply templates** (Q726) is the primary button in the panel's header, before the ⋯ menu. It replaces the Apply at the bottom. The ⋯ menu holds Apply to the selected lines and Template language. While a template has a problem the button is off, and its tooltip says why. The footer's other lines (what the last Apply wrote, a template changed since) move to a `muted` row under the header.
- **No templates.** The empty state: "No templates in this file", **New template** and **From a preset…** (quiet), and in `muted` "Templates turn karaoke lines into effect lines when you apply them."
- **Applying.** "Applying templates · 38 %" with **Stop** (quiet) under the header, and a 2-unit `accent` progress line under it. The percentage is the run's own progress; the templater doesn't count the Lines it has written so far. The Automation card shows the run as before.

## The syllable bar

Q727. A 26-unit row over the waveform, one box per syllable, each as wide as its time with a 1-unit gap on each side. Boxes are `raised` with square corners, as the audio view draws without antialiasing; where `raised` is the background (High Contrast) they have a 1-unit `line` edge. The syllable is in 12-unit text. While audio plays, syllables that ended before the playhead are `muted`; when it stops, none are. The current one has the `select` fill, a 1-unit `accent` edge and semibold text.

A click on a box selects its syllable, as a click in the waveform does today. Over the current syllable's letters the pointer is an I-beam, a 1-unit `accent` line marks the split point, the status bar says "Click to split here", and a click splits the syllable there in one Undo step. The Split hotkey still splits at the hovered letter or the cursor.

## Folded rows

Q728. A folded run reads "▸ 52 generated lines" in semibold in the Text column, with the Line range in the # column ("47–98"), between dashed `line` rules. The # column is wide enough for a range of three-digit numbers. Unfolding and selection stay as [workspaces.md](workspaces.md) says.

## Template errors

Q729. When applying ends with problems or stops:

- a row under the Template editor's header: the `notice-warning` glyph in `danger` and the first problem, "Templates applied with problems: code once, line 3: attempt to call a nil value (global 'colr')." ("(and 2 more)" when there are others), then **Show the line** and **Details** (the Log entry), both quiet;
- the failing template or code Line is chosen in the list, its Effect in `danger`;
- the failing line of its code, or the failing expression's place in a template, is tinted `danger` at 18 %.

As in 2.1.7 (KE1), a problem doesn't stop the run: the other Lines are written, and Undo removes them in one step. A run that stops (the helper fails, or the result is refused) says "Templates not applied: …" with **Details**, and nothing is generated from it. A preview's problem stays under the text, as before.

## Discord

Presence shows **Karaoke** (`karaoke`), unchanged from #599.

## Decisions

The owner said "Lgtm" to the mode gate board on 2026-11-17 ([#1209](https://github.com/altqx/hikari/issues/1209#issuecomment-6940698713)):

| Q | Decision |
| --- | --- |
| Q725 | The Template editor lists the file's template and code Lines beside the editor of the chosen one |
| Q726 | Apply templates is the primary button in the Template editor's header |
| Q727 | A row of syllable boxes over the waveform: done muted, the current one selected with an accent edge |
| Q728 | Folded runs read "▸ N generated lines" with the Line range in the # column, between dashed rules |
| Q729 | A template error shows as one line in the Template editor with Show the line and Details; the failing code line is tinted danger |
