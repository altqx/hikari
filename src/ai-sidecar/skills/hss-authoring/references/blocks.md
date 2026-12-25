# `.hss` Block Recipes & Common Diagnostics

## Minimal Episode Skeleton

```hss
HikariSub Source 1
seed: q4m7d2xa
title: Episode 4
episode: 04
language: en
playres: 1920 1080
video: ../raws/ep04.mkv
include: ../shared/series.hss
include: songs/op.hss 1:30.2

[style Default]
font: 72 Gandhi Sans
colours: &H00FFFFFF &H000000FF &H00201010 &H80000000
border: 1 3 1
margins: 120 120 54

[group g4h2k7ma] Cold open

@k3m5x2qa 1:02.35 1:04.8
style: Default
actor: Hana
group: g4h2k7ma
source: どこへ行くの？
> Where are you going?

[chapter c7m2p4xa] 1:30.197
name: Opening
end: 3:00.013

[mux]
output: mux/{video}.mkv
chapters: hss

[mux-track this]
name: English
default: yes
```

## Generator Blocks

- **`[effect id] gradient|layers|frames`**: names `source: <line-id>` (repeatable for multi-line gradients).
- **`[motion id]`**: names `source:`, `fps:`, `size:`, `frames:`, `playres:`, `follow:`, `generator: 1`, and indented `track:` rows (`x y sx sy rot`).
- **`[graph id] Name`**: `style:`, optional `seed:`, and 2-space indented JSON `body:` (`format: 1`).
- **`[template id]`**: `kind:`, `class:`, `templater:`, `style:`, modifiers, and indented `body:`.

## Diagnosing `.hss` Compile Errors

| Diagnostic Kind | Meaning & Fix |
|---|---|
| `DanglingReference` | `group:`, `line:`, `source:`, or `parent:` names a missing ID — restore the target block or update the reference. |
| `DuplicateGeneratorForLine` | Two generators target the same Line — remove one or bake the first (`generated_bake`). |
| `IncludePlayResMismatch` | Included `.hss` has different `playres:` — align resolutions before compiling. |
| `IncludeChaptersDropped` | Chapters live in an included file — move `[chapter]`/`[edition]` into the episode `.hss`. |
| `file_changed` / `missing_file` | Referenced `font-file:`, `graphic-file:`, or `textures.image` path is missing or its SHA-256 changed on disk. |
| `graph_problem` | Embedded `[graph]` JSON failed `hikari-node-effects` validation — inspect node/port in the message and fix via `effects_edit`. |
