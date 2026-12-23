use std::collections::HashSet;

use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, shift_chapters,
};

use crate::chapters::{keep_in_time_order, nearest_ms, snap_starts};

const NS_PER_MS: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Edition(usize),
    Chapter(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRow {
    pub place: Place,
    pub depth: usize,
    pub start_ms: Option<i64>,
    pub name: Option<String>,
    pub hidden: bool,
}

/// Why a draft can't be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftFault {
    EndsBeforeItStarts,
    /// An ordered edition needs an end on each of its chapters.
    NoEndInOrderedEdition,
    TwoNamesInOneLanguage,
}

/// A copy of a file's chapters being edited. Every chapter has a `uid`, a new one too.
#[derive(Debug, Clone)]
pub struct ChapterDraft {
    set: ChapterSet,
    last_uid: u64,
}

impl ChapterDraft {
    pub fn new(set: ChapterSet) -> Self {
        let mut draft = Self { set, last_uid: 0 };
        if draft.set.editions.is_empty() {
            draft.set.editions.push(ChapterEdition {
                default: true,
                ..ChapterEdition::default()
            });
        }
        draft
    }

    pub fn set(&self) -> &ChapterSet {
        &self.set
    }

    pub fn into_set(self) -> ChapterSet {
        self.set
    }

    pub fn rows(&self) -> Vec<DraftRow> {
        fn add(atoms: &[ChapterAtom], depth: usize, rows: &mut Vec<DraftRow>) {
            for atom in atoms {
                rows.push(DraftRow {
                    place: Place::Chapter(atom.uid.unwrap_or(0)),
                    depth,
                    start_ms: Some(nearest_ms(atom.start_ns)),
                    name: first_name(&atom.displays),
                    hidden: atom.hidden,
                });
                add(&atom.children, depth + 1, rows);
            }
        }
        let mut rows = Vec::new();
        for (index, edition) in self.set.editions.iter().enumerate() {
            rows.push(DraftRow {
                place: Place::Edition(index),
                depth: 0,
                start_ms: None,
                name: first_name(&edition.displays),
                hidden: edition.hidden,
            });
            add(&edition.atoms, 1, &mut rows);
        }
        rows
    }

    pub fn edition(&self, index: usize) -> Option<&ChapterEdition> {
        self.set.editions.get(index)
    }

    pub fn chapter(&self, uid: u64) -> Option<&ChapterAtom> {
        fn find(atoms: &[ChapterAtom], uid: u64) -> Option<&ChapterAtom> {
            atoms.iter().find_map(|atom| {
                let here = atom.uid == Some(uid);
                if here {
                    Some(atom)
                } else {
                    find(&atom.children, uid)
                }
            })
        }
        let mut editions = self.set.editions.iter();
        editions.find_map(|edition| find(&edition.atoms, uid))
    }

    pub fn change_chapter(&mut self, uid: u64, change: impl FnOnce(&mut ChapterAtom)) {
        fn find(atoms: &mut [ChapterAtom], uid: u64) -> Option<&mut ChapterAtom> {
            atoms.iter_mut().find_map(|atom| {
                if atom.uid == Some(uid) {
                    Some(atom)
                } else {
                    find(&mut atom.children, uid)
                }
            })
        }
        let mut editions = self.set.editions.iter_mut();
        if let Some(chapter) = editions.find_map(|edition| find(&mut edition.atoms, uid)) {
            change(chapter);
            self.sort();
        }
    }

    /// Only one edition is the default, so making one the default takes it from the others.
    pub fn make_default(&mut self, index: usize) {
        for (at, edition) in self.set.editions.iter_mut().enumerate() {
            edition.default = at == index;
        }
    }

    pub fn change_edition(&mut self, index: usize, change: impl FnOnce(&mut ChapterEdition)) {
        if let Some(edition) = self.set.editions.get_mut(index) {
            change(edition);
            self.sort();
        }
    }

    pub fn names_mut(&mut self, place: Place, change: impl FnOnce(&mut Vec<ChapterDisplay>)) {
        match place {
            Place::Edition(index) => self.change_edition(index, |edition| {
                change(&mut edition.displays);
            }),
            Place::Chapter(uid) => self.change_chapter(uid, |atom| change(&mut atom.displays)),
        }
    }

    pub fn names(&self, place: Place) -> &[ChapterDisplay] {
        match place {
            Place::Edition(index) => self.edition(index).map_or(&[], |e| &e.displays),
            Place::Chapter(uid) => self.chapter(uid).map_or(&[], |c| &c.displays),
        }
    }

    pub fn add_edition(&mut self) -> Place {
        self.set.editions.push(ChapterEdition::default());
        Place::Edition(self.set.editions.len() - 1)
    }

    /// Adds a chapter beside `place`, or at the top of the edition that it is.
    pub fn add_chapter(&mut self, place: Place, start_ms: i64, name: ChapterDisplay) -> Place {
        let uid = self.unused_uid();
        let chapter = ChapterAtom {
            uid: Some(uid),
            start_ns: from_ms(start_ms),
            end_ns: None,
            hidden: false,
            enabled: true,
            displays: vec![name],
            children: Vec::new(),
        };
        self.put(chapter, self.holder_of(place).unwrap_or(Place::Edition(0)));
        Place::Chapter(uid)
    }

    fn unused_uid(&mut self) -> u64 {
        loop {
            self.last_uid += 1;
            if self.chapter(self.last_uid).is_none() {
                return self.last_uid;
            }
        }
    }

    fn holder_of(&self, place: Place) -> Option<Place> {
        fn find(atoms: &[ChapterAtom], uid: u64, holder: Place) -> Option<Place> {
            atoms.iter().find_map(|atom| {
                if atom.uid == Some(uid) {
                    Some(holder)
                } else {
                    find(&atom.children, uid, Place::Chapter(atom.uid?))
                }
            })
        }
        match place {
            Place::Edition(_) => Some(place),
            Place::Chapter(uid) => {
                let mut editions = self.set.editions.iter().enumerate();
                editions.find_map(|(at, e)| find(&e.atoms, uid, Place::Edition(at)))
            }
        }
    }

    fn siblings_in(&mut self, holder: Place) -> Option<&mut Vec<ChapterAtom>> {
        fn find(atoms: &mut [ChapterAtom], uid: u64) -> Option<&mut Vec<ChapterAtom>> {
            atoms.iter_mut().find_map(|atom| {
                if atom.uid == Some(uid) {
                    Some(&mut atom.children)
                } else {
                    find(&mut atom.children, uid)
                }
            })
        }
        match holder {
            Place::Edition(index) => self.set.editions.get_mut(index).map(|e| &mut e.atoms),
            Place::Chapter(uid) => {
                let mut editions = self.set.editions.iter_mut();
                editions.find_map(|edition| find(&mut edition.atoms, uid))
            }
        }
    }

    fn put(&mut self, chapter: ChapterAtom, holder: Place) {
        if let Some(siblings) = self.siblings_in(holder) {
            siblings.push(chapter);
            self.sort();
        }
    }

    fn take(&mut self, uid: u64) -> Option<ChapterAtom> {
        let siblings = self.siblings_in(self.holder_of(Place::Chapter(uid))?)?;
        let at = siblings.iter().position(|atom| atom.uid == Some(uid))?;
        Some(siblings.remove(at))
    }

    /// Deletes a chapter with the ones in it, or an edition with its chapters unless it is the only one.
    pub fn delete(&mut self, place: Place) -> bool {
        match place {
            Place::Chapter(uid) => self.take(uid).is_some(),
            Place::Edition(index) => {
                if self.set.editions.len() < 2 || index >= self.set.editions.len() {
                    return false;
                }
                let edition = self.set.editions.remove(index);
                if edition.default {
                    self.make_default(0);
                }
                true
            }
        }
    }

    pub fn can_move(&self, uid: u64, into: Place) -> bool {
        let mut holder = Some(into);
        while let Some(Place::Chapter(at)) = holder {
            if at == uid {
                return false;
            }
            holder = self.holder_of(Place::Chapter(at));
        }
        holder.is_some()
            && self
                .holder_of(Place::Chapter(uid))
                .is_some_and(|h| h != into)
    }

    /// Puts a chapter, with the ones in it, in an edition or another chapter.
    pub fn move_into(&mut self, uid: u64, into: Place) -> bool {
        if !self.can_move(uid, into) {
            return false;
        }
        let Some(chapter) = self.take(uid) else {
            return false;
        };
        self.put(chapter, into);
        true
    }

    /// The chapter before it in the same edition or chapter.
    pub fn nests_into(&self, uid: u64) -> Option<Place> {
        let siblings = match self.holder_of(Place::Chapter(uid))? {
            Place::Edition(index) => &self.edition(index)?.atoms,
            Place::Chapter(holder) => &self.chapter(holder)?.children,
        };
        let at = siblings.iter().position(|atom| atom.uid == Some(uid))?;
        siblings[..at].last()?.uid.map(Place::Chapter)
    }

    /// Where the chapter that holds it is.
    pub fn moves_out_to(&self, uid: u64) -> Option<Place> {
        let holder = self.holder_of(Place::Chapter(uid))?;
        matches!(holder, Place::Chapter(_)).then_some(())?;
        self.holder_of(holder)
    }

    /// Names every chapter of an edition after `pattern`, where `{n}` is its number.
    pub fn renumber(&mut self, edition: usize, pattern: &str, language: &str) {
        fn name(atoms: &mut [ChapterAtom], number: &mut usize, pattern: &str, language: &str) {
            for atom in atoms {
                *number += 1;
                let title = pattern.replace("{n}", &number.to_string());
                match atom.displays.first_mut() {
                    Some(first) => first.title = title,
                    None => atom.displays.push(ChapterDisplay {
                        title,
                        language_bcp47: language.to_owned(),
                        language_legacy: None,
                    }),
                }
                name(&mut atom.children, number, pattern, language);
            }
        }
        self.change_edition(edition, |edition| {
            name(&mut edition.atoms, &mut 0, pattern, language);
        });
    }

    pub fn shift(&mut self, by_ms: i64) {
        shift_chapters(&mut self.set, by_ms);
        self.sort();
    }

    pub fn snap(&mut self, start_of: impl Fn(i64) -> Option<i64>) {
        snap_starts(&mut self.set, &start_of);
        self.sort();
    }

    fn sort(&mut self) {
        keep_in_time_order(&mut self.set);
    }

    /// The first place that keeps the draft from being saved.
    pub fn fault(&self) -> Option<(Place, DraftFault)> {
        fn in_chapters(atoms: &[ChapterAtom], ordered: bool) -> Option<(Place, DraftFault)> {
            atoms.iter().find_map(|atom| {
                let fault = match atom.end_ns {
                    Some(end) if end <= atom.start_ns => Some(DraftFault::EndsBeforeItStarts),
                    None if ordered => Some(DraftFault::NoEndInOrderedEdition),
                    _ => two_in_one_language(&atom.displays),
                };
                let here = fault.zip(atom.uid);
                here.map(|(fault, uid)| (Place::Chapter(uid), fault))
                    .or_else(|| in_chapters(&atom.children, ordered))
            })
        }
        let mut editions = self.set.editions.iter().enumerate();
        editions.find_map(|(index, edition)| {
            two_in_one_language(&edition.displays)
                .map(|fault| (Place::Edition(index), fault))
                .or_else(|| in_chapters(&edition.atoms, edition.ordered))
        })
    }
}

fn two_in_one_language(names: &[ChapterDisplay]) -> Option<DraftFault> {
    let mut seen = HashSet::new();
    let twice = !names
        .iter()
        .all(|name| seen.insert(name.language_bcp47.to_ascii_lowercase()));
    twice.then_some(DraftFault::TwoNamesInOneLanguage)
}

fn first_name(names: &[ChapterDisplay]) -> Option<String> {
    names.first().map(|name| name.title.clone())
}

pub fn from_ms(ms: i64) -> u64 {
    u64::try_from(ms).unwrap_or(0).saturating_mul(NS_PER_MS)
}

/// Reads `H:MM:SS.mmm`, with the hours, the minutes and the fraction optional.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim().replace(',', ".");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let mut seconds: i64 = 0;
    let parts: Vec<&str> = whole.split(':').collect();
    if parts.len() > 3 || !digits(fraction) {
        return None;
    }
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 6 || !digits(part) {
            return None;
        }
        let value: i64 = part.parse().ok()?;
        if index > 0 && value > 59 {
            return None;
        }
        seconds = seconds * 60 + value;
    }
    let thousandths: i64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    Some(seconds * 1000 + thousandths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(title: &str) -> ChapterDisplay {
        ChapterDisplay {
            title: title.into(),
            language_bcp47: "en".into(),
            language_legacy: None,
        }
    }

    fn tree(draft: &ChapterDraft) -> Vec<(usize, String)> {
        let rows = draft.rows().into_iter();
        rows.map(|row| (row.depth, row.name.unwrap_or_default()))
            .collect()
    }

    fn uid(place: Place) -> u64 {
        match place {
            Place::Chapter(uid) => uid,
            Place::Edition(_) => panic!("an edition"),
        }
    }

    #[test]
    fn chapters_nest_move_and_stay_in_time_order() {
        let mut draft = ChapterDraft::new(ChapterSet::default());
        let first = Place::Edition(0);
        let part = draft.add_chapter(first, 60_000, named("Part"));
        let intro = draft.add_chapter(part, 0, named("Intro"));
        let verse = draft.add_chapter(first, 90_000, named("Verse"));
        assert_eq!(draft.nests_into(uid(intro)), None);
        assert_eq!(draft.nests_into(uid(verse)), Some(part));
        assert!(draft.move_into(uid(verse), part));
        assert!(!draft.move_into(uid(part), verse));
        assert!(!draft.move_into(uid(part), part));
        let row = |depth, name: &str| (depth, name.to_owned());
        let nested = [row(0, ""), row(1, "Intro"), row(1, "Part"), row(2, "Verse")];
        assert_eq!(tree(&draft), nested);

        draft.change_chapter(uid(part), |part| part.start_ns = 0);
        draft.change_chapter(uid(intro), |intro| intro.start_ns = from_ms(5_000));
        draft.renumber(0, "Chapter {n}", "en");
        let second = draft.add_edition();
        assert!(draft.move_into(uid(intro), second));
        let moved = [
            row(0, ""),
            row(1, "Chapter 1"),
            row(2, "Chapter 2"),
            row(0, ""),
            row(1, "Chapter 3"),
        ];
        assert_eq!(tree(&draft), moved);
        assert_eq!(draft.moves_out_to(uid(verse)), Some(first));

        assert!(draft.delete(first));
        assert!(!draft.delete(first));
        assert!(draft.edition(0).unwrap().default);
        assert_eq!(tree(&draft), [row(0, ""), row(1, "Chapter 3")]);

        draft.change_edition(0, |edition| edition.ordered = true);
        draft.add_chapter(Place::Edition(0), 0, named("Played last"));
        let playback = [row(0, ""), row(1, "Chapter 3"), row(1, "Played last")];
        assert_eq!(tree(&draft), playback);
        draft.change_edition(0, |edition| edition.ordered = false);
        assert_eq!(draft.rows()[1].name.as_deref(), Some("Played last"));
    }

    #[test]
    fn a_draft_that_the_file_or_mkvmerge_would_refuse_says_where() {
        let mut draft = ChapterDraft::new(ChapterSet::default());
        let place = draft.add_chapter(Place::Edition(0), 1_000, named("Part"));
        assert_eq!(draft.fault(), None);
        draft.change_edition(0, |edition| edition.ordered = true);
        assert_eq!(
            draft.fault(),
            Some((place, DraftFault::NoEndInOrderedEdition))
        );
        draft.change_chapter(uid(place), |part| part.end_ns = Some(from_ms(1_000)));
        assert_eq!(draft.fault(), Some((place, DraftFault::EndsBeforeItStarts)));
        draft.change_chapter(uid(place), |part| part.end_ns = Some(from_ms(1_001)));
        draft.names_mut(place, |names| names.push(named("Again")));
        assert_eq!(
            draft.fault(),
            Some((place, DraftFault::TwoNamesInOneLanguage))
        );
    }

    #[test]
    fn times_are_read_with_or_without_hours_and_fraction() {
        let read = [
            ("1:02:03.045", Some(3_723_045)),
            ("2:03,5", Some(123_500)),
            ("90", Some(90_000)),
            ("0:00:00.0019", Some(1)),
            ("1:60", None),
            ("1:2:3:4", None),
            ("-1", None),
            ("", None),
        ];
        for (text, time) in read {
            assert_eq!(parse_time(text), time, "{text}");
        }
    }
}
