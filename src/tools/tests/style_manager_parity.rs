use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_subtitle::StyleValues;
use hikari_tools::srv3_options::{
    SRV3_BEVEL, SRV3_GLOW, Srv3StyleOptions, set_srv3_style_options, srv3_style_options,
};
use hikari_tools::style_manager::{
    ClashAction, ClashChoice, ClashChoices, PluginCatalog, Replace, StyleCatalogs, StyleEdit,
    StyleList, StyleMove, Tier, TieredName, clean_document_styles, commit_style, compare_styles,
    copy_style_changes, default_style, document_styles, free_style_name, free_style_name_in,
    move_styles, names_of, new_style_name, read_catalog, set_document_styles, sort_styles,
    style_field, transfer_styles, transfer_styles_with_choices, write_catalog,
};

const SCRIPT: &str = "\
[Script Info]
TLMode Style: TLmode

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Verdana,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1
Style: Unused,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: TLmode,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,b
";

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).expect("utf8")
}

fn named(name: &str, font: &str) -> StyleValues {
    let mut s = default_style(name.as_bytes().to_vec());
    s.fontname = font.as_bytes().to_vec();
    s
}

fn named_arial(name: &str) -> StyleValues {
    named(name, "Arial")
}

fn names(list: &[StyleValues]) -> Vec<Vec<u8>> {
    list.iter().map(|s| s.name.clone()).collect()
}

fn vecs(items: &[&str]) -> Vec<Vec<u8>> {
    items.iter().map(|s| s.as_bytes().to_vec()).collect()
}

struct TierDirs {
    root: PathBuf,
    mine: PathBuf,
    project: PathBuf,
}

impl TierDirs {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-style-tiers-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mine = root.join("user").join("catalogs");
        let project = root.join("show").join(".hikari").join("catalogs");
        fs::create_dir_all(&mine).expect("mkdir mine");
        Self {
            root,
            mine,
            project,
        }
    }

    fn write(&self, dir: &Path, name: &str, styles: &[StyleValues]) {
        fs::create_dir_all(dir).expect("mkdir");
        fs::write(dir.join(format!("{name}.sty")), write_catalog(styles)).expect("write");
    }
}

impl Drop for TierDirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

// parity: StyleLists.CompareAndCopyChanges
#[test]
fn compare_and_copy_changes() {
    let a = named_arial("A");
    let mut b = named("B", "Times");
    b.bold = true;
    b.margin_left = b"40".to_vec();
    assert_eq!(
        compare_styles(&a, &b),
        style_field::FONT_NAME | style_field::BOLD | style_field::MARGIN_LEFT
    );
    let c = copy_style_changes(a, &b, style_field::BOLD);
    assert!(c.bold);
    assert_eq!(c.fontname, b"Arial");
    assert_eq!(c.name, b"A");
}

// parity: StyleLists.NewNamesTransferMoveAndSort
#[test]
fn new_names_transfer_move_and_sort() {
    let list = vec![
        named_arial("New Style"),
        named_arial("New Style1"),
        named_arial("B"),
    ];
    assert_eq!(new_style_name(&list, b"New Style"), b"New Style2");
    assert_eq!(new_style_name(&[], b"New Style"), b"New Style");

    let mut into = vec![named_arial("B"), named_arial("C")];
    let mut asked = Vec::new();
    let rows = transfer_styles(
        &mut into,
        &[named("B", "Times"), named_arial("A"), named("C", "Times")],
        |n| {
            asked.push(n.to_vec());
            if asked.len() == 1 {
                Replace::Yes
            } else {
                Replace::No
            }
        },
        true,
    );
    assert_eq!(asked, vecs(&["B", "C"]));
    assert_eq!(rows, vec![0, 2]);
    assert_eq!(into[0].fontname, b"Times");
    assert_eq!(into[1].fontname, b"Arial");

    let mut stop = vec![named_arial("B")];
    let mut load_list = vec![named_arial("B")];
    transfer_styles(
        &mut stop,
        &[named_arial("B"), named_arial("D")],
        |_| Replace::Cancel,
        true,
    );
    transfer_styles(
        &mut load_list,
        &[named_arial("B"), named_arial("D")],
        |_| Replace::Cancel,
        false,
    );
    assert_eq!(names(&stop), vecs(&["B"]));
    assert_eq!(names(&load_list), vecs(&["B", "D"]));

    let mut m = vec![
        named_arial("a"),
        named_arial("b"),
        named_arial("c"),
        named_arial("d"),
    ];
    assert_eq!(
        move_styles(&mut m, vec![1, 3], StyleMove::ToStart),
        vec![0, 1]
    );
    assert_eq!(names(&m), vecs(&["b", "d", "a", "c"]));
    assert_eq!(move_styles(&mut m, vec![0, 1], StyleMove::Up), vec![0, 1]);
    assert_eq!(move_styles(&mut m, vec![0, 2], StyleMove::Down), vec![1, 3]);
    assert_eq!(names(&m), vecs(&["d", "b", "c", "a"]));
    sort_styles(&mut m, None);
    assert_eq!(names(&m), vecs(&["a", "b", "c", "d"]));

    let mut e = vec![
        named_arial("a"),
        named_arial("b"),
        named_arial("c"),
        named_arial("d"),
        named_arial("e"),
    ];
    assert_eq!(
        move_styles(&mut e, vec![0, 2, 3], StyleMove::Up),
        vec![0, 1, 2]
    );
    assert_eq!(names(&e), vecs(&["a", "c", "d", "b", "e"]));
    assert_eq!(
        move_styles(&mut e, vec![1, 4], StyleMove::ToEnd),
        vec![3, 4]
    );
    assert_eq!(names(&e), vecs(&["a", "d", "b", "c", "e"]));
}

// parity: StyleLists.MovingAllOfALargeListIsLinear
#[test]
fn moving_all_of_a_large_list_is_linear() {
    let mut big: StyleList = (0..200_000)
        .map(|i| StyleValues {
            name: format!("s{i}").into_bytes(),
            ..StyleValues::default()
        })
        .collect();
    let all: Vec<usize> = (0..big.len()).collect();
    let start = Instant::now();
    for dir in [
        StyleMove::Up,
        StyleMove::Down,
        StyleMove::ToStart,
        StyleMove::ToEnd,
    ] {
        assert_eq!(move_styles(&mut big, all.clone(), dir), all);
    }
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(big.first().unwrap().name, b"s0");
    assert_eq!(big.last().unwrap().name, b"s199999");
}

// parity: StyleLists.TransferWithClashChoices
#[test]
fn transfer_with_clash_choices() {
    let mut into = vec![
        named_arial("A"),
        named_arial("B"),
        named_arial("C"),
        named_arial("B (2)"),
    ];
    let choices: ClashChoices = BTreeMap::from([
        (
            (b"A".to_vec(), 0),
            ClashChoice {
                action: ClashAction::Replace,
                new_name: Vec::new(),
            },
        ),
        (
            (b"B".to_vec(), 0),
            ClashChoice {
                action: ClashAction::Rename,
                new_name: b"B (2)".to_vec(),
            },
        ),
        (
            (b"C".to_vec(), 0),
            ClashChoice {
                action: ClashAction::Skip,
                new_name: Vec::new(),
            },
        ),
    ]);
    let rows = transfer_styles_with_choices(
        &mut into,
        &[
            named("A", "Times"),
            named("B", "Times"),
            named("C", "Times"),
            named_arial("D"),
            named("E", "Times"),
        ],
        &choices,
    );
    assert_eq!(
        names(&into),
        vecs(&["A", "B", "C", "B (2)", "B (2) (2)", "D", "E"])
    );
    assert_eq!(rows, vec![0, 4, 5, 6]);
    assert_eq!(into[0].fontname, b"Times");
    assert_eq!(into[2].fontname, b"Arial");
    assert_eq!(into[4].fontname, b"Times");

    let mut kept = vec![named_arial("A")];
    assert!(
        transfer_styles_with_choices(&mut kept, &[named("A", "Times")], &ClashChoices::new())
            .is_empty()
    );
    assert_eq!(kept[0].fontname, b"Arial");
    assert_eq!(
        free_style_name(&[named_arial("X"), named_arial("X (2)")], b"X"),
        b"X (3)"
    );

    let mut apart = vec![named_arial("X")];
    let apart_rows = transfer_styles_with_choices(
        &mut apart,
        &[named("X", "One"), named("X", "Two"), named("X", "Three")],
        &BTreeMap::from([
            (
                (b"X".to_vec(), 0),
                ClashChoice {
                    action: ClashAction::Rename,
                    new_name: b"Y".to_vec(),
                },
            ),
            (
                (b"X".to_vec(), 1),
                ClashChoice {
                    action: ClashAction::Skip,
                    new_name: Vec::new(),
                },
            ),
            (
                (b"X".to_vec(), 2),
                ClashChoice {
                    action: ClashAction::Replace,
                    new_name: Vec::new(),
                },
            ),
        ]),
    );
    assert_eq!(names(&apart), vecs(&["X", "Y"]));
    assert_eq!(apart[0].fontname, b"Three");
    assert_eq!(apart[1].fontname, b"One");
    assert_eq!(apart_rows, vec![1, 0]);

    let mut onto = vec![named_arial("A")];
    transfer_styles_with_choices(
        &mut onto,
        &[named("A", "Times"), named_arial("B")],
        &BTreeMap::from([(
            (b"A".to_vec(), 0),
            ClashChoice {
                action: ClashAction::Rename,
                new_name: b"B".to_vec(),
            },
        )]),
    );
    assert_eq!(names(&onto), vecs(&["A", "B (2)", "B"]));

    let pair = BTreeMap::from([
        (
            (b"A".to_vec(), 0),
            ClashChoice {
                action: ClashAction::Replace,
                new_name: Vec::new(),
            },
        ),
        (
            (b"A".to_vec(), 1),
            ClashChoice {
                action: ClashAction::Rename,
                new_name: b"A2".to_vec(),
            },
        ),
    ]);
    let mut without = vec![named_arial("Z")];
    transfer_styles_with_choices(&mut without, &[named("A", "One"), named("A", "Two")], &pair);
    assert_eq!(names(&without), vecs(&["Z", "A", "A2"]));
    assert_eq!(without[1].fontname, b"One");
    assert_eq!(without[2].fontname, b"Two");
}

// parity: StyleLists.FreeNamesForAHostileListAreFound
#[test]
fn free_names_for_a_hostile_list_are_found() {
    const COUNT: usize = 3_000;
    let mut into = vec![named_arial("X")];
    for i in 2..=COUNT {
        into.push(named_arial(&format!("X ({i})")));
    }
    let styles: StyleList = (0..COUNT).map(|_| named("X", "Times")).collect();
    let taken = names_of(&into);
    assert_eq!(free_style_name_in(&taken, b"X"), b"X (3001)");
    let renames: ClashChoices = (0..COUNT)
        .map(|i| {
            (
                (b"X".to_vec(), i),
                ClashChoice {
                    action: ClashAction::Rename,
                    new_name: b"X".to_vec(),
                },
            )
        })
        .collect();
    let rows = transfer_styles_with_choices(&mut into, &styles, &renames);
    assert_eq!(rows.len(), COUNT);
    assert_eq!(into.last().unwrap().name, b"X (6000)");
    assert_eq!(names_of(&into).len(), into.len());
}

// parity: StyleLists.CommitRefusesTakenNamesAndAppliesMultiEdit
#[test]
fn commit_refuses_taken_names_and_applies_multi_edit() {
    let mut l = vec![named_arial("A"), named_arial("B"), named_arial("C")];
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: None,
                style: named_arial("B"),
                old_name: b"B".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Err(b"B".to_vec())
    );
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: Some(0),
                style: named_arial("B"),
                old_name: b"A".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Err(b"B".to_vec())
    );
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: Some(0),
                style: named_arial("Z"),
                old_name: b"A".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Ok(0)
    );
    assert_eq!(names(&l), vecs(&["Z", "B", "C"]));
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: None,
                style: named_arial("New"),
                old_name: b"New".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Ok(3)
    );
    let mut bold = named_arial("B");
    bold.bold = true;
    bold.fontname = b"Times".to_vec();
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: Some(1),
                style: bold,
                old_name: b"B".to_vec(),
                selected: vec![1, 2],
                fields: style_field::BOLD,
            }
        ),
        Ok(1)
    );
    assert!(l[2].bold);
    assert_eq!(l[2].fontname, b"Arial");
    assert_eq!(l[1].fontname, b"Times");
}

// parity: StyleLists.CommitEditsTheOpenedCopyOfARepeatedName
#[test]
fn commit_edits_the_opened_copy_of_a_repeated_name() {
    let mut l = vec![
        named("Dup", "First"),
        named_arial("Mid"),
        named("Dup", "Last"),
    ];
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: Some(0),
                style: named("Dup", "Edited"),
                old_name: b"Dup".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Ok(0)
    );
    assert_eq!(l[0].fontname, b"Edited");
    assert_eq!(l[2].fontname, b"Last");
    assert_eq!(
        commit_style(
            &mut l,
            &StyleEdit {
                row: Some(1),
                style: named("Dup", "Again"),
                old_name: b"Dup".to_vec(),
                selected: Vec::new(),
                fields: 0,
            }
        ),
        Ok(2)
    );
    assert_eq!(l[1].name, b"Mid");
    assert_eq!(l[2].fontname, b"Again");
}

// parity: DocumentStyles.EditsKeepUntouchedStylesAndRenameLines
#[test]
fn edits_keep_untouched_styles_and_rename_lines() {
    let mut session = DocumentSession::new(load(SCRIPT), false);
    let mut styles = document_styles(&session).expect("styles");
    assert_eq!(styles.len(), 4);
    styles[1].name = b"Title".to_vec();
    styles[1].fontsize = b"36".to_vec();
    styles[..2].rotate_left(1);
    set_document_styles(
        &mut session,
        &styles,
        &[Some(1), Some(0), Some(2), Some(3)],
        Some((b"Sign".to_vec(), b"Title".to_vec())),
        None,
    )
    .expect("set");
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Style editing"
    );
    assert_eq!(session.document().lines().nth(1).unwrap().style, b"Title");
    let file = saved(session.document());
    assert!(
        file.contains(
            "Style: Title,Verdana,36,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\
             Style: Default,Arial,20,"
        ),
        "{file}"
    );
    let steps = session.history_size();
    let current = document_styles(&session).expect("styles");
    set_document_styles(
        &mut session,
        &current,
        &[Some(0), Some(1), Some(2), Some(3)],
        None,
        None,
    )
    .expect("noop");
    assert_eq!(session.history_size(), steps);

    let mut more = document_styles(&session).expect("styles");
    more.push(named_arial("Extra"));
    set_document_styles(
        &mut session,
        &more,
        &[Some(0), Some(1), Some(2), Some(3), None],
        None,
        None,
    )
    .expect("add");
    assert!(
        saved(session.document()).contains(
            "Style: TLmode,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\nStyle: Extra,Arial,40,"
        )
    );
}

// parity: DocumentStyles.Srv3OptionsFollowRenamesDeletionsAndCopies
#[test]
fn srv3_options_follow_renames_deletions_and_copies() {
    let mut session = DocumentSession::new(load(SCRIPT), false);
    let options = vec![
        Srv3StyleOptions {
            style: b"Default".to_vec(),
            shadows: SRV3_GLOW,
            ..Srv3StyleOptions::default()
        },
        Srv3StyleOptions {
            style: b"Sign".to_vec(),
            karaoke: true,
            current_word_text: Some(0xFF0000),
            ..Srv3StyleOptions::default()
        },
        Srv3StyleOptions {
            style: b"Elsewhere".to_vec(),
            shadows: SRV3_BEVEL,
            ..Srv3StyleOptions::default()
        },
    ];
    let expected_revision = session.revision();
    let opts_clone = options.clone();
    session
        .run(Command {
            name: b"options".to_vec(),
            expected_revision,
            touches: BTreeSet::new(),
            keep_groups: false,
            apply: move |d: &mut SubtitleDocument| set_srv3_style_options(d, &opts_clone),
        })
        .expect("set options");

    let mut styles = document_styles(&session).expect("styles");
    styles[1].name = b"Title".to_vec();
    styles.remove(0);
    set_document_styles(
        &mut session,
        &styles,
        &[Some(1), Some(2), Some(3)],
        Some((b"Sign".to_vec(), b"Title".to_vec())),
        None,
    )
    .expect("rename");
    assert_eq!(
        srv3_style_options(session.document()),
        vec![
            Srv3StyleOptions {
                style: b"Title".to_vec(),
                karaoke: true,
                current_word_text: Some(0xFF0000),
                ..Srv3StyleOptions::default()
            },
            Srv3StyleOptions {
                style: b"Elsewhere".to_vec(),
                shadows: SRV3_BEVEL,
                ..Srv3StyleOptions::default()
            },
        ]
    );

    let mut copied = document_styles(&session).expect("styles");
    let mut dup = copied[0].clone();
    dup.name = b"Copy of Title".to_vec();
    copied.push(dup);
    set_document_styles(
        &mut session,
        &copied,
        &[Some(0), Some(1), Some(2), None],
        None,
        Some((b"Title".to_vec(), b"Copy of Title".to_vec())),
    )
    .expect("copy");
    assert_eq!(
        srv3_style_options(session.document()),
        vec![
            Srv3StyleOptions {
                style: b"Title".to_vec(),
                karaoke: true,
                current_word_text: Some(0xFF0000),
                ..Srv3StyleOptions::default()
            },
            Srv3StyleOptions {
                style: b"Copy of Title".to_vec(),
                karaoke: true,
                current_word_text: Some(0xFF0000),
                ..Srv3StyleOptions::default()
            },
            Srv3StyleOptions {
                style: b"Elsewhere".to_vec(),
                shadows: SRV3_BEVEL,
                ..Srv3StyleOptions::default()
            },
        ]
    );

    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(srv3_style_options(session.document()), options);
}

// parity: DocumentStyles.CleanKeepsUsedAndTheTranslationStyle
#[test]
fn clean_keeps_used_and_the_translation_style() {
    let mut session = DocumentSession::new(load(SCRIPT), false);
    let r = clean_document_styles(&mut session).expect("clean");
    assert_eq!(r.used, vecs(&["Default", "Sign", "TLmode"]));
    assert_eq!(r.deleted, vecs(&["Unused"]));
    assert_eq!(document_styles(&session).unwrap().len(), 3);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Style editing"
    );
}

// parity: StyleCatalogFiles.LegacyFormatAndCatalogs
#[test]
fn legacy_format_and_catalogs() {
    let bytes = write_catalog(&[named_arial("A")]);
    assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
    assert_eq!(
        &bytes[3..],
        b"Style: A,Arial,40,&H00FFFFFF,&H00000000,&H00FF0000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\r\n"
    );
    let mut extended = bytes;
    extended.extend_from_slice(
        b"Comment\nStyle: B,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1",
    );
    assert_eq!(names(&read_catalog(&extended)), vecs(&["A", "B"]));

    let dirs = TierDirs::new("legacy");
    {
        let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
        assert_eq!(catalogs.names(), vecs(&["Default"]));
        assert_eq!(catalogs.styles().len(), 1);
        assert_eq!(catalogs.styles()[0].fontsize, b"30");
        assert!(catalogs.create(b"Show".to_vec(), Tier::Mine));
        catalogs.styles_mut().push(named_arial("Title"));
        assert!(catalogs.choose(b"Default"));
        assert!(!catalogs.remove(b"Default"));
    }
    let mut again = StyleCatalogs::new(dirs.mine.clone());
    assert_eq!(again.names(), vecs(&["Default", "Show"]));
    assert_eq!(again.find(b"Show", b"Title").unwrap().name, b"Title");
    assert!(again.find(b"Show", b"Missing").is_none());
    assert!(again.find(b"Nope", b"Title").is_none());
    assert_eq!(again.current(), b"Default");
    assert!(again.choose(b"Show"));
    assert_eq!(names(again.styles()), vecs(&["Title"]));
    assert!(again.remove(b"Show"));
    assert_eq!(again.current(), b"Default");
    assert!(!dirs.mine.join("Show.sty").exists());
}

// parity: StyleCatalogTiers.NewCataloguesAreListedAfterTheOnesRead
#[test]
fn new_catalogues_are_listed_after_the_ones_read() {
    let dirs = TierDirs::new("new-order");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.project, "Ads", &[named_arial("Project ads")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    assert!(catalogs.create(b"Conv".to_vec(), Tier::Mine));
    assert_eq!(catalogs.names(), vecs(&["Default", "Conv"]));
    catalogs.set_project_directory(dirs.project.clone());
    assert_eq!(catalogs.names(), vecs(&["Default", "Conv", "Ads"]));
}

// parity: StyleCatalogTiers.TheProjectsCopyHidesMineByName
#[test]
fn the_projects_copy_hides_mine_by_name() {
    let dirs = TierDirs::new("hides");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.mine, "Show", &[named_arial("Mine show")]);
    dirs.write(&dirs.mine, "Solo", &[named_arial("Mine solo")]);
    dirs.write(&dirs.project, "Show", &[named_arial("Project show")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    assert_eq!(
        catalogs.rows(),
        vec![
            TieredName {
                name: b"Default".to_vec(),
                tier: Tier::Mine,
                hidden: false
            },
            TieredName {
                name: b"Show".to_vec(),
                tier: Tier::Mine,
                hidden: false
            },
            TieredName {
                name: b"Solo".to_vec(),
                tier: Tier::Mine,
                hidden: false
            },
        ]
    );
    catalogs.set_project_directory(dirs.project.clone());
    assert_eq!(
        catalogs.rows(),
        vec![
            TieredName {
                name: b"Show".to_vec(),
                tier: Tier::Project,
                hidden: false
            },
            TieredName {
                name: b"Default".to_vec(),
                tier: Tier::Mine,
                hidden: false
            },
            TieredName {
                name: b"Show".to_vec(),
                tier: Tier::Mine,
                hidden: true
            },
            TieredName {
                name: b"Solo".to_vec(),
                tier: Tier::Mine,
                hidden: false
            },
        ]
    );
    assert_eq!(catalogs.names(), vecs(&["Default", "Show", "Solo"]));
    assert_eq!(
        catalogs.find(b"Show", b"Project show").unwrap().name,
        b"Project show"
    );
    assert!(catalogs.find(b"Show", b"Mine show").is_none());
    assert!(catalogs.choose(b"Show"));
    assert_eq!(catalogs.current_tier(), Tier::Project);
    assert!(!catalogs.read_only());

    assert!(catalogs.choose_in(b"Show", Tier::Mine));
    assert!(catalogs.read_only());
    assert_eq!(names(catalogs.styles()), vecs(&["Mine show"]));
    catalogs.styles_mut().push(named_arial("Never written"));
    catalogs.mark_changed();
    assert!(catalogs.choose(b"Default"));
    assert_eq!(
        names(&catalogs.list_in(b"Show", Tier::Mine).unwrap()),
        vecs(&["Mine show"])
    );
    assert!(!catalogs.create(b"Show".to_vec(), Tier::Mine));

    catalogs.set_project_directory(PathBuf::new());
    assert_eq!(
        catalogs.find(b"Show", b"Mine show").unwrap().name,
        b"Mine show"
    );
}

// parity: StyleCatalogTiers.APluginsCatalogueIsReadOnlyAndCopiesIntoMine
#[test]
fn a_plugins_catalogue_is_read_only_and_copies_into_mine() {
    let dirs = TierDirs::new("plugin");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.mine, "Signs (Kit)", &[named_arial("Mine sign")]);
    let pack = dirs
        .root
        .join("plugins")
        .join("com.example.kit")
        .join("styles");
    dirs.write(
        &pack,
        "signs",
        &[named_arial("Sign"), named_arial("Sign alt")],
    );
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_plugin_catalogs(vec![PluginCatalog {
        name: b"Signs (Kit)".to_vec(),
        file: pack.join("signs.sty"),
    }]);
    assert!(!catalogs.choose_plugin(b"Other (Kit)"));
    assert!(catalogs.choose_plugin(b"Signs (Kit)"));
    assert!(catalogs.from_plugin());
    assert!(catalogs.read_only());
    assert_eq!(names(catalogs.styles()), vecs(&["Sign", "Sign alt"]));
    assert_eq!(
        names(&catalogs.list_in(b"Signs (Kit)", Tier::Mine).unwrap()),
        vecs(&["Mine sign"])
    );

    catalogs.styles_mut().push(named_arial("Never written"));
    catalogs.mark_changed();
    assert!(catalogs.save());
    let on_disk = fs::read(pack.join("signs.sty")).expect("read");
    assert_eq!(names(&read_catalog(&on_disk)), vecs(&["Sign", "Sign alt"]));

    assert!(catalogs.choose_plugin(b"Signs (Kit)"));
    assert_eq!(
        catalogs.copy_plugin_to_mine(),
        Some(b"Signs (Kit) (2)".to_vec())
    );
    assert!(!catalogs.from_plugin());
    assert!(!catalogs.read_only());
    assert_eq!(catalogs.current(), b"Signs (Kit) (2)");
    assert_eq!(names(catalogs.styles()), vecs(&["Sign", "Sign alt"]));
    assert_eq!(catalogs.copy_plugin_to_mine(), None);
}

// parity: StyleCatalogTiers.ThePluginCatalogueShownGoesWithItsPlugin
#[test]
fn the_plugin_catalogue_shown_goes_with_its_plugin() {
    let dirs = TierDirs::new("plugin-gone");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.root, "pack", &[named_arial("Sign")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_plugin_catalogs(vec![PluginCatalog {
        name: b"Signs (Kit)".to_vec(),
        file: dirs.root.join("pack.sty"),
    }]);
    assert!(catalogs.choose_plugin(b"Signs (Kit)"));
    catalogs.set_plugin_catalogs(Vec::new());
    assert!(!catalogs.from_plugin());
    assert_eq!(catalogs.current(), b"Default");
    assert_eq!(names(catalogs.styles()), vecs(&["Mine default"]));
}

// parity: StyleCatalogTiers.OpeningAProjectAddsNoFilesAndSavingMakesTheFolder
#[test]
fn opening_a_project_adds_no_files_and_saving_makes_the_folder() {
    let dirs = TierDirs::new("project-lazy");
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_project_directory(dirs.project.clone());
    assert!(!dirs.project.exists());
    assert!(catalogs.names_in_tier(Tier::Project).is_empty());
    assert!(catalogs.create(b"Signs".to_vec(), Tier::Project));
    catalogs.styles_mut().push(named_arial("Sign"));
    assert!(catalogs.save());
    assert!(dirs.project.join("Signs.sty").exists());
    assert!(!dirs.mine.join("Signs.sty").exists());

    let mut none = StyleCatalogs::new(dirs.mine.clone());
    assert!(!none.create(b"Signs".to_vec(), Tier::Project));
}

// parity: StyleCatalogTiers.CopyAndMoveGoBothWays
#[test]
fn copy_and_move_go_both_ways() {
    let dirs = TierDirs::new("copy-move");
    dirs.write(&dirs.mine, "Default", &[named_arial("D")]);
    dirs.write(&dirs.mine, "Show", &[named_arial("Mine show")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_project_directory(dirs.project.clone());

    assert_eq!(
        catalogs.copy(b"Show", Tier::Mine, &ClashChoice::default()),
        Some(b"Show".to_vec())
    );
    assert_eq!(
        catalogs.find(b"Show", b"Mine show").unwrap().name,
        b"Mine show"
    );
    assert!(dirs.mine.join("Show.sty").exists());
    assert!(dirs.project.join("Show.sty").exists());

    assert!(catalogs.create(b"Typeset".to_vec(), Tier::Project));
    catalogs.styles_mut().push(named_arial("Logo"));
    assert_eq!(
        catalogs.move_catalog(b"Typeset", Tier::Project, &ClashChoice::default()),
        Some(b"Typeset".to_vec())
    );
    assert!(!dirs.project.join("Typeset.sty").exists());
    assert_eq!(catalogs.current(), b"Typeset");
    assert_eq!(catalogs.current_tier(), Tier::Mine);
    assert_eq!(names(catalogs.styles()), vecs(&["Logo"]));

    assert_eq!(
        catalogs.move_catalog(b"Typeset", Tier::Mine, &ClashChoice::default()),
        Some(b"Typeset".to_vec())
    );
    assert!(!dirs.mine.join("Typeset.sty").exists());
    assert_eq!(catalogs.current_tier(), Tier::Project);

    assert_eq!(
        catalogs.move_catalog(b"Default", Tier::Mine, &ClashChoice::default()),
        Some(b"Default".to_vec())
    );
    assert!(dirs.mine.join("Default.sty").exists());
}

// parity: StyleCatalogTiers.ClashesReplaceRenameOrSkip
#[test]
fn clashes_replace_rename_or_skip() {
    let dirs = TierDirs::new("clashes");
    dirs.write(&dirs.mine, "Default", &[named_arial("D")]);
    dirs.write(&dirs.mine, "Show", &[named_arial("Mine show")]);
    dirs.write(&dirs.project, "Show", &[named_arial("Project show")]);
    dirs.write(&dirs.project, "Show copy", &[named_arial("Taken")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_project_directory(dirs.project.clone());

    assert_eq!(
        catalogs.copy(
            b"Show",
            Tier::Mine,
            &ClashChoice {
                action: ClashAction::Skip,
                new_name: Vec::new()
            }
        ),
        None
    );
    assert_eq!(
        catalogs.find(b"Show", b"Project show").unwrap().name,
        b"Project show"
    );
    assert_eq!(
        catalogs.copy(
            b"Show",
            Tier::Mine,
            &ClashChoice {
                action: ClashAction::Rename,
                new_name: b"Show copy".to_vec()
            }
        ),
        Some(b"Show copy (2)".to_vec())
    );
    assert_eq!(
        names(&catalogs.list_in(b"Show copy (2)", Tier::Project).unwrap()),
        vecs(&["Mine show"])
    );
    assert_eq!(
        catalogs.copy(
            b"Show",
            Tier::Mine,
            &ClashChoice {
                action: ClashAction::Replace,
                new_name: Vec::new()
            }
        ),
        Some(b"Show".to_vec())
    );
    assert_eq!(
        names(&catalogs.list_in(b"Show", Tier::Project).unwrap()),
        vecs(&["Mine show"])
    );
}

// parity: StyleCatalogTiers.RemovingTheProjectsCopyShowsMineAgain
#[test]
fn removing_the_projects_copy_shows_mine_again() {
    let dirs = TierDirs::new("remove-project");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.project, "Default", &[named_arial("Project default")]);
    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_project_directory(dirs.project.clone());
    assert_eq!(catalogs.current_tier(), Tier::Project);
    assert!(!catalogs.remove_in(b"Default", Tier::Mine));
    assert!(catalogs.remove_in(b"Default", Tier::Project));
    assert_eq!(catalogs.current(), b"Default");
    assert_eq!(catalogs.current_tier(), Tier::Mine);
    assert_eq!(names(catalogs.styles()), vecs(&["Mine default"]));
}

#[test]
fn rejects_unsafe_catalog_names_without_escaping_styles_dir() {
    let dirs = TierDirs::new("safe-names");
    dirs.write(&dirs.mine, "Default", &[named_arial("Mine default")]);
    dirs.write(&dirs.mine, "Show", &[named_arial("Mine show")]);
    dirs.write(&dirs.project, "Show", &[named_arial("Project show")]);
    let plugin_file = dirs.root.join("plugin.sty");
    std::fs::write(&plugin_file, write_catalog(&[named_arial("Plugin style")])).unwrap();
    let outside = dirs.root.join("escape.sty");

    let mut catalogs = StyleCatalogs::new(dirs.mine.clone());
    catalogs.set_project_directory(dirs.project.clone());

    let unsafe_names: &[&[u8]] = &[
        b"",
        b".",
        b"..",
        b"../escape",
        b"sub/name",
        b"sub\\name",
        b"bad\0name",
        &[0xff, 0xfe],
    ];
    for &bad in unsafe_names {
        assert!(!catalogs.create(bad.to_vec(), Tier::Mine));
        assert!(!catalogs.create(bad.to_vec(), Tier::Project));
        assert!(!catalogs.remove_in(bad, Tier::Mine));
        assert_eq!(
            catalogs.copy(
                b"Show",
                Tier::Mine,
                &ClashChoice {
                    action: ClashAction::Rename,
                    new_name: bad.to_vec(),
                },
            ),
            if bad.is_empty() {
                Some(b"Show (2)".to_vec())
            } else {
                None
            }
        );
    }

    catalogs.set_plugin_catalogs(vec![PluginCatalog {
        name: b"../escape".to_vec(),
        file: plugin_file,
    }]);
    assert!(catalogs.choose_plugin(b"../escape"));
    assert_eq!(catalogs.copy_plugin_to_mine(), None);
    assert!(!outside.exists());
}
