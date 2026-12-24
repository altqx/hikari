use std::fs;
use std::path::Path;

use hikari_vcs::{
    AssMergeResult, ConflictResolution, HeaderResolution, merge_ass_three_way, run_git_merge_driver,
};

const BASE: &str = "\u{FEFF}[Script Info]\r\n; a comment\r\nTitle: One\r\nPlayResX: 1920\r\nActive Line: 0\r\n\r\n\
[Aegisub Project Garbage]\r\nScroll Position: 3\r\n\r\n\
[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize\r\nStyle: Default,Arial,48\r\n\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First\r\n\
; between the Lines\r\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Second\r\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Third\r\n\r\n\
[Fonts]\r\nfontname: a_0.ttf\r\n;ABC\r\n!!DE";

fn line(start: u32, text: &str) -> String {
    format!("Dialogue: 0,0:00:0{start}.00,0:00:09.00,Default,,0,0,0,,{text}\r\n")
}

fn merge(base: &str, ours: &str, theirs: &str) -> AssMergeResult {
    let merged = merge_ass_three_way(base.as_bytes(), ours.as_bytes(), theirs.as_bytes());
    merged.expect("the files merge by Line")
}

fn clean(base: &str, ours: &str, theirs: &str) -> String {
    let merged = merge(base, ours, theirs);
    assert!(merged.is_clean(), "{merged:?}");
    String::from_utf8(merged.render_resolved(&[], &[]).unwrap()).unwrap()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn what_one_side_changed_arrives_and_every_other_byte_stays() {
    let sign = line(4, "Sign");
    let edits: [(&str, &str); 10] = [
        ("[Script Info]\r\n", "[Script Info]\r\n\r\n"),
        ("Title: One", "Title: Two"),
        ("; a comment", "; another comment"),
        ("PlayResX: 1920\r\n", "PlayResX: 1920\r\nPlayResY: 1080\r\n"),
        ("Position: 3", "Position: 4"),
        ("Arial,48\r\n", "Arial,48\r\nStyle: Sign,Arial,36\r\n"),
        ("First", "First, changed"),
        ("; between the Lines\r\n", &sign),
        ("!!DE", "!!DF"),
        (
            "\r\n[Fonts]",
            "\r\n[Extra]\r\nkept: as it is\r\n\r\n[Fonts]",
        ),
    ];
    let mut both = BASE.to_owned();
    for (from, to) in edits {
        let edited = BASE.replace(from, to);
        assert_ne!(edited, BASE);
        assert_eq!(clean(BASE, BASE, &edited), edited);
        assert_eq!(clean(BASE, &edited, BASE), edited);
        assert_eq!(clean(BASE, &edited, &edited), edited);
        both = both.replace(from, to);
    }
    for split in 1..edits.len() {
        let apply = |edits: &[(&str, &str)]| {
            let start = BASE.to_owned();
            edits.iter().fold(start, |text, (a, b)| text.replace(a, b))
        };
        let (ours, theirs) = (apply(&edits[..split]), apply(&edits[split..]));
        assert_eq!(clean(BASE, &ours, &theirs), both, "{split}");
        let without_cr = theirs.replace("\r\n", "\n");
        assert_eq!(clean(BASE, &ours, &without_cr), both, "{split}");
    }
}

#[test]
fn a_new_order_and_new_spacing_arrive_too() {
    let (info, rest) = BASE.split_once("[Aegisub").unwrap();
    let (state, rest) = rest.split_once("[V4+ Styles]").unwrap();
    let (styles, rest) = rest.split_once("[Events]").unwrap();
    let sections_moved = format!("{info}[V4+ Styles]{styles}[Aegisub{state}[Events]{rest}");
    let keys_moved = BASE.replace(
        "Title: One\r\nPlayResX: 1920\r\n",
        "PlayResX: 1920\r\nTitle: One\r\n",
    );
    let spaced = BASE.replace("Title: One", "Title:  One ");
    for theirs in [sections_moved, keys_moved, spaced] {
        assert_eq!(clean(BASE, BASE, &theirs), theirs);
        let (ours, both) = [BASE, &theirs]
            .map(|file| file.replace("First", "Mine"))
            .into();
        assert_eq!(clean(BASE, &ours, &theirs), both);
    }
}

#[test]
fn a_deleted_section_goes_unless_the_other_side_changed_it() {
    let (without_font, _) = BASE.split_once("[Fonts]").unwrap();
    let changed = BASE.replace("!!DE", "!!DF");
    assert_eq!(clean(BASE, BASE, without_font), without_font);
    assert_eq!(clean(BASE, without_font, BASE), without_font);
    assert_eq!(clean(BASE, &changed, without_font), changed);
    assert_eq!(clean(BASE, without_font, &changed), changed);
}

#[test]
fn the_result_has_our_encoding() {
    let ours = BASE.replace("First", "Mine");
    let theirs = BASE.replace("Third", "Theirs");
    let both = ours.replace("Third", "Theirs");
    let merged = merge_ass_three_way(BASE.as_bytes(), &utf16(&ours), theirs.as_bytes()).unwrap();
    assert_eq!(merged.render_resolved(&[], &[]).unwrap(), utf16(&both));

    let legacy = |text: &str| {
        let text = text.replace('\u{FEFF}', "").replace("a comment", "caf#");
        text.bytes()
            .map(|b| if b == b'#' { 0xE9 } else { b })
            .collect::<Vec<u8>>()
    };
    let merged = merge_ass_three_way(&legacy(BASE), &legacy(&ours), &legacy(&theirs)).unwrap();
    assert_eq!(merged.render_resolved(&[], &[]).unwrap(), legacy(&both));
    assert!(merge_ass_three_way(BASE.as_bytes(), &utf16(&ours), &legacy(&theirs)).is_none());
}

#[test]
fn only_what_both_sides_changed_differently_is_a_conflict() {
    let ours = BASE
        .replace("Title: One", "Title: Mine")
        .replace("Active Line: 0", "Active Line: 1")
        .replace("Position: 3", "Position: 4")
        .replace("First", "My first")
        .replace(&line(5, "Third").replace("09.00", "06.00"), "");
    let theirs = BASE
        .replace("Title: One", "Title: Theirs")
        .replace("Active Line: 0", "Active Line: 2")
        .replace("Position: 3", "Position: 5")
        .replace("First", "Their first")
        .replace("Third", "Their third");
    let merged = merge(BASE, &ours, &theirs);
    let keys = merged.header_conflicts.iter();
    let keys: Vec<_> = keys.map(|c| (&*c.section, &*c.key)).collect();
    assert_eq!(keys, [("[Script Info]", "Title")]);
    let lines = merged.line_conflicts.iter();
    let sides = lines.map(|c| [&c.ours, &c.theirs].map(|line| line.as_ref().map(|l| &*l.text)));
    let sides: Vec<_> = sides.collect();
    assert_eq!(
        sides,
        [
            [Some("My first"), Some("Their first")],
            [None, Some("Their third")]
        ]
    );

    let third = "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Their third\r\n";
    let first = |text| format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\r\n");
    let resolved = merged
        .render_resolved(
            &[ConflictResolution::TakeBoth, ConflictResolution::TakeTheirs],
            &[HeaderResolution::Custom("Title: Both".to_owned())],
        )
        .unwrap();
    let gap = "Second\r\n";
    let expected = ours
        .replace("Title: Mine", "Title: Both")
        .replace(
            &first("My first"),
            &(first("My first") + &first("Their first")),
        )
        .replace(gap, &format!("{gap}{third}"));
    assert_eq!(String::from_utf8(resolved).unwrap(), expected);

    let marked =
        String::from_utf8(merged.render_with_conflict_markers("main", "signs", 7)).unwrap();
    let conflict = format!(
        "<<<<<<< main\r\n{}=======\r\n{}>>>>>>> signs\r\n",
        first("My first"),
        first("Their first")
    );
    assert!(marked.contains(&conflict), "{marked}");
    assert!(marked.contains(&format!(
        "<<<<<<< main\r\n=======\r\n{third}>>>>>>> signs\r\n"
    )));
}

#[test]
fn lines_both_sides_added_at_one_place_are_ordered_by_start() {
    let second = "Dialogue: 0,0:00:03.00";
    let add = |lines: &[String]| BASE.replace(second, &format!("{}{second}", lines.concat()));
    let same = line(2, "Same");
    let (a, b, c) = (line(1, "Mine 1"), line(2, "Theirs 2"), line(3, "Mine 3"));
    let ours = add(&[a.clone(), same.clone(), c.clone()]);
    let theirs = add(&[same.clone(), b.clone()]);
    assert_eq!(clean(BASE, &ours, &theirs), add(&[a, same, b, c]));
}

#[test]
fn files_without_events_or_with_other_field_orders_are_merged_as_text() {
    let ours = BASE.replace("Third", "Mine");
    let theirs = BASE
        .replace("Layer, Start", "Marked, Start")
        .replace("First", "Theirs");
    let [base, ours_bytes, theirs_bytes] = [BASE, &ours, &theirs].map(str::as_bytes);
    assert!(merge_ass_three_way(base, ours_bytes, theirs_bytes).is_none());

    let without_events = BASE.replace("[Events]", "[Notes]");
    for (ours, theirs) in [(BASE, &*without_events), (&*without_events, BASE)] {
        assert!(merge_ass_three_way(base, ours.as_bytes(), theirs.as_bytes()).is_none());
    }

    let name = format!("ass-merge-{}", std::process::id());
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    let files = ["base", "ours", "theirs"].map(|name| folder.join(name));
    let run = |theirs: &str| {
        for (file, text) in files.iter().zip([BASE, &ours, theirs]) {
            fs::write(file, text).unwrap();
        }
        let is_clean = run_git_merge_driver(&files[0], &files[1], &files[2], 7, "main", "signs");
        (is_clean.unwrap(), fs::read_to_string(&files[1]).unwrap())
    };
    let both = theirs.replace("Third", "Mine");
    assert_eq!(run(&theirs), (true, both));
    let (is_clean, marked) = run(&theirs.replace("Third", "Other"));
    assert!(!is_clean);
    assert!(marked.contains("<<<<<<< main") && marked.contains(">>>>>>> signs"));
    assert_eq!(run("not\0text"), (false, ours.clone()));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_driver_merges_hss_files_by_block() {
    let block =
        |id: &str, text: &str| format!("\n@{id} 0:01.00 0:02.00\nstyle: Default\n> {text}\n");
    let file = |first: &str, second: &str| {
        let (first, second) = (block("k3m5x2qa", first), block("p7d4n2ce", second));
        format!("HikariSub Source 1\ntitle: One\n{first}{second}")
    };
    let name = format!("hss-merge-{}", std::process::id());
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    let files = ["base", "ours", "theirs"].map(|name| folder.join(name));
    let run = |sides: [&str; 3]| {
        for (file, text) in files.iter().zip(sides) {
            fs::write(file, text).unwrap();
        }
        let is_clean = run_git_merge_driver(&files[0], &files[1], &files[2], 7, "main", "signs");
        (is_clean.unwrap(), fs::read_to_string(&files[1]).unwrap())
    };
    let base = file("First", "Second");
    let (ours, theirs) = (file("Mine", "Second"), file("First", "Theirs"));
    assert_eq!(run([&base, &ours, &theirs]), (true, file("Mine", "Theirs")));
    assert_eq!(run(["", &ours, &ours]), (true, ours.clone()));

    let (is_clean, marked) = run([&base, &ours, &file("Other", "Theirs")]);
    assert!(!is_clean);
    let conflict = marked.split_once("<<<<<<< main\n").unwrap().1;
    let (conflict, after) = conflict.split_once(">>>>>>> signs\n").unwrap();
    assert!(conflict.contains("> Mine\n") && conflict.contains("> Other\n"));
    assert!(
        !conflict.contains("Theirs") && after.contains("> Theirs\n"),
        "{marked}"
    );

    let repeated = format!("{ours}{}", block("k3m5x2qa", "Again"));
    let (_, as_text) = run([&base, &repeated, &theirs]);
    assert!(
        as_text.contains("> Again\n") && as_text.contains("> Theirs\n"),
        "{as_text}"
    );
    fs::remove_dir_all(&folder).unwrap();
}
