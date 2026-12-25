use crate::binding::HssBinding;
use crate::project::OriginKind;
use hikari_ass::KARA_FROM_KEY;
use hikari_document::SubtitleDocument;
use hikari_hss::{EFFECT_FROM_KEY, has_karaoke_tags};
use hikari_subtitle::{GroupMarker, Line, LineId};
use std::borrow::Cow;
use std::collections::HashSet;

/// What a Line is for. A Line a `.hss` doesn't mark is read as ASS import reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineKind {
    Line,
    Comment,
    Karaoke,
    /// The kanji or the translation of a karaoke block.
    KaraokePart,
    Generated,
    /// A karaoke template, its code or a node graph.
    Template,
    /// Names a group of Lines.
    Group,
}

/// Tells the [`LineKind`] of a Document's Lines.
pub struct LineKinds<'a> {
    binding: Option<&'a HssBinding>,
    templates: Templates<'a>,
}

impl<'a> LineKinds<'a> {
    pub fn of(document: &'a SubtitleDocument) -> Self {
        Self {
            binding: HssBinding::of(document),
            templates: Templates::of(document),
        }
    }

    pub fn kind(&self, line: &Line) -> LineKind {
        match self.origin(line) {
            Some(OriginKind::Karaoke { .. }) => LineKind::Karaoke,
            Some(OriginKind::KaraokePart(_)) => LineKind::KaraokePart,
            Some(OriginKind::Included {
                shows: shows @ (LineKind::Karaoke | LineKind::KaraokePart),
                ..
            }) => *shows,
            Some(OriginKind::Included { shows, .. }) => match self.templates.infer(line) {
                LineKind::Line | LineKind::Comment => *shows,
                inferred => inferred,
            },
            Some(OriginKind::Own { .. } | OriginKind::Group { .. }) | None => {
                self.templates.infer(line)
            }
        }
    }

    /// The file a Line is included from, relative to the open file.
    pub fn included_from(&self, line: &Line) -> Option<&'a str> {
        match self.origin(line) {
            Some(OriginKind::Included { file, .. }) => Some(file),
            _ => None,
        }
    }

    fn origin(&self, line: &Line) -> Option<&'a OriginKind> {
        Some(&self.binding?.origin(line.id)?.kind)
    }
}

const TEMPLATES: &[&str] = &["template", "code", "mixin"];

/// The Styles that templates and graphs in ASS Lines run on.
struct Templates<'a> {
    every_style: bool,
    styles: HashSet<&'a [u8]>,
}

impl<'a> Templates<'a> {
    fn of(document: &'a SubtitleDocument) -> Self {
        let mut found = Self {
            every_style: false,
            styles: HashSet::new(),
        };
        for line in document.lines().filter(|line| line.comment) {
            let effect = effect_of(line);
            let is_template = TEMPLATES.iter().any(|word| effect_is(&effect, word));
            if is_template && effect.split_whitespace().any(|word| word == "all") {
                found.every_style = true;
            } else if is_template || effect_is(&effect, "graph") {
                found.styles.insert(&line.style);
            }
        }
        found
    }

    fn infer(&self, line: &Line) -> LineKind {
        if line.group == GroupMarker::Description {
            return LineKind::Group;
        }
        let effect = effect_of(line);
        let is_any = |words: &[&str]| words.iter().any(|word| effect_is(&effect, word));
        if line.comment && (is_any(TEMPLATES) || is_any(&["graph"])) {
            return LineKind::Template;
        }
        let made_from = |key: &[u8]| key == KARA_FROM_KEY || key == EFFECT_FROM_KEY;
        if line.generated_from() != LineId(0)
            || is_any(&["fx"])
            || line.extra().iter().any(|entry| made_from(&entry.key))
        {
            return LineKind::Generated;
        }
        let says_karaoke = effect.eq_ignore_ascii_case("karaoke");
        if line.comment {
            let runs = self.every_style || self.styles.contains(line.style.as_slice());
            return if says_karaoke && runs {
                LineKind::Karaoke
            } else {
                LineKind::Comment
            };
        }
        let is_karaoke = (effect.is_empty() || says_karaoke)
            && has_karaoke_tags(&String::from_utf8_lossy(&line.text));
        if is_karaoke {
            LineKind::Karaoke
        } else {
            LineKind::Line
        }
    }
}

fn effect_of(line: &Line) -> Cow<'_, str> {
    match String::from_utf8_lossy(&line.effect) {
        Cow::Borrowed(effect) => Cow::Borrowed(effect.trim()),
        Cow::Owned(effect) => Cow::Owned(effect.trim().to_owned()),
    }
}

fn effect_is(effect: &str, word: &str) -> bool {
    effect
        .strip_prefix(word)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}
