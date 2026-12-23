use crate::{MemoryIncludes, encode, line_of, open};
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_grid_core::{
    JoinKind, LegacyTimebase, SplitTimes, delete_lines, duplicate_lines, join_lines,
    split_at_cursor,
};
use hikari_hss::{HssBlock, HssDiagnosticKind, HssId, parse_hss};
use hikari_hss_session::{copied_effects, paste_effects};
use hikari_subtitle::{LineId, SharedLine};
use std::collections::{BTreeSet, HashMap};

const SOURCE: &str = "HikariSub Source 1

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Glow here

@k3m5x2qb 3 4
style: Default
> From

@k3m5x2qc 5 6
style: Default
> To

@k3m5x2qd 7 8
style: Default
> Moves

@k3m5x2qe 9 10
style: Default
> Plain

[note n2c5m7qa] 1
line: k3m5x2qa
kind: qc
> Too bright

[effect e2c5m7qa] layers
source: k3m5x2qa
border

[effect e2c5m7qb] gradient
source: k3m5x2qb
source: k3m5x2qc
mode: by-line

[motion m2c5m7qa]
source: k3m5x2qd
frames: 168 169
track:
  1 1 100 100 0
  2 2 100 100 0
";

fn session() -> DocumentSession {
    DocumentSession::new(open(SOURCE, &MemoryIncludes(HashMap::new())), false)
}

fn select(session: &mut DocumentSession, ids: &[&str]) -> Vec<LineId> {
    let document = session.document();
    let lines: Vec<LineId> = ids.iter().map(|id| line_of(document, id, 0).id).collect();
    let mut selection = session.selection().clone();
    selection.active = lines.first().copied();
    selection.selected = lines.iter().copied().collect();
    session.set_selection(selection);
    lines
}

/// Each effect and motion block of the saved file as `kind: texts of its Lines`.
fn effects(session: &DocumentSession) -> Vec<String> {
    let saved = encode(session.document()).expect("saved").bytes;
    let read = parse_hss(&saved);
    let broken = read.diagnostics.iter().find(|d| {
        matches!(
            d.kind,
            HssDiagnosticKind::DanglingReference { .. }
                | HssDiagnosticKind::DuplicateGeneratorForLine { .. }
        )
    });
    assert!(broken.is_none(), "{broken:?}");
    let blocks = &read.document.blocks;
    let text = |id: &HssId| match blocks.iter().find(|block| block.id() == Some(id)) {
        Some(HssBlock::Line(line)) => line.text.clone(),
        other => panic!("{id} is {other:?}"),
    };
    let named = |kind: &str, sources: &[HssId]| {
        let texts: Vec<String> = sources.iter().map(text).collect();
        format!("{kind}: {}", texts.join(", "))
    };
    let shown = blocks.iter().filter_map(|block| match block {
        HssBlock::Effect(effect) => Some(named(effect.kind.as_str(), &effect.sources)),
        HssBlock::Motion(motion) => Some(named("motion", &motion.sources)),
        _ => None,
    });
    shown.collect()
}

type Edit = fn(&mut DocumentSession) -> Result<(), CommandRefusal>;

#[test]
fn ordinary_edits_keep_effects_whole_and_undo_as_one_step() {
    let duplicate: Edit = |session| duplicate_lines(session, None, false);
    let split: Edit = |session| {
        let line = session.selection().active.expect("active");
        let timebase = LegacyTimebase::default();
        split_at_cursor(session, line, 5, SplitTimes::Keep, &timebase, 0)
    };
    let join: Edit = |session| join_lines(session, JoinKind::KeepFirst, None);
    let glow = "layers: Glow here";
    let between = "gradient: From, To";
    let moves = "motion: Moves";
    let cases: [(&str, &[&str], Edit, &[&str]); 8] = [
        (
            "one",
            &["k3m5x2qa"],
            duplicate,
            &[glow, glow, between, moves],
        ),
        (
            "whole",
            &["k3m5x2qb", "k3m5x2qc"],
            duplicate,
            &[glow, between, between, moves],
        ),
        (
            "part",
            &["k3m5x2qb"],
            duplicate,
            &[glow, "gradient: From, From, To", moves],
        ),
        (
            "track",
            &["k3m5x2qd"],
            duplicate,
            &[glow, between, "motion: Moves, Moves"],
        ),
        (
            "split",
            &["k3m5x2qa"],
            split,
            &["layers: Glow", "layers: here", between, moves],
        ),
        (
            "join",
            &["k3m5x2qa", "k3m5x2qb"],
            join,
            &[glow, "gradient: To", moves],
        ),
        (
            "join plain",
            &["k3m5x2qd", "k3m5x2qe"],
            join,
            &[glow, between, moves],
        ),
        (
            "delete",
            &["k3m5x2qa", "k3m5x2qd"],
            delete_lines,
            &[between],
        ),
    ];
    for (name, lines, edit, expected) in cases {
        let mut session = session();
        select(&mut session, lines);
        edit(&mut session).unwrap_or_else(|refusal| panic!("{name}: {refusal:?}"));
        assert_eq!(effects(&session), expected, "{name}");
        assert!(session.undo(), "{name}");
        let undone = encode(session.document()).expect("saved").bytes;
        assert_eq!(String::from_utf8_lossy(&undone), SOURCE, "{name}");
    }
}

#[test]
fn copied_lines_bring_their_effects_into_another_file() {
    let mut from = session();
    let chosen: BTreeSet<LineId> = select(&mut from, &["k3m5x2qc", "k3m5x2qd", "k3m5x2qe"])
        .into_iter()
        .collect();
    let copied = copied_effects(from.document(), |line| chosen.contains(&line));

    let mut to = session();
    for expected in [
        ["gradient: To", "motion: Moves, Moves"],
        ["gradient: To", "motion: Moves, Moves, Moves"],
    ] {
        let after = select(&mut to, &["k3m5x2qe"])[0];
        let revision = to.revision();
        let touches = BTreeSet::from([after]);
        let paste = |document: &mut SubtitleDocument| {
            let mut last = after;
            let mut pasted = Vec::new();
            for &line in &chosen {
                let mut line = (**from.document().line(line).expect("line")).clone();
                line.id = LineId(0);
                last = document
                    .insert_line_after(last, &SharedLine::new(line))
                    .expect("pasted");
                pasted.push(last);
            }
            paste_effects(document, &pasted, &copied)
        };
        to.run(Command::new(b"Paste", revision, touches, false, paste))
            .expect("pasted");
        let shown = effects(&to);
        assert_eq!(shown[shown.len() - 2..], expected);
    }
}
