use hikari_automation::{lua_of_graph, template_holds_lua};
use hikari_hss::{GraphBlock, HssBlock, KaraokeBlock, TemplateBlock, TemplateKind};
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
    let mut lines = template.aegisub_lines();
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
    let lines: Vec<(&str, Line)> = templates
        .iter()
        .flat_map(|t| {
            let templater = t.templater.as_str();
            lines_to_run(t)
                .into_iter()
                .map(move |line| (templater, line))
        })
        .collect();
    let holds_lua = lines.iter().any(|(_, line)| template_holds_lua(line));
    let is_filled_in = holds_lua && lines.iter().any(|(_, line)| fills_in_names(line));
    let names: BTreeSet<[&str; 4]> = karaoke
        .iter()
        .map(|karaoke| names_of(karaoke))
        .filter(|names| is_filled_in || names.iter().any(|name| name.contains('!')))
        .collect();
    if lines.is_empty() || (names.is_empty() && !holds_lua) {
        return None;
    }
    let code = lines.iter().flat_map(|(templater, line)| {
        [templater.as_bytes(), &line.style, &line.effect, &line.text]
    });
    Some(LuaCodeId::of(
        code.chain(names.iter().flatten().map(|name| name.as_bytes())),
    ))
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
    let mut templates = Vec::new();
    let mut karaoke = Vec::new();
    let mut codes = BTreeSet::new();
    for block in blocks {
        match block {
            HssBlock::Template(template) => templates.push(template),
            HssBlock::Karaoke(block) if !block.comment => karaoke.push(block),
            HssBlock::Graph(graph) => codes.extend(graph_code(graph)),
            _ => {}
        }
    }
    codes.extend(templates_code(&templates, &karaoke));
    codes
}

/// Which Lua may run to show `after`: the file `before` as the user changes it, with code they trust. `None` when
/// some of the file's own Lua still waits for their yes.
pub fn permission_to_try<'a>(
    permission: &LuaPermission,
    before: impl IntoIterator<Item = &'a HssBlock>,
    after: impl IntoIterator<Item = &'a HssBlock>,
) -> Option<LuaPermission> {
    let LuaPermission::Only(allowed) = permission else {
        return (*permission == LuaPermission::Allowed).then_some(LuaPermission::Allowed);
    };
    let before: Vec<&HssBlock> = before.into_iter().collect();
    let has_templates = before.iter().any(|b| matches!(b, HssBlock::Template(_)));
    let holds_code = |block: &&HssBlock| match block {
        HssBlock::Karaoke(karaoke) => {
            !karaoke.comment && filled_into_code(karaoke).next().is_some()
        }
        _ => false,
    };
    let waits = !has_templates && before.iter().any(holds_code);
    let all_allowed = lua_codes(before).iter().all(|code| allowed.contains(code));
    (all_allowed && !waits).then(|| LuaPermission::Only(Arc::new(&**allowed | &lua_codes(after))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::{HssDocument, parse_hss};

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

        let actor = "actor: !os.time()!\n";
        let (bare, filled_in) = (file(actor, &[]), file(actor, &[new]));
        assert!(lua_codes(&bare.blocks).is_empty());
        assert_eq!(permission(&none, &bare, &filled_in), None);
    }
}
