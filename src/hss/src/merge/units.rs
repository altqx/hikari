use crate::merge::order::{Weave, moved_keys};
use crate::merge::sequence::merge_sequence;
use crate::model::HssBlock;
use std::collections::{HashMap, HashSet};

pub const HEAD: &str = "head";
const LEADING_COMMENT: &str = "#";
const TRAILING_COMMENT: &str = "# end";
const TEXT: &str = ">";
const WAS: &str = "was-";
const WAS_TEXT: &str = "was-text";
const AT: &str = "at";
const SOURCE_TIMES: &str = "source-times";
pub const SYLLABLES: &str = "syllables";

/// One separately mergeable stretch of a block's canonical text; the units in order give the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub key: String,
    pub text: String,
}

impl Unit {
    /// The unit's value without its key, indent or text marker.
    pub fn value(&self) -> String {
        let field = self.key.split(' ').next().unwrap_or_default();
        self.text
            .lines()
            .filter_map(|line| {
                if line.starts_with('#') {
                    return self.key.starts_with('#').then_some(line);
                }
                if line == format!("{field}:") {
                    return None;
                }
                Some(
                    line.strip_prefix("> ")
                        .or_else(|| line.strip_prefix(field)?.strip_prefix(": "))
                        .or_else(|| (line == ">").then_some(""))
                        .or_else(|| line.strip_prefix("  "))
                        .unwrap_or_else(|| line.trim_start()),
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockShape {
    Header,
    Timed,
    Titled(&'static str),
    Template,
    Effect,
    Motion,
    Change,
    Ass,
    Plain,
    Whole,
}

impl BlockShape {
    pub fn of(block: &HssBlock) -> Self {
        match block {
            HssBlock::Line(_) | HssBlock::Karaoke(_) => Self::Timed,
            HssBlock::Group(_) | HssBlock::Graph(_) => Self::Titled("name"),
            HssBlock::Note(_) => Self::Titled("time"),
            HssBlock::Chapter(_) => Self::Titled("start"),
            HssBlock::Effect(_) => Self::Effect,
            HssBlock::Template(_) => Self::Template,
            HssBlock::Motion(_) => Self::Motion,
            HssBlock::Change(_) => Self::Change,
            HssBlock::Ass(_) => Self::Ass,
            HssBlock::Unknown(_) | HssBlock::Comment(_) => Self::Whole,
            HssBlock::Style(_)
            | HssBlock::Edition(_)
            | HssBlock::Mux(_)
            | HssBlock::MuxTrack(_)
            | HssBlock::MuxAttachment(_)
            | HssBlock::Plugin(_) => Self::Plain,
        }
    }

    /// What tells apart several fields with the same key, so that each merges on its own.
    fn entry<'a>(self, key: &str, value: &'a str) -> Option<&'a str> {
        let without_last_word = || value.rsplit_once(' ').map_or("", |(rest, _)| rest);
        match (self, key) {
            (Self::Header, "requires" | "automation")
            | (Self::Template, "style" | "actor")
            | (Self::Effect | Self::Motion, "source") => Some(value),
            (Self::Header, "font-file" | "graphic-file") | (Self::Template, "loop") => {
                Some(without_last_word())
            }
            (Self::Ass, "info") => Some(value.split(':').next().unwrap_or(value)),
            (Self::Ass, "data") => Some(without_last_word()),
            _ => None,
        }
    }
}

struct Reader {
    shape: BlockShape,
    units: Vec<Unit>,
    comments: String,
}

impl Reader {
    fn push(&mut self, key: String, text: &str) {
        let text = std::mem::take(&mut self.comments) + text;
        match self.units.iter_mut().find(|unit| unit.key == key) {
            Some(unit) => unit.text.push_str(&text),
            None => self.units.push(Unit { key, text }),
        }
    }

    fn continue_last(&mut self, line: &str) {
        let text = std::mem::take(&mut self.comments) + line;
        match self.units.last_mut() {
            Some(unit) => unit.text.push_str(&text),
            None => self.push(HEAD.to_owned(), &text),
        }
    }

    fn head(&mut self, line: &str) {
        if !self.comments.is_empty() {
            self.push(LEADING_COMMENT.to_owned(), "");
        }
        let split = match self.shape {
            BlockShape::Timed | BlockShape::Titled(_) | BlockShape::Effect => {
                line.find(']').map(|i| i + 1).or_else(|| line.find(' '))
            }
            _ => None,
        };
        let Some((name, rest)) = split.map(|at| line.split_at(at)) else {
            self.push(HEAD.to_owned(), line);
            return;
        };
        self.push(HEAD.to_owned(), name);
        match self.shape {
            BlockShape::Timed => {
                let (start, end) = rest.split_at(rest.rfind(' ').unwrap_or(0));
                self.push("start".to_owned(), start);
                self.push("end".to_owned(), end);
            }
            BlockShape::Titled(title) => self.push(title.to_owned(), rest),
            _ => self.push("kind".to_owned(), rest),
        }
    }

    fn line(&mut self, line: &str) {
        if line.starts_with('#') {
            self.comments.push_str(line);
        } else if line.starts_with(' ') || line == "\n" {
            self.continue_last(line);
        } else if line.starts_with('>') {
            self.push(TEXT.to_owned(), line);
        } else if line.starts_with('~') || line == "/\n" {
            self.push(SYLLABLES.to_owned(), line);
        } else {
            let line_text = line.trim_end_matches('\n');
            let (key, value) = line_text.split_once(": ").unwrap_or((line_text, ""));
            let key = key.trim_end_matches(':');
            let key = match self.shape.entry(key, value) {
                Some(entry) => format!("{key} {entry}"),
                None => key.to_owned(),
            };
            self.push(key, line);
        }
    }
}

pub fn units(shape: BlockShape, canonical: &str) -> Vec<Unit> {
    if shape == BlockShape::Whole {
        return vec![Unit {
            key: "content".to_owned(),
            text: canonical.to_owned(),
        }];
    }
    let mut reader = Reader {
        shape,
        units: Vec::new(),
        comments: String::new(),
    };
    let mut lines = canonical.split_inclusive('\n');
    for line in lines.by_ref() {
        if !line.starts_with('#') {
            reader.head(line);
            break;
        }
        reader.comments.push_str(line);
    }
    lines.for_each(|line| reader.line(line));
    if !reader.comments.is_empty() {
        reader.push(TRAILING_COMMENT.to_owned(), "");
    }
    reader.units
}

pub struct MergedUnit {
    pub key: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
    pub changed: bool,
}

impl MergedUnit {
    pub fn conflicts(&self) -> bool {
        self.ours != self.theirs
    }
}

enum Taken {
    Ours,
    Theirs,
}

/// The field that says nothing without `key`, where a block has it.
fn read_together_with(key: &str) -> String {
    match key {
        TEXT => WAS_TEXT.to_owned(),
        WAS_TEXT => TEXT.to_owned(),
        AT => SOURCE_TIMES.to_owned(),
        SOURCE_TIMES => AT.to_owned(),
        _ => key
            .strip_prefix(WAS)
            .map_or_else(|| format!("{WAS}{key}"), str::to_owned),
    }
}

/// The side that both halves come from. `None` when the sides give the Line different values. A moment counts from
/// the times beside it, so either side's is right.
fn side_of_both(key: &str, [base, ours, theirs]: [[Option<&str>; 2]; 3]) -> Option<Taken> {
    let value = usize::from(key.starts_with(WAS));
    if theirs == base {
        Some(Taken::Ours)
    } else if ours == base {
        Some(Taken::Theirs)
    } else if ours[value] == theirs[value] || [AT, SOURCE_TIMES].contains(&key) {
        Some(Taken::Ours)
    } else {
        None
    }
}

pub fn merge_units(base: &[Unit], ours: &[Unit], theirs: &[Unit]) -> Vec<MergedUnit> {
    let [in_base, in_ours, in_theirs] = [base, ours, theirs].map(by_key);
    let [base_keys, our_keys, their_keys] = [base, ours, theirs].map(keys);
    let mut moved = moved_keys(&base_keys, &their_keys);
    for key in moved_keys(&base_keys, &our_keys) {
        moved.remove(&key);
    }
    let kept: HashSet<String> = our_keys.iter().chain(&their_keys).cloned().collect();
    let order = Weave {
        ours: &our_keys,
        theirs: &their_keys,
        kept: &kept,
        taken_from_theirs: &moved,
    }
    .keys(
        |key| !in_base.contains_key(key.as_str()) && !in_theirs.contains_key(key.as_str()),
        |mine, _| mine != TEXT,
    );
    order
        .into_iter()
        .filter_map(|key| {
            let [b, o, t] =
                [&in_base, &in_ours, &in_theirs].map(|side| side.get(key.as_str()).copied());
            let other_key = read_together_with(&key);
            let other = |side: &HashMap<&str, &str>| side.contains_key(other_key.as_str());
            let is_half = other(&in_base) || other(&in_ours) || other(&in_theirs);
            let (mine, other) = if is_half {
                let halves = [&in_base, &in_ours, &in_theirs]
                    .map(|side| [key.as_str(), &other_key].map(|key| side.get(key).copied()));
                let owned = |half: Option<&str>| half.map(str::to_owned);
                match side_of_both(&key, halves) {
                    Some(Taken::Ours) => (owned(o), owned(o)),
                    Some(Taken::Theirs) => (owned(t), owned(t)),
                    None => (owned(o), owned(t)),
                }
            } else if o == t || t == b {
                (o.map(str::to_owned), o.map(str::to_owned))
            } else if o == b {
                (t.map(str::to_owned), t.map(str::to_owned))
            } else if let Some(text) = merged_text(&key, b, o, t) {
                (Some(text.clone()), Some(text))
            } else {
                (o.map(str::to_owned), t.map(str::to_owned))
            };
            let unit = MergedUnit {
                base: b.map(str::to_owned),
                changed: o != b || t != b,
                ours: mine,
                theirs: other,
                key,
            };
            (unit.ours.is_some() || unit.theirs.is_some()).then_some(unit)
        })
        .collect()
}

pub fn changed_keys(old: &[Unit], new: &[Unit]) -> Vec<String> {
    let (in_old, in_new) = (by_key(old), by_key(new));
    let gone = old.iter().filter(|u| !in_new.contains_key(u.key.as_str()));
    new.iter()
        .filter(|u| in_old.get(u.key.as_str()) != Some(&u.text.as_str()))
        .chain(gone)
        .map(|u| u.key.clone())
        .collect()
}

/// The syllables that differ, of two values of [`SYLLABLES`]. `None` where a side only has the ones that are the same.
pub fn changed_syllables(old: &str, new: &str) -> (Option<String>, Option<String>) {
    let [old, new] = [old, new].map(|value| {
        let value = value.to_owned() + "\n";
        pieces(SYLLABLES, &value)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    let same = |(a, b): &(&String, &String)| a == b;
    let head = old.iter().zip(&new).take_while(same).count();
    let (old, new) = (&old[head..], &new[head..]);
    let ends = old.iter().rev().zip(new.iter().rev());
    let tail = ends.take_while(same).count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let is_other = |at: &usize| old.len() != new.len() || old[*at] != new[*at];
    let shown = |side: &[String]| {
        let kept = (0..side.len()).filter(is_other).map(|at| &*side[at]);
        let text: String = kept.collect();
        Some(text.trim_end_matches('\n').to_owned()).filter(|text| !text.is_empty())
    };
    (shown(old), shown(new))
}

fn by_key(units: &[Unit]) -> HashMap<&str, &str> {
    units
        .iter()
        .map(|u| (u.key.as_str(), u.text.as_str()))
        .collect()
}

fn keys(units: &[Unit]) -> Vec<String> {
    units.iter().map(|u| u.key.clone()).collect()
}

fn merged_text(
    key: &str,
    base: Option<&str>,
    ours: Option<&str>,
    theirs: Option<&str>,
) -> Option<String> {
    let [base, ours, theirs] = [base?, ours?, theirs?].map(|text| pieces(key, text));
    merge_sequence(&base, &ours, &theirs).map(|merged| merged.concat())
}

fn pieces<'a>(key: &str, text: &'a str) -> Vec<&'a str> {
    if key != SYLLABLES {
        return text.split_inclusive('\n').collect();
    }
    let mut cuts = vec![0];
    let mut offset = 0;
    let mut comments_from = None;
    for line in text.split_inclusive('\n') {
        if line.starts_with('#') {
            comments_from.get_or_insert(offset);
        } else {
            if line.starts_with('~') && offset > 0 {
                cuts.push(comments_from.unwrap_or(offset));
            }
            comments_from = None;
        }
        offset += line.len();
    }
    cuts.push(text.len());
    cuts.windows(2).map(|w| &text[w[0]..w[1]]).collect()
}
