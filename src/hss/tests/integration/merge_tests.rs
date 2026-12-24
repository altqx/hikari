use hikari_hss::{
    BlockKey, HssChangeKind, HssMergeRefusal, HssResolutionError, Resolution, diff_hss, encode_hss,
    merge_hss, parse_hss, stage_row,
};

const BASE: &str = "\
HikariSub Source 1
seed: q4m7d2xa
title: Episode 1
automation: scripts/a.lua

[style Default]
font: 72 Gandhi Sans
margins: 10 10 20

[group gggggggg] Opening

@aaaaaaaa 1 2
style: Default
> One

@bbbbbbbb 3 4
style: Default
> Two

[karaoke kkkkkkkk] 5 8
style: Default
~ 0 hi
~ 40 ka
~ 90 ri

@cccccccc 9 10
style: Default
> Three

[template tttttttt]
class: line
style: Default
body:
  first()
  second()
  third()
";

fn edit(changes: &[(&str, &str)]) -> String {
    changes.iter().fold(BASE.to_owned(), |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from:?}");
        text.replacen(from, to, 1)
    })
}

fn line(id: &str, start: u32, text: &str) -> String {
    format!("@{id} {start} {start}.5\nstyle: Default\n> {text}\n\n")
}

const B: &str = "@bbbbbbbb 3 4\nstyle: Default\n> Two\n\n";
const C: &str = "@cccccccc 9 10\nstyle: Default\n> Three\n\n";

#[test]
fn edits_in_different_places_merge() {
    type Edits<'a> = &'a [(&'a str, &'a str)];
    let before_b = |first: &str| format!("{first}{B}");
    let (ours_new, theirs_new) = (line("dddddddd", 4, "Ours"), line("eeeeeeee", 3, "Theirs"));
    let (ours_at_b, theirs_at_b) = (before_b(&ours_new), before_b(&theirs_new));
    let both_at_b = before_b(&format!("{theirs_new}{ours_new}"));
    let b_after_c = format!("{C}{B}");
    let cases: &[(&str, Edits, Edits, Edits)] = &[
        (
            "a Line's times and its text",
            &[("aaaaaaaa 1 2", "aaaaaaaa 1.5 2")],
            &[("> One", "> Uno")],
            &[("aaaaaaaa 1 2", "aaaaaaaa 1.5 2"), ("> One", "> Uno")],
        ),
        (
            "a Line's start and its end",
            &[("aaaaaaaa 1 2", "aaaaaaaa 1.5 2")],
            &[("aaaaaaaa 1 2", "aaaaaaaa 1 2.5")],
            &[("aaaaaaaa 1 2", "aaaaaaaa 1.5 2.5")],
        ),
        (
            "a Line's style and its text",
            &[("style: Default\n> One", "style: Sign\n> One")],
            &[("> One", "> Uno")],
            &[("style: Default\n> One", "style: Sign\n> Uno")],
        ),
        (
            "two Lines inserted at one place, by start",
            &[(B, &ours_at_b)],
            &[(B, &theirs_at_b)],
            &[(B, &both_at_b)],
        ),
        (
            "a removed Line and the next one's text",
            &[(B, "")],
            &[("> Three", "> Drei")],
            &[(B, ""), ("> Three", "> Drei")],
        ),
        (
            "a moved Line and its text",
            &[("> Two", "> Zwei")],
            &[(B, ""), (C, &b_after_c)],
            &[(B, ""), (C, &b_after_c.replace("Two", "Zwei"))],
        ),
        (
            "two fields of a style",
            &[("72 Gandhi Sans", "60 Gandhi Sans")],
            &[("10 10 20", "10 10 30")],
            &[
                ("72 Gandhi Sans", "60 Gandhi Sans"),
                ("10 10 20", "10 10 30"),
            ],
        ),
        (
            "two syllables next to each other",
            &[("~ 40 ka", "~ 45 ka")],
            &[("~ 90 ri", "~ 95 ri\n  fx: glow")],
            &[("~ 40 ka", "~ 45 ka"), ("~ 90 ri", "~ 95 ri\n  fx: glow")],
        ),
        (
            "a syllable added and another removed",
            &[("~ 0 hi\n", "")],
            &[("~ 90 ri", "~ 90 ri\n~ 120 no")],
            &[("~ 0 hi\n", ""), ("~ 90 ri", "~ 90 ri\n~ 120 no")],
        ),
        (
            "two places in a template's body",
            &[("  first()", "  zero()\n  first()")],
            &[("  third()", "  last()")],
            &[
                ("  first()", "  zero()\n  first()"),
                ("  third()", "  last()"),
            ],
        ),
        (
            "header fields, and a script added on each side",
            &[
                ("Episode 1", "Episode 2"),
                ("a.lua", "a.lua\nautomation: scripts/b.lua"),
            ],
            &[("a.lua", "a.lua\nautomation: scripts/c.lua")],
            &[
                ("Episode 1", "Episode 2"),
                (
                    "a.lua",
                    "a.lua\nautomation: scripts/b.lua\nautomation: scripts/c.lua",
                ),
            ],
        ),
    ];
    for (name, ours, theirs, expected) in cases {
        let (ours, theirs) = (edit(ours), edit(theirs));
        let merge = merge_hss(BASE.as_bytes(), ours.as_bytes(), theirs.as_bytes()).unwrap();
        assert!(merge.is_clean(), "{name}: {:?}", merge.conflicts);
        assert!(merge.merged_alone > 0, "{name}");
        assert_eq!(
            merge.render_resolved(&[]).unwrap(),
            edit(expected),
            "{name}"
        );
    }
}

#[test]
fn edits_of_the_same_thing_conflict_and_each_answer_is_written() {
    let ours = edit(&[
        ("> One", "> Uno"),
        ("Episode 1", "Episode 2"),
        (B, ""),
        ("cccccccc 9 10", "cccccccc 9.9 10"),
    ]);
    let theirs = edit(&[
        ("style: Default\n> One", "style: Default\nactor: Aki\n> Ein"),
        ("Episode 1", "Episode 3"),
        ("> Two", "> Zwei"),
        ("cccccccc 9 10", "cccccccc 9 9.5"),
    ]);
    let merge = merge_hss(BASE.as_bytes(), ours.as_bytes(), theirs.as_bytes()).unwrap();
    let summary: Vec<_> = merge
        .conflicts
        .iter()
        .map(|c| (c.fields.join(","), c.allows_both, c.ours_row, c.theirs_row))
        .collect();
    assert_eq!(
        summary,
        [
            ("title".to_owned(), false, None, None),
            (">".to_owned(), true, Some(0), Some(0)),
            (String::new(), false, None, Some(1)),
            ("start,end".to_owned(), true, Some(2), Some(3)),
        ]
    );
    assert_eq!(merge.conflicts[0].key, BlockKey::Header("title".to_owned()));

    let resolved = merge
        .render_resolved(&[
            Resolution::Custom("title: Both".to_owned()),
            Resolution::Ours,
            Resolution::Theirs,
            Resolution::Theirs,
        ])
        .unwrap();
    assert_eq!(
        resolved,
        edit(&[
            ("Episode 1", "Both"),
            ("style: Default\n> One", "style: Default\nactor: Aki\n> Uno"),
            ("> Two", "> Zwei"),
            ("cccccccc 9 10", "cccccccc 9 9.5"),
        ])
    );

    let answers = |second| {
        merge.render_resolved(&[Resolution::Ours, second, Resolution::Ours, Resolution::Ours])
    };
    let both = parse_hss(answers(Resolution::Both).unwrap().as_bytes());
    assert!(both.diagnostics.is_empty(), "{:?}", both.diagnostics);
    let texts: Vec<_> = both
        .document
        .lines_with_ids()
        .map(|(_, line)| line.text.as_str())
        .collect();
    assert_eq!(texts, ["Uno", "Ein", "Three"]);
    let other_line = "@zzzzzzzz 1 2\nstyle: Default\n> Eins";
    assert_eq!(
        answers(Resolution::Custom(other_line.to_owned())),
        Err(HssResolutionError::InvalidText(1))
    );
    assert_eq!(
        merge.render_resolved(&[Resolution::Both]),
        Err(HssResolutionError::BothNotAllowed(0))
    );
    assert_eq!(
        merge.render_resolved(&[Resolution::Ours]),
        Err(HssResolutionError::Unanswered(1))
    );
}

#[test]
fn both_gives_the_second_block_a_new_id_and_leaves_its_comments() {
    let file = |line: &str| {
        format!(
            "HikariSub Source 1\n\n# aaaaaaaa opens the scene.\n@aaaaaaaa 1 2\nstyle: Default\n> {line}\n"
        )
    };
    let [base, ours, theirs] = ["One", "Uno", "Eins"].map(file);
    let merge = merge_hss(base.as_bytes(), ours.as_bytes(), theirs.as_bytes()).unwrap();
    let both = merge.render_resolved(&[Resolution::Both]).unwrap();
    let read = parse_hss(both.as_bytes());
    assert!(
        read.diagnostics.is_empty(),
        "{:?}\n{both}",
        read.diagnostics
    );
    assert_eq!(both.matches("\n@aaaaaaaa ").count(), 1, "{both}");
    assert_eq!(both.matches("# aaaaaaaa opens the scene.").count(), 2);
}

#[test]
fn markers_surround_only_the_conflicting_block() {
    let merge = merge_hss(
        BASE.as_bytes(),
        edit(&[("> One", "> Uno"), ("> Three", "> Tres")]).as_bytes(),
        edit(&[("> One", "> Ein")]).as_bytes(),
    )
    .unwrap();
    let block = |text: &str| format!("@aaaaaaaa 1 2\nstyle: Default\n> {text}\n");
    let marked = format!(
        "<<<<<<< main\n{}=======\n{}>>>>>>> topic\n",
        block("Uno"),
        block("Ein")
    );
    assert_eq!(
        merge.render_with_conflict_markers("main", "topic", 7),
        edit(&[(&block("One"), &marked), ("> Three", "> Tres")])
    );
}

#[test]
fn staging_each_row_of_a_diff_gives_the_new_file() {
    let added = format!("{B}{}", line("dddddddd", 4, "New"));
    let c_first = format!("{C}[karaoke kkkkkkkk]");
    let new = edit(&[
        ("title: Episode 1\n", ""),
        ("72 Gandhi Sans", "60 Gandhi Sans"),
        ("[group gggggggg] Opening\n\n", ""),
        ("> One", "> Uno"),
        (B, &added),
        (C, ""),
        ("[karaoke kkkkkkkk]", &c_first),
    ]);
    let mut staged = BASE.to_owned();
    let diff = diff_hss(BASE.as_bytes(), new.as_bytes()).unwrap();
    let kinds: Vec<_> = diff
        .rows
        .iter()
        .map(|row| (row.kind, row.old_row, row.new_row))
        .collect();
    use HssChangeKind::{Added, Changed, Moved, Removed};
    assert_eq!(
        kinds[..5],
        [
            (Removed, None, None),
            (Changed, None, None),
            (Removed, None, None),
            (Changed, Some(0), Some(0)),
            (Added, None, Some(2)),
        ]
    );
    assert!(kinds[5..].iter().all(|(kind, ..)| *kind == Moved));
    let text = &diff.rows[3].fields[0];
    assert_eq!(
        (text.name.as_str(), text.old.as_deref(), text.new.as_deref()),
        (">", Some("One"), Some("Uno"))
    );
    assert_eq!(
        (diff.rows[3].old_text_line, diff.rows[3].new_text_line),
        (Some(12), Some(9))
    );

    for row in &diff.rows {
        staged = stage_row(staged.as_bytes(), new.as_bytes(), row).unwrap();
    }
    assert_eq!(staged, new);
}

#[test]
fn files_that_cannot_be_matched_by_block_are_refused() {
    let twice = format!("{BASE}\n{B}");
    let cases = [
        (
            BASE.replace("Source 1", "Source 9"),
            HssMergeRefusal::NewerVersion(9),
        ),
        (
            BASE.replace("seed:", "requires: warp\nseed:"),
            HssMergeRefusal::UnknownRequires("warp".to_owned()),
        ),
        (
            BASE.replace("aaaaaaaa 1", "aaaaaaaa soon"),
            HssMergeRefusal::Errors {
                line: 12,
                column: 11,
            },
        ),
        (twice, HssMergeRefusal::RepeatedBlock { line: 38 }),
    ];
    for (theirs, refusal) in cases {
        assert_eq!(
            merge_hss(BASE.as_bytes(), BASE.as_bytes(), theirs.as_bytes()).unwrap_err(),
            refusal
        );
    }
}

#[test]
fn each_repeated_field_keeps_its_own_comment() {
    let source = "HikariSub Source 1
automation: scripts/a.lua
# for the signs
automation: scripts/b.lua
# for the songs
automation: scripts/c.lua
";
    let mut document = parse_hss(source.as_bytes()).document;
    document.header.meta.edited = true;
    assert_eq!(String::from_utf8(encode_hss(&document)).unwrap(), source);
}

#[test]
fn a_change_of_a_generated_line_merges_by_what_it_changes() {
    let place = "source: kkkkkkkk\nby: tttttttt\nat: syl 2\nunit: ka\n";
    let change = |id: &str, fields: &str| format!("{BASE}\n[change {id}]\n{place}{fields}");
    let text = |was: &str, now: &str| format!("was-text: {was}\n> {now}\n");
    let merge = |base: &str, ours: &str, theirs: &str| {
        let merge = merge_hss(base.as_bytes(), ours.as_bytes(), theirs.as_bytes()).unwrap();
        let fields: Vec<_> = merge.conflicts.iter().map(|it| it.fields.clone()).collect();
        let answers =
            |answer: Resolution| merge.render_resolved(&vec![answer; fields.len()]).unwrap();
        let sides = [Resolution::Ours, Resolution::Theirs].map(answers);
        (fields, sides)
    };
    let clean = |merged: String| (Vec::<Vec<String>>::new(), [merged.clone(), merged]);
    let one = |fields: &str| change("hhhhhhhh", fields);
    let layer = |was: u8, now: u8| format!("was-layer: {was}\nlayer: {now}\n");
    let a = text("ka", "KA");

    let (made_anew, edited) = (one(&text("{\\b1}ka", "{\\b1}Ka")), one(&text("ka", "kaa")));
    let (fields, sides) = merge(&one(&a), &made_anew, &edited);
    assert_eq!(fields, [["was-text", ">"]]);
    assert_eq!(sides, [made_anew, edited]);

    let (with_layer, with_start) = (one(&(layer(2, 4) + &a)), one(&format!("start: -0.12\n{a}")));
    let both = one(&format!("start: -0.12\n{}{a}", layer(2, 4)));
    assert_eq!(merge(&one(&a), &with_layer, &with_start), clean(both));
    assert_eq!(merge(&with_layer, &one(&a), &with_layer), clean(one(&a)));
    let same_value = merge(&one(&layer(2, 4)), &one(&layer(2, 5)), &one(&layer(3, 5)));
    assert_eq!(same_value, clean(one(&layer(2, 5))));

    let as_comment = one(&(layer(2, 4) + "comment: yes\n"));
    let merged = one(&(layer(2, 4) + "comment: yes\n" + &a));
    let with_text = one(&(layer(2, 4) + &a));
    let from_layer = one(&layer(2, 4));
    assert_eq!(
        merge(&from_layer, &with_text, &as_comment),
        clean(merged.clone())
    );
    assert_eq!(merge(&from_layer, &as_comment, &with_text), clean(merged));

    let left_out = one("removed\n");
    let (fields, sides) = merge(&one(&a), &left_out, &with_layer);
    assert_eq!(fields.len(), 1);
    assert_eq!(sides, [left_out.clone(), with_layer.clone()]);

    let theirs = |fields: &str| change("jjjjjjjj", fields);
    let joined = one(&(layer(2, 4) + &a));
    assert_eq!(merge(BASE, &from_layer, &theirs(&a)), clean(joined));
    assert_eq!(merge(BASE, &one(&a), &theirs(&a)), clean(one(&a)));
    let (fields, sides) = merge(BASE, &one(&a), &theirs(&text("ka", "kaa")));
    assert_eq!(fields, [[">"]]);
    assert_eq!(sides, [one(&a), one(&text("ka", "kaa"))]);
    let (fields, sides) = merge(BASE, &left_out, &theirs(&a));
    assert_eq!((fields.len(), sides), (1, [left_out, one(&a)]));
    let elsewhere = theirs(&a).replace("syl 2", "syl 3");
    let (fields, sides) = merge(BASE, &one(&a), &elsewhere);
    assert!(fields.is_empty() && sides[0].matches("[change ").count() == 2);

    let timed = |start: &str, end: &str, at: &str| {
        let times = format!("at: time {at}\nsource-times: {start} {end}\n");
        one(&a).replace("at: syl 2\nunit: ka\n", &times)
    };
    let ours = timed("4", "8", "1.5");
    let merged = merge(&timed("5", "8", "0.5"), &ours, &timed("5", "9", "0.5"));
    assert_eq!(merged, clean(ours));
}

#[test]
fn a_changed_karaoke_line_names_only_the_syllables_that_differ() {
    let shown = |changes: &[(&str, &str)]| {
        let rows = diff_hss(BASE.as_bytes(), edit(changes).as_bytes())
            .unwrap()
            .rows;
        let [row] = &rows[..] else {
            panic!("{rows:?}");
        };
        let [field] = &row.fields[..] else {
            panic!("{:?}", row.fields);
        };
        assert_eq!(field.name, "syllables");
        let side = |side: &Option<String>| side.clone().unwrap_or_default();
        (side(&field.old), side(&field.new))
    };
    let pair = |old: &str, new: &str| (old.to_owned(), new.to_owned());
    assert_eq!(
        shown(&[("~ 40 ka", "~ 40 kaa")]),
        pair("~ 40 ka", "~ 40 kaa")
    );
    assert_eq!(shown(&[("~ 40 ka\n", "")]), pair("~ 40 ka", ""));
    assert_eq!(
        shown(&[("~ 0 hi", "~ 0 HI"), ("~ 90 ri", "~ 95 ri")]),
        pair("~ 0 hi\n~ 90 ri", "~ 0 HI\n~ 95 ri")
    );
}
