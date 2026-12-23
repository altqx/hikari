use hikari_automation::template_holds_lua;
use hikari_hss::{HssBlock, KaraokeBlock, TemplateBlock};
use hikari_subtitle::Line;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

/// Names one piece of Lua: any change to its code gives another name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LuaCodeId(String);

impl LuaCodeId {
    /// The name of the code made of `parts`, in their order.
    pub fn of<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut hasher = Sha256::new();
        for part in parts {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        let mut name = String::with_capacity(64);
        for byte in hasher.finalize() {
            let _ = write!(name, "{byte:02x}");
        }
        Self(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Reads a name written by [`Self::as_str`].
    pub fn parse(text: &str) -> Option<Self> {
        let digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        (text.len() == 64 && text.bytes().all(digit)).then(|| Self(text.to_owned()))
    }
}

/// Which of a file's Lua may run. A generator asks right before it runs its code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LuaPermission {
    /// The file is in a Trusted folder, or `--trust` was given.
    Allowed,
    /// The user said yes to this code.
    Only(Arc<BTreeSet<LuaCodeId>>),
    #[default]
    Denied,
}

impl LuaPermission {
    pub fn allows(&self, code: &LuaCodeId) -> bool {
        match self {
            Self::Allowed => true,
            Self::Only(codes) => codes.contains(code),
            Self::Denied => false,
        }
    }
}

fn is_filled_into_code(karaoke: &Line) -> impl Iterator<Item = &[u8]> {
    [&karaoke.style[..], &karaoke.actor[..]]
        .into_iter()
        .filter(|field| field.contains(&b'!'))
}

/// The Lua that a file's templates run together, `None` when they hold none.
pub fn templates_code(
    templates: &[&TemplateBlock],
    karaoke: &[&KaraokeBlock],
) -> Option<LuaCodeId> {
    let lines: Vec<(&str, Line)> = templates
        .iter()
        .flat_map(|t| {
            let templater = t.templater.as_str();
            t.aegisub_lines()
                .into_iter()
                .map(move |line| (templater, line))
        })
        .collect();
    let sources: Vec<Line> = karaoke.iter().flat_map(|k| k.template_sources()).collect();
    let fields: BTreeSet<&[u8]> = sources.iter().flat_map(is_filled_into_code).collect();
    if lines.is_empty()
        || (fields.is_empty() && !lines.iter().any(|(_, line)| template_holds_lua(line)))
    {
        return None;
    }
    let code = lines.iter().flat_map(|(templater, line)| {
        [templater.as_bytes(), &line.style, &line.effect, &line.text]
    });
    Some(LuaCodeId::of(code.chain(fields)))
}

/// What the templates among `blocks` ask to run, as [`templates_code`] names it.
pub fn templates_code_of(blocks: &[HssBlock]) -> Option<LuaCodeId> {
    let templates: Vec<&TemplateBlock> = blocks
        .iter()
        .filter_map(|block| match block {
            HssBlock::Template(template) => Some(template),
            _ => None,
        })
        .collect();
    let karaoke: Vec<&KaraokeBlock> = blocks
        .iter()
        .filter_map(|block| match block {
            HssBlock::Karaoke(karaoke) if !karaoke.comment => Some(karaoke),
            _ => None,
        })
        .collect();
    templates_code(&templates, &karaoke)
}
