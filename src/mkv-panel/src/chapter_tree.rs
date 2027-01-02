use std::collections::{BTreeSet, HashSet};

use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, shift_chapters,
};

use crate::chapters::{default_edition, find, keep_in_time_order, nearest_ms};

const NS_PER_MS: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Edition(usize),
    Chapter(u64),
}

/// A chapter, or an edition of a file that has several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub place: Place,
    pub depth: usize,
    /// The edition's own number, or the chapter's in its edition.
    pub number: usize,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub name: Option<String>,
    pub hidden: bool,
    pub fault: Option<ChapterFault>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChapterFault {
    EndsAtOrBeforeItsStart,
    /// An ordered edition needs an end on each of its chapters.
    NoEndInOrderedEdition,
    TwoNamesInOneLanguage,
}

pub fn tree_rows(set: &ChapterSet) -> Vec<TreeRow> {
    fn add(
        atoms: &[ChapterAtom],
        depth: usize,
        ordered: bool,
        number: &mut usize,
        rows: &mut Vec<TreeRow>,
    ) {
        for atom in atoms {
            *number += 1;
            rows.push(TreeRow {
                place: Place::Chapter(atom.uid.unwrap_or(0)),
                depth,
                number: *number,
                start_ms: Some(nearest_ms(atom.start_ns)),
                end_ms: atom.end_ns.map(nearest_ms),
                name: first_name(&atom.displays),
                hidden: atom.hidden,
                fault: chapter_fault(atom, ordered),
            });
            add(&atom.children, depth + 1, ordered, number, rows);
        }
    }
    let mut rows = Vec::new();
    let shows_editions = set.editions.len() > 1;
    for (index, edition) in set.editions.iter().enumerate() {
        if shows_editions {
            rows.push(TreeRow {
                place: Place::Edition(index),
                depth: 0,
                number: index + 1,
                start_ms: None,
                end_ms: None,
                name: first_name(&edition.displays),
                hidden: edition.hidden,
                fault: two_in_one_language(&edition.displays),
            });
        }
        let depth = usize::from(shows_editions);
        add(&edition.atoms, depth, edition.ordered, &mut 0, &mut rows);
    }
    rows
}

pub fn fault_at(set: &ChapterSet, place: Place) -> Option<ChapterFault> {
    match place {
        Place::Edition(index) => two_in_one_language(&set.editions.get(index)?.displays),
        Place::Chapter(uid) => {
            let ordered = set.editions.get(edition_of(set, place)?)?.ordered;
            chapter_fault(chapter(set, uid)?, ordered)
        }
    }
}

fn chapter_fault(atom: &ChapterAtom, ordered: bool) -> Option<ChapterFault> {
    match atom.end_ns {
        Some(end) if end <= atom.start_ns => Some(ChapterFault::EndsAtOrBeforeItsStart),
        None if ordered => Some(ChapterFault::NoEndInOrderedEdition),
        _ => two_in_one_language(&atom.displays),
    }
}

fn two_in_one_language(names: &[ChapterDisplay]) -> Option<ChapterFault> {
    let mut seen = HashSet::new();
    let twice = !names
        .iter()
        .all(|name| seen.insert(name.language_bcp47.to_ascii_lowercase()));
    twice.then_some(ChapterFault::TwoNamesInOneLanguage)
}

fn first_name(names: &[ChapterDisplay]) -> Option<String> {
    let name = names.first().map(|name| name.title.clone());
    name.filter(|name| !name.is_empty())
}

pub fn chapter(set: &ChapterSet, uid: u64) -> Option<&ChapterAtom> {
    fn find(atoms: &[ChapterAtom], uid: u64) -> Option<&ChapterAtom> {
        atoms.iter().find_map(|atom| {
            if atom.uid == Some(uid) {
                Some(atom)
            } else {
                find(&atom.children, uid)
            }
        })
    }
    let mut editions = set.editions.iter();
    editions.find_map(|edition| find(&edition.atoms, uid))
}

/// The edition that `place` is, or that holds it.
pub fn edition_of(set: &ChapterSet, place: Place) -> Option<usize> {
    match holder_of(set, place)? {
        Place::Edition(index) => Some(index),
        holder @ Place::Chapter(_) => edition_of(set, holder),
    }
}

pub fn chapters_within(set: &ChapterSet, place: Place) -> usize {
    fn count(atoms: &[ChapterAtom]) -> usize {
        atoms.iter().map(|atom| 1 + count(&atom.children)).sum()
    }
    siblings(set, place).map_or(0, count)
}

pub fn change_chapter(set: &mut ChapterSet, uid: u64, change: impl FnOnce(&mut ChapterAtom)) {
    if let Some((siblings, at)) = find(set, uid) {
        change(&mut siblings[at]);
        keep_in_time_order(set);
    }
}

/// Only one edition is the default, so making one the default takes it from the others.
pub fn make_default(set: &mut ChapterSet, index: usize) {
    for (at, edition) in set.editions.iter_mut().enumerate() {
        edition.default = at == index;
    }
}

pub fn change_edition(
    set: &mut ChapterSet,
    index: usize,
    change: impl FnOnce(&mut ChapterEdition),
) {
    if let Some(edition) = set.editions.get_mut(index) {
        change(edition);
        keep_in_time_order(set);
    }
}

pub fn names_at(set: &ChapterSet, place: Place) -> &[ChapterDisplay] {
    match place {
        Place::Edition(index) => set.editions.get(index).map_or(&[], |e| &e.displays),
        Place::Chapter(uid) => chapter(set, uid).map_or(&[], |c| &c.displays),
    }
}

pub fn change_names(
    set: &mut ChapterSet,
    place: Place,
    change: impl FnOnce(&mut Vec<ChapterDisplay>),
) {
    match place {
        Place::Edition(index) => change_edition(set, index, |e| change(&mut e.displays)),
        Place::Chapter(uid) => change_chapter(set, uid, |c| change(&mut c.displays)),
    }
}

/// Changes the name that the list shows. An empty one removes it.
pub fn rename(set: &mut ChapterSet, place: Place, name: &str, language: &str) {
    change_names(set, place, |names| set_first_name(names, name, language));
}

fn set_first_name(names: &mut Vec<ChapterDisplay>, name: &str, language: &str) {
    match (names.first_mut(), name.trim()) {
        (Some(_), "") => {
            names.remove(0);
        }
        (None, "") => {}
        (Some(first), name) => first.title = name.to_owned(),
        (None, name) => names.push(ChapterDisplay {
            title: name.to_owned(),
            language_bcp47: language.to_owned(),
            language_legacy: None,
        }),
    }
}

/// A file keeps an edition only beside a chapter or an edition with settings of its own.
pub fn can_add_edition(set: &ChapterSet) -> bool {
    !set.is_empty() || set.editions.iter().any(|edition| edition.uid.is_some())
}

/// Adds a chapter after `place`, or to the edition that it is.
pub fn add_chapter_at(
    set: &mut ChapterSet,
    place: Place,
    start_ms: i64,
    name: ChapterDisplay,
) -> Place {
    if set.editions.is_empty() {
        set.editions.push(ChapterEdition {
            default: true,
            ..ChapterEdition::default()
        });
    }
    let uid = (1..)
        .find(|uid| chapter(set, *uid).is_none())
        .unwrap_or_default();
    let added = ChapterAtom {
        uid: Some(uid),
        start_ns: from_ms(start_ms),
        end_ns: None,
        hidden: false,
        enabled: true,
        displays: vec![name],
        children: Vec::new(),
    };
    let holder = holder_of(set, place).unwrap_or(Place::Edition(0));
    put(set, added, holder, place);
    Place::Chapter(uid)
}

/// The chapter that starts at `start_ms` where [`add_chapter_at`] would add one.
pub fn starting_at(set: &ChapterSet, place: Place, start_ms: i64) -> Option<Place> {
    let siblings = siblings(set, holder_of(set, place)?)?.iter();
    let mut starting = siblings.filter(|atom| nearest_ms(atom.start_ns) == start_ms);
    starting.next()?.uid.map(Place::Chapter)
}

/// The chapter that `ms` is in, in the default edition.
pub fn playing_at(set: &ChapterSet, ms: i64) -> Option<Place> {
    let rows = crate::chapters::chapter_rows(set).into_iter();
    let started = rows.filter(|row| row.start_ms <= ms);
    started
        .max_by_key(|row| row.start_ms)?
        .uid
        .map(Place::Chapter)
}

fn holder_of(set: &ChapterSet, place: Place) -> Option<Place> {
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
        Place::Edition(index) => (index < set.editions.len()).then_some(place),
        Place::Chapter(uid) => {
            let mut editions = set.editions.iter().enumerate();
            editions.find_map(|(at, e)| find(&e.atoms, uid, Place::Edition(at)))
        }
    }
}

fn siblings(set: &ChapterSet, holder: Place) -> Option<&[ChapterAtom]> {
    Some(match holder {
        Place::Edition(index) => &set.editions.get(index)?.atoms,
        Place::Chapter(uid) => &chapter(set, uid)?.children,
    })
}

fn siblings_mut(set: &mut ChapterSet, holder: Place) -> Option<&mut Vec<ChapterAtom>> {
    match holder {
        Place::Edition(index) => set.editions.get_mut(index).map(|e| &mut e.atoms),
        Place::Chapter(uid) => {
            let (siblings, at) = find(set, uid)?;
            Some(&mut siblings[at].children)
        }
    }
}

fn put(set: &mut ChapterSet, chapter: ChapterAtom, holder: Place, after: Place) {
    if let Some(siblings) = siblings_mut(set, holder) {
        let mut chapters = siblings.iter();
        let at = chapters.position(|atom| atom.uid.map(Place::Chapter) == Some(after));
        siblings.insert(at.map_or(siblings.len(), |at| at + 1), chapter);
        keep_in_time_order(set);
    }
}

fn take(set: &mut ChapterSet, uid: u64) -> Option<ChapterAtom> {
    let (siblings, at) = find(set, uid)?;
    Some(siblings.remove(at))
}

pub fn can_delete(set: &ChapterSet, place: Place) -> bool {
    match place {
        Place::Chapter(uid) => chapter(set, uid).is_some(),
        Place::Edition(index) => set.editions.len() > 1 && index < set.editions.len(),
    }
}

/// Deletes a chapter with the ones in it, or an edition with its chapters unless it is the only one.
pub fn delete_at(set: &mut ChapterSet, place: Place) {
    if !can_delete(set, place) {
        return;
    }
    match place {
        Place::Chapter(uid) => {
            take(set, uid);
        }
        Place::Edition(index) => {
            if set.editions.remove(index).default {
                make_default(set, 0);
            }
        }
    }
}

pub fn can_move(set: &ChapterSet, uid: u64, into: Place) -> bool {
    let mut holder = Some(into);
    while let Some(Place::Chapter(at)) = holder {
        if at == uid {
            return false;
        }
        holder = holder_of(set, Place::Chapter(at));
    }
    holder.is_some() && holder_of(set, Place::Chapter(uid)).is_some_and(|h| h != into)
}

/// Puts a chapter, with the ones in it, in an edition or another chapter.
pub fn move_into(set: &mut ChapterSet, uid: u64, into: Place) {
    if !can_move(set, uid, into) {
        return;
    }
    let holder = holder_of(set, Place::Chapter(uid)).unwrap_or(into);
    if let Some(chapter) = take(set, uid) {
        put(set, chapter, into, holder);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
}

/// The chapters with `uid` one place up or down in an ordered edition's order of playback. Other
/// editions stay in time order.
pub fn stepped(set: &ChapterSet, uid: u64, step: Step) -> Option<ChapterSet> {
    let edition = edition_of(set, Place::Chapter(uid))?;
    if !set.editions[edition].ordered {
        return None;
    }
    let mut moved = set.clone();
    let (siblings, at) = find(&mut moved, uid)?;
    let to = match step {
        Step::Up => at.checked_sub(1)?,
        Step::Down => at + 1,
    };
    if to >= siblings.len() {
        return None;
    }
    siblings.swap(at, to);
    Some(moved)
}

/// Makes an edition play in its own order, where each chapter needs an end: one without gets the
/// next start, and the last `video_end_ms`.
pub fn set_ordered(set: &mut ChapterSet, index: usize, ordered: bool, video_end_ms: Option<i64>) {
    change_edition(set, index, |edition| {
        edition.ordered = ordered;
        if ordered {
            fill_ends(&mut edition.atoms, video_end_ms.map(from_ms));
        }
    });
}

fn fill_ends(atoms: &mut [ChapterAtom], last_end_ns: Option<u64>) {
    let starts: BTreeSet<u64> = atoms.iter().map(|atom| atom.start_ns).collect();
    for atom in atoms {
        let next = starts.range(atom.start_ns + 1..).next().copied();
        let end = next.or(last_end_ns).filter(|end| *end > atom.start_ns);
        atom.end_ns = atom.end_ns.or(end);
        fill_ends(&mut atom.children, atom.end_ns);
    }
}

/// The chapter before it in the same edition or chapter.
pub fn nests_into(set: &ChapterSet, uid: u64) -> Option<Place> {
    let siblings = siblings(set, holder_of(set, Place::Chapter(uid))?)?;
    let at = siblings.iter().position(|atom| atom.uid == Some(uid))?;
    siblings[..at].last()?.uid.map(Place::Chapter)
}

/// Where the chapter that holds it is.
pub fn moves_out_to(set: &ChapterSet, uid: u64) -> Option<Place> {
    let holder = holder_of(set, Place::Chapter(uid))?;
    matches!(holder, Place::Chapter(_)).then_some(())?;
    holder_of(set, holder)
}

/// Names every chapter of an edition after `pattern`, where `{n}` is its number. An empty one
/// removes the names.
pub fn renumber(set: &mut ChapterSet, edition: usize, pattern: &str, language: &str) {
    fn name(atoms: &mut [ChapterAtom], number: &mut usize, pattern: &str, language: &str) {
        for atom in atoms {
            *number += 1;
            let title = pattern.replace("{n}", &number.to_string());
            set_first_name(&mut atom.displays, &title, language);
            name(&mut atom.children, number, pattern, language);
        }
    }
    change_edition(set, edition, |edition| {
        name(&mut edition.atoms, &mut 0, pattern, language);
    });
}

/// Whether the chapters stay apart: starts before 0:00 become 0:00, so only one may.
pub fn can_shift(set: &ChapterSet, by_ms: i64) -> bool {
    let shifted = |ns: u64| i128::from(ns) + i128::from(by_ms) * i128::from(NS_PER_MS);
    set.editions.iter().all(|edition| {
        let mut at_zero = BTreeSet::new();
        let mut ends_stay = true;
        for_each(&edition.atoms, &mut |atom| {
            if shifted(atom.start_ns) <= 0 {
                at_zero.insert(atom.start_ns);
            }
            ends_stay &= atom.end_ns.is_none_or(|end| shifted(end) > 0);
        });
        ends_stay && at_zero.len() < 2
    })
}

pub fn shift(set: &mut ChapterSet, by_ms: i64) {
    shift_chapters(set, by_ms);
    keep_in_time_order(set);
}

fn for_each(atoms: &[ChapterAtom], visit: &mut impl FnMut(&ChapterAtom)) {
    for atom in atoms {
        visit(atom);
        for_each(&atom.children, visit);
    }
}

pub fn default_place(set: &ChapterSet) -> Place {
    Place::Edition(default_edition(set).unwrap_or(0))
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

/// [`parse_time`] with an optional sign.
pub fn parse_signed_time(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix(['-', '\u{2212}']) {
        Some(time) => parse_time(time).map(|ms| -ms),
        None => parse_time(text.strip_prefix('+').unwrap_or(text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chapters::snap_times;

    fn named(title: &str) -> ChapterDisplay {
        ChapterDisplay {
            title: title.into(),
            language_bcp47: "en".into(),
            language_legacy: None,
        }
    }

    fn tree(set: &ChapterSet) -> Vec<(usize, String)> {
        let rows = tree_rows(set).into_iter();
        rows.map(|row| (row.depth, row.name.unwrap_or_default()))
            .collect()
    }

    fn row(depth: usize, name: &str) -> (usize, String) {
        (depth, name.to_owned())
    }

    fn uid(place: Place) -> u64 {
        match place {
            Place::Chapter(uid) => uid,
            Place::Edition(_) => panic!("an edition"),
        }
    }

    #[test]
    fn chapters_nest_move_and_stay_in_time_order() {
        let mut set = ChapterSet::default();
        let first = Place::Edition(0);
        let part = add_chapter_at(&mut set, first, 60_000, named("Part"));
        let intro = add_chapter_at(&mut set, part, 0, named("Intro"));
        let verse = add_chapter_at(&mut set, first, 90_000, named("Verse"));
        assert_eq!(nests_into(&set, uid(intro)), None);
        assert_eq!(nests_into(&set, uid(verse)), Some(part));
        move_into(&mut set, uid(verse), part);
        move_into(&mut set, uid(part), verse);
        move_into(&mut set, uid(part), part);
        assert_eq!(
            tree(&set),
            [row(0, "Intro"), row(0, "Part"), row(1, "Verse")]
        );
        assert_eq!(moves_out_to(&set, uid(verse)), Some(first));
        assert_eq!(playing_at(&set, 59_999), Some(intro));
        assert_eq!(playing_at(&set, 90_000), Some(verse));

        change_chapter(&mut set, uid(part), |part| part.start_ns = 0);
        change_chapter(&mut set, uid(intro), |intro| {
            intro.start_ns = from_ms(5_000)
        });
        renumber(&mut set, 0, "Chapter {n}", "en");
        set.editions.push(ChapterEdition::default());
        move_into(&mut set, uid(intro), Place::Edition(1));
        let moved = [
            row(0, ""),
            row(1, "Chapter 1"),
            row(2, "Chapter 2"),
            row(0, ""),
            row(1, "Chapter 3"),
        ];
        assert_eq!(tree(&set), moved);

        delete_at(&mut set, first);
        delete_at(&mut set, first);
        assert!(set.editions[0].default);
        assert_eq!(tree(&set), [row(0, "Chapter 3")]);
    }

    #[test]
    fn an_ordered_edition_gets_ends_and_keeps_its_own_order() {
        let mut set = ChapterSet::default();
        let edition = Place::Edition(0);
        let early = add_chapter_at(&mut set, edition, 0, named("Early"));
        let late = add_chapter_at(&mut set, edition, 9_000, named("Late"));
        assert_eq!(stepped(&set, uid(late), Step::Up), None);

        set_ordered(&mut set, 0, true, Some(20_000));
        let ends: Vec<_> = tree_rows(&set).iter().map(|row| row.end_ms).collect();
        assert_eq!(ends, [Some(9_000), Some(20_000)]);
        set = stepped(&set, uid(late), Step::Up).expect("a place before it");
        assert_eq!(tree(&set), [row(0, "Late"), row(0, "Early")]);
        assert_eq!(stepped(&set, uid(late), Step::Up), None);
        assert_eq!(stepped(&set, uid(early), Step::Down), None);
    }

    #[test]
    fn a_chapter_that_mkvmerge_would_refuse_says_why() {
        let mut set = ChapterSet::default();
        let part = add_chapter_at(&mut set, Place::Edition(0), 1_000, named("Part"));
        assert_eq!(fault_at(&set, part), None);
        change_edition(&mut set, 0, |edition| edition.ordered = true);
        let no_end = Some(ChapterFault::NoEndInOrderedEdition);
        assert_eq!(fault_at(&set, part), no_end);
        let end_at = |set: &mut ChapterSet, ms| {
            change_chapter(set, uid(part), |part| part.end_ns = Some(from_ms(ms)));
        };
        end_at(&mut set, 1_000);
        let too_early = Some(ChapterFault::EndsAtOrBeforeItsStart);
        assert_eq!(fault_at(&set, part), too_early);
        end_at(&mut set, 1_001);
        change_names(&mut set, part, |names| names.push(named("Again")));
        let twice = Some(ChapterFault::TwoNamesInOneLanguage);
        assert_eq!(fault_at(&set, part), twice);
    }

    #[test]
    fn a_shift_never_puts_two_chapters_together() {
        let mut set = ChapterSet::default();
        add_chapter_at(&mut set, Place::Edition(0), 0, named("Intro"));
        add_chapter_at(&mut set, Place::Edition(0), 30_000, named("Part A"));
        assert!(can_shift(&set, -29_999));
        assert!(!can_shift(&set, -30_000));
        assert!(can_shift(&set, 30_000));
    }

    #[test]
    fn a_snap_moves_an_end_with_the_start_it_meets() {
        let mut set = ChapterSet::default();
        let first = add_chapter_at(&mut set, Place::Edition(0), 0, named("Intro"));
        change_chapter(&mut set, uid(first), |part| {
            part.end_ns = Some(from_ms(60_010))
        });
        let next = add_chapter_at(&mut set, Place::Edition(0), 60_010, named("Part A"));
        let frame = |ms: i64| Some(ms / 40 * 40);
        snap_times(&mut set, frame, frame);
        let end = chapter(&set, uid(first)).unwrap().end_ns;
        assert_eq!(end, Some(from_ms(60_000)));
        assert_eq!(chapter(&set, uid(next)).unwrap().start_ns, from_ms(60_000));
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
        assert_eq!(parse_signed_time("-0:00:01.5"), Some(-1_500));
        assert_eq!(parse_signed_time("+2"), Some(2_000));
        assert_eq!(parse_signed_time("--2"), None);
    }
}
