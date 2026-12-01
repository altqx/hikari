# Shortcut order

Settings › Shortcuts lists the commands of each context in the order below. The list in code is
`hotkeyOrder()` in `src/application/hotkey_order.cpp`; this page states the rules it follows.

## Rules for every context

- Contexts come in this order: Global, Subtitles grid, Line editor, Video, Audio, Node graph.
- Inside a context, commands sit in groups, and the groups follow the order below.
- Inside a group, the command a person reaches for first comes first.
- Pairs go back/earlier/less first, then forward/later/more: Previous before Next, Move up before
  Move down, Volume down before Volume up, Scroll left before Scroll right, Slower before Faster,
  5 s back before 5 s forward. Commands about places in time follow the timeline: Play 500 ms
  before the start, the first 500 ms, the last 500 ms, then 500 ms after the end.
- A command and its "alt" variant sit together, the plain one first.
- Macros and plugin commands come after a context's named commands, sorted by their shown name
  (numbers in names compare as numbers, so "Macro 2" comes before "Macro 10"). Two rows with the same
  name keep their binding order.
- Searching and the filters (context, source, conflicts) only hide rows. What stays keeps this order;
  matches are not ranked by relevance. With a context filter on, the remaining groups stay in this order.

## Global

1. The commands on the menu bar, in the order the menu bar shows them, menu by menu and top to
   bottom. This part is read from the menu bar when Settings opens, so it follows the menus without
   a copy to keep up to date.
2. The commands that are not on the menu bar, in these groups:
   files and session; editing lines (selection moves, line edits, tag cycling, karaoke, tags in the
   Grid, line groups); timing, which starts with playing the active line; view, panels and layouts;
   tools and automation.

## Subtitles grid

Insert; duplicate, swap and move; join and group; split; times; copy and paste; select; filtering;
preview; columns in the order the Grid shows them.

## Line editor

Apply; the line as it was; split at the cursor; formatting; insert, paste and complete; place runs;
tag buttons 1 to 20.

## Video

Playback; view; capture; the tool rail's tools in the rail's order; vector clip tools in the order
their mode bar shows them.

## Audio

Playback; navigation; editing; karaoke.

## Node graph

The order of the Keys table in the node editor spec (`docs/ux/node-editor.md`).

## Placing a new command

Add its id to its context's list in `hotkey_order.cpp`, in the group it belongs to; a Global
command on the menu bar needs no entry. `Hotkeys.EveryNamedCommandHasAPlaceInTheShortcutOrder`
and the Shortcuts shell test fail until it has a place.
