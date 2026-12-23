use std::collections::BTreeSet;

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

pub fn chapter_rows(chapters: &ChapterSet) -> Vec<ChapterRow> {
    fn add(atoms: &[ChapterAtom], depth: usize, rows: &mut Vec<ChapterRow>) {
        for atom in atoms {
            rows.push(ChapterRow {
                uid: atom.uid,
                start_ms: i64::try_from(atom.start_ns / NS_PER_MS).unwrap_or(i64::MAX),
                name: atom.displays.first().map(|name| name.title.clone()),
                hidden: atom.hidden,
                depth,
            });
            add(&atom.children, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    if let Some(edition) = default_edition(chapters) {
        add(&chapters.editions[edition].atoms, 0, &mut rows);
    }
    rows
}

fn default_edition(chapters: &ChapterSet) -> Option<usize> {
    let marked = chapters.editions.iter().position(|edition| edition.default);
    marked.or((!chapters.editions.is_empty()).then_some(0))
}

/// Adds a chapter to the default edition, unless one of its chapters starts there already.
pub fn add_chapter(chapters: &mut ChapterSet, start_ms: i64, name: String, language: &str) -> bool {
    if chapter_rows(chapters)
        .iter()
        .any(|row| row.start_ms == start_ms)
    {
        return false;
    }
    let edition = default_edition(chapters).unwrap_or_else(|| {
        chapters.editions.push(ChapterEdition {
            default: true,
            ..ChapterEdition::default()
        });
        0
    });
    let atoms = &mut chapters.editions[edition].atoms;
    atoms.push(ChapterAtom {
        uid: None,
        start_ns: u64::try_from(start_ms).unwrap_or(0) * NS_PER_MS,
        end_ns: None,
        hidden: false,
        enabled: true,
        displays: vec![named(name, language)],
        children: Vec::new(),
    });
    true
}

/// The chapters of `open` with those of `more`'s default edition added, except where one starts already.
pub fn join_chapters(open: &ChapterSet, more: ChapterSet) -> ChapterSet {
    let mut joined = open.clone();
    let (Some(to), Some(from)) = (default_edition(open), default_edition(&more)) else {
        return if open.is_empty() { more } else { joined };
    };
    let taken: BTreeSet<i64> = chapter_rows(open).iter().map(|row| row.start_ms).collect();
    let atoms = &mut joined.editions[to].atoms;
    let added = more
        .editions
        .into_iter()
        .nth(from)
        .unwrap_or_default()
        .atoms;
    atoms.extend(added.into_iter().filter(|atom| {
        let start = i64::try_from(atom.start_ns / NS_PER_MS).unwrap_or(i64::MAX);
        !taken.contains(&start)
    }));
    atoms.sort_by_key(|atom| atom.start_ns);
    joined
}

/// Moves each chapter to the start that `start_of` gives for its millisecond.
pub fn snap_starts(chapters: &mut ChapterSet, start_of: impl Fn(i64) -> Option<i64>) {
    fn snap(atoms: &mut [ChapterAtom], start_of: &impl Fn(i64) -> Option<i64>) {
        for atom in atoms {
            let ms = i64::try_from(atom.start_ns / NS_PER_MS).unwrap_or(i64::MAX);
            if let Some(start) = start_of(ms).and_then(|ms| u64::try_from(ms).ok()) {
                atom.start_ns = start * NS_PER_MS;
            }
            snap(&mut atom.children, start_of);
        }
    }
    for edition in &mut chapters.editions {
        snap(&mut edition.atoms, &start_of);
    }
}

pub(crate) fn sort_by_start(atoms: &mut [ChapterAtom]) {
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
        for edition in &mut wanted.editions {
            sort_by_start(&mut edition.atoms);
        }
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
                    assert!(add_chapter(set, 10_010, "Intro".into(), "pl"));
                    assert!(!add_chapter(set, 100_000, "Twice".into(), "pl"));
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
}
