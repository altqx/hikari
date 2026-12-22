use hikari_hss::{HssBlock, HssDocument, encode_hss, parse_hss};
use hikari_hss_mux::{ChaptersRefusal, chapters_of, set_chapters};
use hikari_matroska::mux::chapters::{ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet};

const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa
language: en

[style Default]
font: 72 Gandhi Sans

@aaaaaaaa 1 2
style: Default
> Hello

[edition eeeeeeee]
name: Main

[edition ffffffff]
name.ja: 別
hidden

# The song starts on the beat.
[chapter bbbbbbbb] 0:01:30.1970
name: Opening
name.ja: オープニング
x-cue: 4

[chapter cccccccc] 1:40
name: Verse
parent: bbbbbbbb

# Between the parts.

[chapter dddddddd] 3:00.013
name: Part A

[chapter gggggggg] 5
name: Other
parent: ffffffff

[template tttttttt]
class: line
body:
  first()
";

fn open(text: &str) -> HssDocument {
    parse_hss(text.as_bytes()).document
}

fn written(document: &HssDocument) -> String {
    String::from_utf8(encode_hss(document)).unwrap()
}

fn chapter(seconds: u64, title: &str) -> ChapterAtom {
    ChapterAtom {
        uid: None,
        start_ns: seconds * 1_000_000_000,
        end_ns: None,
        hidden: false,
        enabled: true,
        displays: vec![name("en", title)],
        children: Vec::new(),
    }
}

fn name(language: &str, title: &str) -> ChapterDisplay {
    ChapterDisplay {
        title: title.to_owned(),
        language_bcp47: language.to_owned(),
        language_legacy: None,
    }
}

fn without_uids(mut set: ChapterSet) -> ChapterSet {
    fn clear(atoms: &mut [ChapterAtom]) {
        for atom in atoms {
            atom.uid = None;
            clear(&mut atom.children);
        }
    }
    for edition in &mut set.editions {
        edition.uid = None;
        clear(&mut edition.atoms);
    }
    set
}

/// Ids that `before` doesn't have become `new1`, `new2` and so on.
fn with_named_new_ids(document: &HssDocument, before: &HssDocument) -> String {
    let known = before.id_index();
    let new = document
        .blocks
        .iter()
        .filter_map(HssBlock::id)
        .filter(|id| !known.contains_key(id));
    new.enumerate().fold(written(document), |text, (i, id)| {
        text.replace(id.as_str(), &format!("new{}", i + 1))
    })
}

#[test]
fn each_edit_writes_only_its_own_blocks_and_reads_back_the_same() {
    type Edit = fn(&mut ChapterSet);
    type Replaced = (&'static str, &'static str);
    type Case = (&'static str, Edit, &'static [Replaced]);
    let cases: &[Case] = &[
        ("nothing", |_| {}, &[]),
        (
            "a title",
            |set| set.editions[0].atoms[0].displays[0].title = "Intro".to_owned(),
            &[("0:01:30.1970\nname: Opening", "1:30.197\nname: Intro")],
        ),
        (
            "a start less than half a millisecond away",
            |set| set.editions[0].atoms[1].start_ns += 400_000,
            &[],
        ),
        (
            "an end, and both flags",
            |set| {
                let atom = &mut set.editions[0].atoms[1];
                atom.end_ns = Some(200_000_000_000);
                (atom.hidden, atom.enabled) = (true, false);
            },
            &[("Part A\n", "Part A\nend: 3:20\nhidden\ndisabled\n")],
        ),
        (
            "a nested chapter moved to the top level",
            |set| {
                let verse = set.editions[0].atoms[0].children.remove(0);
                set.editions[0].atoms.insert(1, verse);
            },
            &[("name: Verse\nparent: bbbbbbbb\n", "name: Verse\n")],
        ),
        (
            "new chapters between, nested and last",
            |set| {
                let atoms = &mut set.editions[0].atoms;
                atoms.insert(1, chapter(120, "Bridge"));
                atoms[0].children.push(chapter(110, "Chorus"));
                atoms.push(chapter(200, "Part B"));
            },
            &[
                (
                    "parent: bbbbbbbb\n",
                    "parent: bbbbbbbb\n\n[chapter new1] 1:50\nname: Chorus\nparent: bbbbbbbb\n\n[chapter new2] 2:00\nname: Bridge\n",
                ),
                (
                    "name: Part A\n",
                    "name: Part A\n\n[chapter new3] 3:20\nname: Part B\n",
                ),
            ],
        ),
        (
            "a removed chapter goes with its comment and its nested chapter",
            |set| {
                set.editions[0].atoms.remove(0);
            },
            &[(
                "# The song starts on the beat.\n[chapter bbbbbbbb] 0:01:30.1970\nname: Opening\nname.ja: オープニング\nx-cue: 4\n\n[chapter cccccccc] 1:40\nname: Verse\nparent: bbbbbbbb\n\n",
                "",
            )],
        ),
        (
            "another default edition",
            |set| {
                set.editions[0].default = false;
                set.editions[1].default = true;
            },
            &[
                ("name.ja: 別\n", "name.ja: 別\ndefault\n"),
                ("0:01:30.1970", "1:30.197"),
                (
                    "name.ja: オープニング\n",
                    "name.ja: オープニング\nparent: eeeeeeee\n",
                ),
                ("name: Part A\n", "name: Part A\nparent: eeeeeeee\n"),
            ],
        ),
        (
            "a new edition before the default one",
            |set| {
                set.editions.insert(
                    0,
                    ChapterEdition {
                        ordered: true,
                        atoms: vec![chapter(1, "Cut")],
                        ..ChapterEdition::default()
                    },
                );
            },
            &[
                (
                    "[edition eeeeeeee]\nname: Main\n",
                    "[edition new1]\nordered\n\n[edition eeeeeeee]\nname: Main\ndefault\n",
                ),
                (
                    "parent: ffffffff\n",
                    "parent: ffffffff\n\n[chapter new2] 1\nname: Cut\nparent: new1\n",
                ),
            ],
        ),
    ];
    let before = open(FILE);
    for (case, edit, changes) in cases {
        let mut wanted = chapters_of(&before);
        edit(&mut wanted);
        let mut document = before.clone();
        set_chapters(&mut document, &wanted).unwrap_or_else(|e| panic!("{case}: {e:?}"));
        let expected = changes.iter().fold(FILE.to_owned(), |text, (from, to)| {
            assert_eq!(text.matches(from).count(), 1, "{case}: {from:?}");
            text.replacen(from, to, 1)
        });
        assert_eq!(with_named_new_ids(&document, &before), expected, "{case}");

        let read = chapters_of(&open(&written(&document)));
        assert_eq!(read, chapters_of(&document), "{case}");
        let mut wanted = without_uids(wanted);
        for edition in &mut wanted.editions {
            for atom in &mut edition.atoms {
                atom.start_ns -= atom.start_ns % 1_000_000;
            }
        }
        assert_eq!(without_uids(read), wanted, "{case}");
    }
}

#[test]
fn chapters_of_one_plain_edition_need_no_edition_block() {
    let mut document = open("HikariSub Source 1\nseed: q4m7d2xa\n");
    let imported = |uid| ChapterSet {
        editions: vec![ChapterEdition {
            default: true,
            atoms: vec![
                ChapterAtom {
                    uid,
                    displays: vec![name("ja", "本編"), name("und", "Main")],
                    ..chapter(1, "")
                },
                chapter(2, "Second"),
            ],
            ..ChapterEdition::default()
        }],
    };
    set_chapters(&mut document, &imported(Some(7))).unwrap();
    let before = open("HikariSub Source 1\nseed: q4m7d2xa\n");
    assert_eq!(
        with_named_new_ids(&document, &before),
        "HikariSub Source 1\nseed: q4m7d2xa\n\n[chapter new1] 1\nname: Main\nname.ja: 本編\n\n[chapter new2] 2\nname.en: Second\n"
    );

    set_chapters(&mut document, &ChapterSet::default()).unwrap();
    assert_eq!(written(&document), "HikariSub Source 1\nseed: q4m7d2xa\n");

    let mut document = open(FILE);
    set_chapters(&mut document, &imported(None)).unwrap();
    let text = written(&document);
    assert!(!text.contains("[edition"), "{text}");
    assert_eq!(chapters_of(&document).editions[0].atoms.len(), 2, "{text}");
}

#[test]
fn chapters_above_their_edition_stay_there() {
    let text = "HikariSub Source 1
seed: q4m7d2xa

[chapter bbbbbbbb] 1

[chapter cccccccc] 2

[note nnnnnnnn] 3
> A note

[edition eeeeeeee]
name: Main

[edition ffffffff]
name: Other
";
    let mut document = open(text);
    let mut set = chapters_of(&document);
    set.editions[0].atoms.remove(0);
    set.editions[1].displays[0].title = "Extra".to_owned();
    set_chapters(&mut document, &set).unwrap();
    assert_eq!(
        written(&document),
        text.replace("[chapter bbbbbbbb] 1\n\n", "")
            .replace("Other", "Extra")
    );
}

#[test]
fn parents_that_lead_nowhere_give_the_default_edition() {
    let mut text = "HikariSub Source 1
seed: q4m7d2xa

[chapter aaaaaaaa] 1
parent: bbbbbbbb

[chapter bbbbbbbb] 2
parent: aaaaaaaa

[chapter cccccccc] 3
parent: bbbbbbbb

[chapter dddddddd] 4
parent: zzzzzzzz
"
    .to_owned();
    let document = open(&text);
    let set = chapters_of(&document);
    let starts = |atoms: &[ChapterAtom]| -> Vec<u64> {
        atoms.iter().map(|a| a.start_ns / 1_000_000_000).collect()
    };
    assert_eq!(set.editions.len(), 1);
    assert_eq!(starts(&set.editions[0].atoms), [1, 2, 4]);
    assert_eq!(starts(&set.editions[0].atoms[1].children), [3]);
    let mut same = document.clone();
    set_chapters(&mut same, &set).unwrap();
    assert_eq!(written(&same), text);

    let id = |n: usize| {
        let letters = [n / 676, n / 26 % 26, n % 26];
        let letters = letters.map(|d| char::from(b'a' + u8::try_from(d).unwrap()));
        format!("nnnnn{}", String::from_iter(letters))
    };
    for n in 1..5_000 {
        text += &format!("\n[chapter {}] 9\nparent: {}\n", id(n), id(n - 1));
    }
    let deep = chapters_of(&open(&text));
    fn count(atoms: &[ChapterAtom]) -> usize {
        atoms.iter().map(|a| 1 + count(&a.children)).sum()
    }
    assert_eq!(count(&deep.editions[0].atoms), 4 + 4_999);
}

#[test]
fn chapters_the_file_cant_hold_are_refused_by_name() {
    type Edit = fn(&mut ChapterSet);
    let part_a = |name: &str| ChaptersRefusal::ChapterNotKept {
        name: Some(name.to_owned()),
        start_ns: 180_013_000_000,
    };
    let cases: [(Edit, ChaptersRefusal); 4] = [
        (
            |set| {
                let names = &mut set.editions[0].atoms[1].displays;
                names.extend([name("ja", "一"), name("ja", "二")]);
            },
            part_a("Part A"),
        ),
        (
            |set| set.editions[0].atoms[1].displays[0].title = "Part\nhidden".to_owned(),
            part_a("Part\nhidden"),
        ),
        (
            |set| set.editions[0].atoms[1].displays = vec![name("en us", "Part A")],
            part_a("Part A"),
        ),
        (
            |set| set.editions[0].displays[0].title = "a\n\n[style b]".to_owned(),
            ChaptersRefusal::EditionNotKept {
                name: Some("a\n\n[style b]".to_owned()),
            },
        ),
    ];
    for (edit, refusal) in cases {
        let mut document = open(FILE);
        let mut set = chapters_of(&document);
        edit(&mut set);
        assert_eq!(set_chapters(&mut document, &set), Err(refusal));
        assert_eq!(written(&document), FILE);
    }

    let mut newer = open(&FILE.replace("Source 1", "Source 9"));
    assert_eq!(
        set_chapters(&mut newer, &ChapterSet::default()),
        Err(ChaptersRefusal::ReadOnly)
    );
}
