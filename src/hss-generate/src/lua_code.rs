use hikari_automation::{lua_of_graph, template_holds_lua};
use hikari_hss::{
    GraphBlock, HssBlock, KaraokeBlock, TemplateBlock, TemplateBlockSubtitleExt, TemplateKind,
};
use hikari_node_effects::{holds_lua, parse_graph};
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

/// The Lines of `template` as the templater runs them.
pub(crate) fn lines_to_run(template: &TemplateBlock) -> Vec<Line> {
    let mut lines = template.aegisub_subtitle_lines();
    if template.kind == TemplateKind::Code {
        for line in &mut lines {
            line.text = template.body.join("\n").into_bytes();
        }
    }
    lines
}

fn fills_in_names(line: &Line) -> bool {
    let text = line.text.to_ascii_lowercase();
    let has = |name: &[u8]| text.windows(name.len()).any(|part| part == name);
    has(b"$style") || has(b"$actor")
}

/// The texts that `$style` and `$actor` stand for. They are filled in before a template's `!code!`
/// is looked for, so they can be a part of it.
pub(crate) fn names_of(karaoke: &KaraokeBlock) -> [&str; 4] {
    [
        &karaoke.style,
        &karaoke.actor,
        karaoke.kanji_style.as_deref().unwrap_or_default(),
        karaoke.translation_style.as_deref().unwrap_or_default(),
    ]
}

/// The Lua that a file's templates run together, `None` when they hold none.
pub fn templates_code(
    templates: &[&TemplateBlock],
    karaoke: &[&KaraokeBlock],
) -> Option<LuaCodeId> {
    let lines = template_lines(templates);
    let names = names_in_code(&lines, karaoke);
    if names.is_empty() && !lines.iter().any(|(_, line)| template_holds_lua(line)) {
        return None;
    }
    let code = lines.iter().flat_map(|(templater, line)| {
        [templater.as_bytes(), &line.style, &line.effect, &line.text]
    });
    Some(LuaCodeId::of(
        code.chain(names.iter().flatten().map(|name| name.as_bytes())),
    ))
}

fn template_lines<'a>(templates: &[&'a TemplateBlock]) -> Vec<(&'a str, Line)> {
    let lines = templates.iter().flat_map(|t| {
        let templater = t.templater.as_str();
        let lines = lines_to_run(t).into_iter();
        lines.map(move |line| (templater, line))
    });
    lines.collect()
}

/// The names of karaoke that the templates' `lines` can run as a part of their code.
fn names_in_code<'a>(
    lines: &[(&str, Line)],
    karaoke: &[&'a KaraokeBlock],
) -> BTreeSet<[&'a str; 4]> {
    if lines.is_empty() {
        return BTreeSet::new();
    }
    let holds_lua = lines.iter().any(|(_, line)| template_holds_lua(line));
    let is_filled_in = holds_lua && lines.iter().any(|(_, line)| fills_in_names(line));
    let names = karaoke.iter().map(|karaoke| names_of(karaoke));
    names
        .filter(|names| is_filled_in || names.iter().any(|name| name.contains('!')))
        .collect()
}

/// The Lua that a graph's nodes run, `None` when it has none.
pub fn graph_code(block: &GraphBlock) -> Option<LuaCodeId> {
    let body = block.body.join("\n");
    let graph = parse_graph(&body).ok().filter(holds_lua)?;
    let code = lua_of_graph(&graph);
    Some(if code.is_empty() {
        LuaCodeId::of([body.as_bytes()])
    } else {
        LuaCodeId::of(code.iter().map(String::as_bytes))
    })
}

/// All the Lua that compiling `blocks` runs: a file's included blocks, then its own.
pub fn lua_codes<'a>(blocks: impl IntoIterator<Item = &'a HssBlock>) -> BTreeSet<LuaCodeId> {
    let blocks: Vec<_> = blocks.into_iter().collect();
    let (templates, karaoke) = templates_and_karaoke(&blocks);
    let graphs = blocks.iter().filter_map(|block| match block {
        HssBlock::Graph(graph) => graph_code(graph),
        _ => None,
    });
    let templates = templates_code(&templates, &karaoke);
    graphs.chain(templates).collect()
}

fn templates_and_karaoke<'a>(
    blocks: &[&'a HssBlock],
) -> (Vec<&'a TemplateBlock>, Vec<&'a KaraokeBlock>) {
    let mut templates = Vec::new();
    let mut karaoke = Vec::new();
    for &block in blocks {
        match block {
            HssBlock::Template(template) => templates.push(template),
            HssBlock::Karaoke(block) if !block.comment => karaoke.push(block),
            _ => {}
        }
    }
    (templates, karaoke)
}

/// Which Lua may run to show `after`: the file `before` as the user changes it, with templates they trust. `None`
/// when some of the file's own Lua still waits for their yes, or a name in it would become a part of the code.
pub fn permission_to_try<'a>(
    permission: &LuaPermission,
    before: impl IntoIterator<Item = &'a HssBlock>,
    after: impl IntoIterator<Item = &'a HssBlock>,
) -> Option<LuaPermission> {
    let LuaPermission::Only(allowed) = permission else {
        return (*permission == LuaPermission::Allowed).then_some(LuaPermission::Allowed);
    };
    let before: Vec<_> = before.into_iter().collect();
    let after: Vec<_> = after.into_iter().collect();
    let names = |blocks: &[&'a HssBlock]| {
        let (templates, karaoke) = templates_and_karaoke(blocks);
        names_in_code(&template_lines(&templates), &karaoke)
    };
    let names_are_known = names(&after).is_subset(&names(&before));
    let all_allowed = lua_codes(before).iter().all(|code| allowed.contains(code));
    (all_allowed && names_are_known)
        .then(|| LuaPermission::Only(Arc::new(&**allowed | &lua_codes(after))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_document::{Command, DocumentSession, SubtitleDocument};
    use hikari_hss::{HssDocument, parse_hss};
    use hikari_hss_session::{HssBinding, open_hss};
    use hikari_subtitle::{LineId, SharedLine};

    fn file(actor: &str, templates: &[&str]) -> HssDocument {
        let templates = templates.iter().zip('a'..).map(|(body, id)| {
            let id = String::from(id).repeat(8);
            format!("\n[template {id}]\nstyle: Romaji\nbody:\n  {body}\n")
        });
        let text = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Romaji]\nfont: 40 Arial\n\n\
             [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\n{actor}~ 0 hi\n{}",
            templates.collect::<String>()
        );
        parse_hss(text.as_bytes()).document
    }

    fn change(doc: &mut SubtitleDocument, id: LineId, edit: impl FnOnce(&mut Line)) -> bool {
        let mut line = Line::clone(doc.line(id).unwrap());
        edit(&mut line);
        doc.replace_line(SharedLine::new(line))
    }

    #[test]
    fn the_codes_of_an_edited_file_are_those_of_its_save() {
        const FILE: &str = "HikariSub Source 1\nseed: a2b3c4d5\n\n\
            [style Romaji]\nfont: 40 Arial\n\n[style Kanji]\nfont: 40 Arial\n\n\
            [karaoke k7d4n2ce] 0:01 0:03\nstyle: Romaji\nactor: Mai\n~ 0 hi\nkanji:\n  1 日\n\n\
            [karaoke k7d4n2cd] 0:04 0:05\nstyle: Romaji\nactor: Yui\n~ 0 no\n\n\
            [template t5k2m7qa]\nclass: syl\nstyle: Romaji\nbody:\n  {\\frz!fx(\"$actor\")!}\n";
        type Edit = fn(&mut SubtitleDocument, [LineId; 3]) -> bool;
        let edits: [(&str, Edit); 6] = [
            ("actor", |doc, [main, ..]| {
                change(doc, main, |line| line.actor = b"Ren".to_vec())
            }),
            ("style", |doc, [main, ..]| {
                change(doc, main, |line| line.style = b"Kanji".as_slice().into())
            }),
            ("kanji style", |doc, [_, kanji, _]| {
                change(doc, kanji, |line| line.style = b"Kanji".as_slice().into())
            }),
            ("comment", |doc, [main, ..]| {
                change(doc, main, |line| line.comment = true)
            }),
            ("removed", |doc, [.., other]| doc.remove_line(other)),
            ("added", |doc, [.., other]| {
                let mut line = Line::clone(doc.line(other).unwrap());
                line.actor = b"Ren".to_vec();
                doc.insert_line_after(other, &SharedLine::new(line))
                    .is_some()
            }),
        ];
        for (name, edit) in edits {
            let document = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
            let mut session = DocumentSession::new(document, false);
            let lines: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
            let lines = <[LineId; 3]>::try_from(lines).unwrap();
            let codes = |session: &DocumentSession| {
                lua_codes(HssBinding::of(session.document()).unwrap().blocks())
            };
            let before = codes(&session);
            let revision = session.revision();
            let edit = |doc: &mut SubtitleDocument| edit(doc, lines);
            let command = Command::new("Edit", revision, BTreeSet::new(), false, edit);
            session.run(command).unwrap();

            let binding = HssBinding::of(session.document()).unwrap();
            let save = binding.encode(session.document()).unwrap();
            let now = codes(&session);
            assert_ne!(now, before, "{name}");
            assert_eq!(
                now,
                lua_codes(&parse_hss(&save.bytes).document.blocks),
                "{name}"
            );
        }
    }

    #[test]
    fn a_try_runs_no_lua_that_waits_for_the_users_yes() {
        let new = "{\\frz!syl.i!}";
        let others = "{\\frz!os.time()!}";
        let none = LuaPermission::Only(Arc::default());
        let permission = |allowed: &LuaPermission, before: &HssDocument, after: &HssDocument| {
            permission_to_try(allowed, &before.blocks, &after.blocks)
        };
        let codes = |file: &HssDocument| LuaPermission::Only(Arc::new(lua_codes(&file.blocks)));

        let shown = file("", &[new]);
        assert_eq!(
            permission(&none, &file("", &[]), &shown),
            Some(codes(&shown))
        );
        assert_eq!(
            permission(&LuaPermission::Denied, &file("", &[]), &shown),
            None
        );

        let (waiting, both) = (file("", &[others]), file("", &[others, new]));
        assert_eq!(permission(&none, &waiting, &both), None);
        assert!(permission(&codes(&waiting), &waiting, &both).is_some());

        for (actor, template) in [("!os.time()!", new), ("os.time()", "{\\frz!$actor!}")] {
            let actor = format!("actor: {actor}\n");
            let (bare, filled_in) = (file(&actor, &[]), file(&actor, &[template]));
            assert!(lua_codes(&bare.blocks).is_empty());
            assert_eq!(permission(&none, &bare, &filled_in), None);
            let plain = file(&actor, &["{\\an5}"]);
            assert_eq!(
                permission(&codes(&plain), &plain, &filled_in).is_some(),
                actor.contains('!')
            );
        }
    }
}
