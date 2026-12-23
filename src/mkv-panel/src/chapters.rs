use std::collections::{BTreeSet, HashSet};

use gpui::{App, Entity};
use hikari_document::{Command, CommandRefusal, NativeSource};
use hikari_hss_mux::{ChaptersRefusal, chapters_of, set_chapters};
use hikari_hss_session::{HssBinding, HssEditError, edit_hss};
use hikari_matroska::mux::chapters::{ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet};
use hikari_shell::DocumentSessionEntity;

const NS_PER_MS: u64 = 1_000_000;

/// A chapter of the default edition, nested ones after the chapter that holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterRow {
    pub uid: Option<u64>,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub name: Option<String>,
    pub hidden: bool,
    pub depth: usize,
}

/// Why the open file's chapters weren't changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChaptersNotChanged {
    NotHss,
    ReadOnly,
    Refused(HssEditError<ChaptersRefusal>),
    NotRun(CommandRefusal),
}

/// The chapters of the default edition.
pub fn chapter_rows(chapters: &ChapterSet) -> Vec<ChapterRow> {
    let default = default_edition(chapters);
    default.map_or_else(Vec::new, |at| edition_rows(&chapters.editions[at]))
}

/// The chapters of every edition.
pub fn all_chapter_rows(chapters: &ChapterSet) -> Vec<ChapterRow> {
    chapters.editions.iter().flat_map(edition_rows).collect()
}

fn edition_rows(edition: &ChapterEdition) -> Vec<ChapterRow> {
    fn add(atoms: &[ChapterAtom], depth: usize, rows: &mut Vec<ChapterRow>) {
        for atom in atoms {
            let name = atom.displays.first().map(|name| name.title.clone());
            rows.push(ChapterRow {
                uid: atom.uid,
                start_ms: start_ms(atom),
                end_ms: atom.end_ns.map(nearest_ms),
                name: name.filter(|name| !name.is_empty()),
                hidden: atom.hidden,
                depth,
            });
            add(&atom.children, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    add(&edition.atoms, 0, &mut rows);
    rows
}

fn start_ms(atom: &ChapterAtom) -> i64 {
    nearest_ms(atom.start_ns)
}

/// Rounded as the file keeps it.
pub fn nearest_ms(ns: u64) -> i64 {
    let ms = ns.saturating_add(NS_PER_MS / 2) / NS_PER_MS;
    i64::try_from(ms).unwrap_or(i64::MAX)
}

fn default_edition(chapters: &ChapterSet) -> Option<usize> {
    let marked = chapters.editions.iter().position(|edition| edition.default);
    marked.or((!chapters.editions.is_empty()).then_some(0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    Yes,
    StartIsTaken,
    /// Each chapter of an ordered edition needs an end, and a place in the order of playback.
    EditionIsOrdered,
}

/// Adds a chapter to the default edition.
pub fn add_chapter(
    chapters: &mut ChapterSet,
    start_ms: i64,
    name: String,
    language: &str,
) -> Added {
    let mut rows = chapter_rows(chapters).into_iter();
    if rows.any(|row| row.start_ms == start_ms) {
        return Added::StartIsTaken;
    }
    let edition = default_edition(chapters).unwrap_or_else(|| {
        chapters.editions.push(ChapterEdition {
            default: true,
            ..ChapterEdition::default()
        });
        0
    });
    let edition = &mut chapters.editions[edition];
    if edition.ordered {
        return Added::EditionIsOrdered;
    }
    edition.atoms.push(ChapterAtom {
        uid: None,
        start_ns: u64::try_from(start_ms).unwrap_or(0) * NS_PER_MS,
        end_ns: None,
        hidden: false,
        enabled: true,
        displays: vec![named(name, language)],
        children: Vec::new(),
    });
    Added::Yes
}

/// What [`replace_chapters`] would take away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Replaced {
    pub chapters: usize,
    /// The file has other editions, which stay.
    pub others_stay: bool,
}

pub fn replaced_by(open: &ChapterSet, more: &ChapterSet) -> Replaced {
    if more.editions.len() == 1 {
        Replaced {
            chapters: chapter_rows(open).len(),
            others_stay: open.editions.len() > 1,
        }
    } else {
        Replaced {
            chapters: all_chapter_rows(open).len(),
            others_stay: false,
        }
    }
}

/// `more` in place of the chapters of `open`. A single edition takes the place of the default one only.
pub fn replace_chapters(open: &ChapterSet, mut more: ChapterSet) -> ChapterSet {
    let default = default_edition(open);
    let Some(to) = default.filter(|_| more.editions.len() == 1) else {
        return more;
    };
    let from = more.editions.remove(0);
    let mut replaced = open.clone();
    let edition = &mut replaced.editions[to];
    edition.atoms = Vec::new();
    edition.ordered = from.ordered;
    edition.hidden |= from.hidden;
    if !from.displays.is_empty() {
        edition.displays = from.displays;
    }
    let kept = uids(&replaced);
    replaced.editions[to].atoms = without_uids(from.atoms, &kept);
    replaced
}

fn uids(chapters: &ChapterSet) -> HashSet<u64> {
    let rows = all_chapter_rows(chapters).into_iter();
    rows.filter_map(|row| row.uid).collect()
}

fn without_uids(mut atoms: Vec<ChapterAtom>, taken: &HashSet<u64>) -> Vec<ChapterAtom> {
    for atom in &mut atoms {
        atom.uid = atom.uid.filter(|uid| !taken.contains(uid));
        atom.children = without_uids(std::mem::take(&mut atom.children), taken);
    }
    atoms
}

/// The chapters of `open` and of `more`, and how many of `more`'s were left out because one of `open`'s starts there.
///
/// The default editions are joined unless one is ordered. `more`'s other editions are added as they are.
pub fn join_chapters(open: &ChapterSet, more: ChapterSet) -> (ChapterSet, usize) {
    let mut joined = open.clone();
    let Some(to) = default_edition(open) else {
        return (more, 0);
    };
    let from = default_edition(&more);
    let kept = uids(open);
    let mut left_out = 0;
    for (at, mut edition) in more.editions.into_iter().enumerate() {
        let atoms = without_uids(std::mem::take(&mut edition.atoms), &kept);
        if Some(at) == from && !edition.ordered && !open.editions[to].ordered {
            let rows = chapter_rows(open).into_iter();
            let taken = rows.map(|row| row.start_ms).collect();
            left_out += join(&mut joined.editions[to].atoms, atoms, &taken);
            continue;
        }
        edition.atoms = atoms;
        if open
            .editions
            .iter()
            .any(|open| plays_the_same(open, &edition))
        {
            left_out += edition_rows(&edition).len();
            continue;
        }
        joined.editions.push(ChapterEdition {
            uid: None,
            default: false,
            ..edition
        });
    }
    (joined, left_out)
}

fn plays_the_same(a: &ChapterEdition, b: &ChapterEdition) -> bool {
    let outline = |edition: &ChapterEdition| {
        let rows = edition_rows(edition).into_iter();
        rows.map(|row| (row.start_ms, row.end_ms, row.depth, row.name))
            .collect::<Vec<_>>()
    };
    a.ordered == b.ordered && outline(a) == outline(b)
}

fn join(into: &mut Vec<ChapterAtom>, more: Vec<ChapterAtom>, taken: &BTreeSet<i64>) -> usize {
    let mut left_out = 0;
    for mut atom in more {
        let start = start_ms(&atom);
        let nested = std::mem::take(&mut atom.children);
        if !taken.contains(&start) {
            left_out += join(&mut atom.children, nested, taken);
            into.push(atom);
            continue;
        }
        left_out += 1;
        let same = into.iter_mut().find(|other| start_ms(other) == start);
        left_out += match same {
            Some(same) => join(&mut same.children, nested, taken),
            None => join(into, nested, taken),
        };
    }
    left_out
}

/// Moves each start and end to what `start_of` and `end_of` give for its millisecond.
pub fn snap_times(
    chapters: &mut ChapterSet,
    start_of: impl Fn(i64) -> Option<i64>,
    end_of: impl Fn(i64) -> Option<i64>,
) {
    fn snap(
        atoms: &mut [ChapterAtom],
        start_of: &impl Fn(i64) -> Option<i64>,
        end_of: &impl Fn(i64) -> Option<i64>,
    ) {
        for atom in atoms {
            if let Some(start) = start_of(start_ms(atom)).and_then(|ms| u64::try_from(ms).ok()) {
                atom.start_ns = start * NS_PER_MS;
            }
            let end = atom.end_ns.and_then(|end| end_of(nearest_ms(end)));
            let end = end.and_then(|ms| u64::try_from(ms).ok());
            if let Some(end) = end.filter(|end| end * NS_PER_MS > atom.start_ns) {
                atom.end_ns = Some(end * NS_PER_MS);
            }
            snap(&mut atom.children, start_of, end_of);
        }
    }
    for edition in &mut chapters.editions {
        snap(&mut edition.atoms, &start_of, &end_of);
    }
}

pub fn drop_empty_names(chapters: &mut ChapterSet) {
    fn drop_in(atoms: &mut [ChapterAtom]) {
        for atom in atoms {
            atom.displays.retain(|name| !name.title.trim().is_empty());
            drop_in(&mut atom.children);
        }
    }
    for edition in &mut chapters.editions {
        let names = &mut edition.displays;
        names.retain(|name| !name.title.trim().is_empty());
        drop_in(&mut edition.atoms);
    }
}

/// An ordered edition's order is the order of playback, so it stays.
pub fn keep_in_time_order(chapters: &mut ChapterSet) {
    for edition in chapters.editions.iter_mut().filter(|e| !e.ordered) {
        sort_by_start(&mut edition.atoms);
    }
}

fn sort_by_start(atoms: &mut [ChapterAtom]) {
    atoms.sort_by_key(|atom| atom.start_ns);
    for atom in atoms {
        sort_by_start(&mut atom.children);
    }
}

fn named(title: String, language: &str) -> ChapterDisplay {
    ChapterDisplay {
        title,
        language_bcp47: language.to_owned(),
        language_legacy: None,
    }
}

fn siblings_of(atoms: &mut Vec<ChapterAtom>, uid: u64) -> Option<(&mut Vec<ChapterAtom>, usize)> {
    if let Some(at) = atoms.iter().position(|atom| atom.uid == Some(uid)) {
        return Some((atoms, at));
    }
    atoms
        .iter_mut()
        .find_map(|atom| siblings_of(&mut atom.children, uid))
}

fn find(chapters: &mut ChapterSet, uid: u64) -> Option<(&mut Vec<ChapterAtom>, usize)> {
    let mut editions = chapters.editions.iter_mut();
    editions.find_map(|edition| siblings_of(&mut edition.atoms, uid))
}

/// Deletes the chapter and the ones nested in it.
pub fn delete_chapter(chapters: &mut ChapterSet, uid: u64) {
    if let Some((atoms, at)) = find(chapters, uid) {
        atoms.remove(at);
    }
}

/// Changes the name that the panel shows. An empty one removes it.
pub fn rename_chapter(chapters: &mut ChapterSet, uid: u64, name: &str, language: &str) {
    let Some((atoms, at)) = find(chapters, uid) else {
        return;
    };
    let names = &mut atoms[at].displays;
    match (names.first_mut(), name.trim()) {
        (Some(_), "") => {
            names.remove(0);
        }
        (None, "") => {}
        (Some(first), name) => first.title = name.to_owned(),
        (None, name) => names.push(named(name.to_owned(), language)),
    }
}

pub fn set_chapter_hidden(chapters: &mut ChapterSet, uid: u64, hidden: bool) {
    if let Some((atoms, at)) = find(chapters, uid) {
        atoms[at].hidden = hidden;
    }
}

pub fn can_hold_chapters(session: &DocumentSessionEntity) -> bool {
    HssBinding::of(session.document()).is_some()
}

/// The open `.hss`'s chapters, `None` for any other file.
pub fn chapters_in(session: &DocumentSessionEntity) -> Option<ChapterSet> {
    HssBinding::of(session.document()).map(|binding| chapters_of(binding.hss()))
}

/// What [`chapters_in`] reads. It stays the same while only Lines, styles and the like change.
pub fn chapter_source(session: &DocumentSessionEntity) -> Option<NativeSource> {
    session.parts().native.clone()
}

pub fn same_source(a: Option<&NativeSource>, b: Option<&NativeSource>) -> bool {
    a.zip(b)
        .map_or(a.is_none() == b.is_none(), |(a, b)| a.is_same(b))
}

/// The language of the names a `.hss` gives without one.
pub fn names_language(session: &DocumentSessionEntity) -> String {
    let binding = HssBinding::of(session.document());
    let language = binding.and_then(|binding| binding.hss().header.language.clone());
    language
        .filter(|language| !language.is_empty())
        .unwrap_or_else(|| "und".to_owned())
}

/// Changes the open `.hss`'s chapters as one undo step called `name`.
pub fn change_chapters(
    session: &Entity<DocumentSessionEntity>,
    name: &str,
    change: impl FnOnce(&mut ChapterSet),
    cx: &mut App,
) -> Result<(), ChaptersNotChanged> {
    session.update(cx, |session, cx| {
        let before = chapters_in(session).ok_or(ChaptersNotChanged::NotHss)?;
        let mut wanted = before.clone();
        change(&mut wanted);
        if wanted == before {
            return Ok(());
        }
        keep_in_time_order(&mut wanted);
        let mut refused = None;
        let revision = session.session().revision();
        let command = Command::new(
            name.as_bytes().to_vec(),
            revision,
            BTreeSet::new(),
            true,
            |document| match edit_hss(document, |hss| set_chapters(hss, &wanted)) {
                Ok(()) => true,
                Err(why) => {
                    refused = Some(why);
                    false
                }
            },
        );
        let run = session.run(command, cx);
        match (refused, run) {
            (Some(HssEditError::ReadOnly), _) => Err(ChaptersNotChanged::ReadOnly),
            (Some(why), _) => Err(ChaptersNotChanged::Refused(why)),
            (None, Err(CommandRefusal::ReadOnly | CommandRefusal::Protected)) => {
                Err(ChaptersNotChanged::ReadOnly)
            }
            (None, Err(why)) => Err(ChaptersNotChanged::NotRun(why)),
            (None, Ok(())) => Ok(()),
        }
    })
}

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use hikari_document::{DocumentSession, SubtitleDocument};
    use hikari_hss_session::open_hss;

    use super::*;

    const SOURCE: &str = "HikariSub Source 1\nseed: q4m7d2xa\nlanguage: pl\n\n\
        [style Default]\nfont: 72 Arial\n\n@aaaaaaaa 1 2\nstyle: Default\n> Own\n\n\
        [chapter gggggggg] 1:30\nname: Opening\nname.ja: オープニング\n\n\
        [chapter hhhhhhhh] 1:40\nname: Verse\nparent: gggggggg\n";

    fn shown(session: &DocumentSessionEntity) -> Vec<(i64, usize, String)> {
        chapter_rows(&chapters_in(session).unwrap())
            .into_iter()
            .map(|row| (row.start_ms, row.depth, row.name.unwrap_or_default()))
            .collect()
    }

    #[test]
    fn chapters_change_as_undo_steps_and_keep_their_other_names() {
        hikari_test_support::run_headless(|app| async move {
            app.update(|cx| {
                let document = open_hss(SOURCE.as_bytes(), None).document;
                let session = DocumentSession::new(SubtitleDocument::new(document), false);
                let session = cx.new(|_| DocumentSessionEntity::new(session));
                let opened = shown(session.read(cx));
                let opening = (90_000, 0, "Opening".to_owned());
                let verse = (100_000, 1, "Verse".to_owned());
                assert_eq!(opened, [opening.clone(), verse.clone()]);

                let mut change = |change: &dyn Fn(&mut ChapterSet)| {
                    change_chapters(&session, "Chapters", change, cx).unwrap();
                    shown(session.read(cx))
                };
                let intro = (10_010, 0, "Intro".to_owned());
                let with_intro = change(&|set| {
                    let added = add_chapter(set, 10_010, "Intro".into(), "pl");
                    assert_eq!(added, Added::Yes);
                    let twice = add_chapter(set, 100_000, "Twice".into(), "pl");
                    assert_eq!(twice, Added::StartIsTaken);
                });
                assert_eq!(with_intro, [intro.clone(), opening, verse.clone()]);

                let uid = |set: &ChapterSet, row: usize| chapter_rows(set)[row].uid.unwrap();
                let renamed = change(&|set| rename_chapter(set, uid(set, 1), " Czołówka ", "pl"));
                let opening = (90_000, 0, "Czołówka".to_owned());
                assert_eq!(renamed, [intro.clone(), opening, verse]);
                let names = chapters_in(session.read(cx)).unwrap();
                assert_eq!(names.editions[0].atoms[1].displays[1].title, "オープニング");

                change_chapters(
                    &session,
                    "Chapters",
                    |set| {
                        let opening = uid(set, 1);
                        delete_chapter(set, opening);
                    },
                    cx,
                )
                .unwrap();
                assert_eq!(shown(session.read(cx)), [intro]);
                session.update(cx, |session, cx| {
                    for _ in 0..3 {
                        assert!(session.undo(cx));
                    }
                });
                assert_eq!(shown(session.read(cx)), opened);
            });
            Ok(())
        })
        .unwrap();
    }

    fn chapter(start_ns: u64, name: &str, children: Vec<ChapterAtom>) -> ChapterAtom {
        ChapterAtom {
            uid: None,
            start_ns,
            end_ns: None,
            hidden: false,
            enabled: true,
            displays: vec![named(name.into(), "en")],
            children,
        }
    }

    fn edition(default: bool, ordered: bool, atoms: Vec<ChapterAtom>) -> ChapterEdition {
        ChapterEdition {
            default,
            ordered,
            atoms,
            ..ChapterEdition::default()
        }
    }

    fn set(editions: Vec<ChapterEdition>) -> ChapterSet {
        ChapterSet { editions }
    }

    fn outline(chapters: &ChapterSet) -> Vec<Vec<(i64, usize, String)>> {
        let editions = chapters.editions.iter();
        editions
            .map(|edition| {
                let rows = edition_rows(edition).into_iter();
                rows.map(|row| (row.start_ms, row.depth, row.name.unwrap_or_default()))
                    .collect()
            })
            .collect()
    }

    const S: u64 = 1_000_000_000;

    #[test]
    fn a_single_edition_replaces_the_default_one_and_no_other() {
        let other = edition(false, false, vec![chapter(0, "Other", vec![])]);
        let empty = set(vec![edition(true, false, vec![]), other.clone()]);
        let more = || set(vec![edition(true, false, vec![chapter(S, "New", vec![])])]);
        let nothing = Replaced {
            chapters: 0,
            others_stay: true,
        };
        assert_eq!(replaced_by(&empty, &more()), nothing);
        let replaced = replace_chapters(&empty, more());
        assert_eq!(replaced.editions[0].atoms, more().editions[0].atoms);
        assert_eq!(replaced.editions[1], other);

        let two = set(vec![more().editions[0].clone(), other]);
        let all = Replaced {
            chapters: 2,
            others_stay: false,
        };
        assert_eq!(replaced_by(&two, &two), all);
        assert_eq!(replace_chapters(&empty, two.clone()), two);
    }

    #[test]
    fn joined_chapters_keep_what_is_nested_and_the_other_editions() {
        let part = |nested| chapter(0, "Part A", nested);
        let song = || chapter(90 * S + 90_750_000, "Song", vec![]);
        let open = set(vec![edition(true, false, vec![part(vec![]), song()])]);
        let playback = vec![chapter(9 * S, "Last", vec![]), chapter(0, "First", vec![])];
        let more = set(vec![
            edition(
                true,
                false,
                vec![part(vec![chapter(5 * S, "Verse", vec![])]), song()],
            ),
            edition(false, true, playback),
        ]);
        let row = |start, depth, name: &str| (start, depth, name.to_owned());
        let wanted = [
            vec![
                row(0, 0, "Part A"),
                row(5_000, 1, "Verse"),
                row(90_091, 0, "Song"),
            ],
            vec![row(9_000, 0, "Last"), row(0, 0, "First")],
        ];
        let (mut joined, left_out) = join_chapters(&open, more.clone());
        keep_in_time_order(&mut joined);
        assert_eq!((outline(&joined), left_out), (wanted.to_vec(), 2));

        let (again, left_out) = join_chapters(&joined, more);
        assert_eq!((outline(&again), left_out), (wanted.to_vec(), 5));

        let ordered = &mut set(vec![edition(true, true, vec![])]);
        let added = add_chapter(ordered, 0, "New".into(), "en");
        assert_eq!(added, Added::EditionIsOrdered);
    }
}
