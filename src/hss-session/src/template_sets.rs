use crate::binding::HssBinding;
use crate::edit::{HssEditError, edit_hss};
use crate::effects::insert_block;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, HssBlock, HssDocument, HssId, IdError, TemplateBlock, TemplateClass, TemplateKind,
    encode_hss, parse_hss,
};
use std::convert::Infallible;

/// Templates that together give karaoke its look, for any style.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateSet(Vec<TemplateBlock>);

/// What [`give_templates`] does to a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StyleTemplates {
    /// The templates and graphs that make the style's Lines now and stop to.
    pub replaced: usize,
    /// The templates and graphs of every style and of included files, which stay.
    pub staying: usize,
    pub karaoke: usize,
}

fn is_for_all(template: &TemplateBlock) -> bool {
    template.all || template.styles.is_empty()
}

/// Code that templates of any style can use.
fn is_shared_code(template: &TemplateBlock) -> bool {
    template.kind == TemplateKind::Code && template.class == TemplateClass::Once
}

fn names(template: &TemplateBlock, style: &str) -> bool {
    !is_for_all(template) && template.styles.iter().any(|name| name == style)
}

/// Whether the file has a template for more than `style`, which may use its code.
fn has_others(hss: &HssDocument, style: &str) -> bool {
    hss.blocks.iter().any(|block| match block {
        HssBlock::Template(template) => {
            !is_shared_code(template)
                && (is_for_all(template) || template.styles.iter().any(|name| name != style))
        }
        _ => false,
    })
}

fn gives_way(block: &HssBlock, style: &str, has_others: bool) -> bool {
    match block {
        HssBlock::Template(template) => {
            names(template, style) && !(has_others && is_shared_code(template))
        }
        HssBlock::Graph(graph) => graph.style.as_deref() == Some(style),
        _ => false,
    }
}

fn unstyled(template: &TemplateBlock) -> TemplateBlock {
    TemplateBlock {
        styles: Vec::new(),
        all: false,
        meta: BlockMeta::edited_default(),
        ..template.clone()
    }
}

fn is_same_code(a: &TemplateBlock, b: &TemplateBlock) -> bool {
    let b = TemplateBlock {
        id: a.id.clone(),
        ..unstyled(b)
    };
    is_shared_code(a) && unstyled(a) == b
}

impl TemplateSet {
    /// `None` when `templates` is empty.
    pub fn new(templates: impl IntoIterator<Item = TemplateBlock>) -> Option<Self> {
        let templates: Vec<_> = templates.into_iter().map(|t| unstyled(&t)).collect();
        (!templates.is_empty()).then_some(Self(templates))
    }

    /// The templates that name `style`, with the code they may use.
    pub fn of_style(document: &SubtitleDocument, style: &str) -> Option<Self> {
        let templates = own_templates(HssBinding::of(document)?.hss());
        let templates: Vec<_> = templates.collect();
        let is_styled = |t: &&TemplateBlock| names(t, style) && !is_shared_code(t);
        if !templates.iter().any(is_styled) {
            return None;
        }
        let used = templates
            .into_iter()
            .filter(|t| names(t, style) || is_shared_code(t));
        Self::new(used.cloned())
    }

    /// Reads what [`Self::to_bytes`] wrote: the title and the set.
    pub fn read(bytes: &[u8]) -> Option<(Option<String>, Self)> {
        let read = parse_hss(bytes).document;
        if read.is_read_only() {
            return None;
        }
        let set = Self::new(own_templates(&read).cloned())?;
        Some((read.header.title, set))
    }

    /// The set as a `.hss` file of its own.
    pub fn to_bytes(&self, title: &str) -> Result<Vec<u8>, IdError> {
        let mut file = HssDocument::new(HssId::generate()?);
        file.header.title = Some(title.to_owned());
        let blocks = self.0.iter().cloned().map(HssBlock::Template);
        file.blocks = blocks.collect();
        Ok(encode_hss(&file))
    }

    /// The same templates with ids that nothing in `document` has. Random numbers follow the id, so a set that is
    /// tried and then given makes the same Lines only with the same ids.
    pub fn with_new_ids(mut self, document: &SubtitleDocument) -> Result<Self, IdError> {
        let ids = match HssBinding::of(document) {
            Some(binding) => binding.ids_for(&[], self.0.len())?.1,
            None => return Ok(self),
        };
        for (template, id) in self.0.iter_mut().zip(ids) {
            template.id = id;
        }
        Ok(self)
    }

    pub fn templates_for(&self, style: &str) -> Vec<TemplateBlock> {
        let for_style = |template: &TemplateBlock| TemplateBlock {
            styles: vec![style.to_owned()],
            ..template.clone()
        };
        self.0.iter().map(for_style).collect()
    }
}

fn own_templates(hss: &HssDocument) -> impl Iterator<Item = &TemplateBlock> {
    hss.blocks.iter().filter_map(|block| match block {
        HssBlock::Template(template) => Some(template),
        _ => None,
    })
}

/// The styles that templates of `document` itself name, in the file's order.
pub fn styles_with_templates(document: &SubtitleDocument) -> Vec<String> {
    let mut styles: Vec<String> = Vec::new();
    let Some(binding) = HssBinding::of(document) else {
        return styles;
    };
    let styled = |t: &&TemplateBlock| !is_for_all(t) && !is_shared_code(t);
    for style in own_templates(binding.hss())
        .filter(styled)
        .flat_map(|t| &t.styles)
    {
        if !styles.contains(style) {
            styles.push(style.clone());
        }
    }
    styles
}

/// What makes Lines from the karaoke of `style`, and how much of that there is.
pub fn templates_of_style(document: &SubtitleDocument, style: &str) -> StyleTemplates {
    let Some(binding) = HssBinding::of(document) else {
        return StyleTemplates::default();
    };
    let has_others = has_others(binding.hss(), style);
    let own = binding.hss().blocks.iter();
    let replaced = own
        .filter(|block| gives_way(block, style, has_others))
        .count();
    let makes = |block: &&HssBlock| match block {
        HssBlock::Template(template) => !is_shared_code(template) && template.selects(style),
        HssBlock::Graph(graph) => graph.selects(style),
        _ => false,
    };
    let staying = binding.blocks().filter(makes);
    let staying = staying
        .filter(|block| {
            let is_own = block.id().is_some_and(|id| {
                let own = binding.hss().block_by_id(id);
                own.is_some_and(|own| std::ptr::eq(own, *block))
            });
            !(is_own && gives_way(block, style, has_others))
        })
        .count();
    let karaoke = binding.blocks().filter(|block| {
        matches!(block, HssBlock::Karaoke(karaoke) if karaoke.style == style && !karaoke.comment)
    });
    StyleTemplates {
        replaced,
        staying,
        karaoke: karaoke.count(),
    }
}

/// Makes `set` the templates of `style`, in place of the templates and graphs it has for itself. Run it in a
/// Command. Its templates keep their ids, see [`TemplateSet::with_new_ids`].
pub fn give_templates(
    document: &mut SubtitleDocument,
    style: &str,
    set: &TemplateSet,
) -> Result<(), HssEditError<Infallible>> {
    edit_hss(document, |hss| {
        let has_others = has_others(hss, style);
        hss.blocks.retain_mut(|block| {
            if !gives_way(block, style, has_others) {
                return true;
            }
            match block {
                HssBlock::Template(template) => {
                    template.styles.retain(|name| name != style);
                    !template.styles.is_empty()
                }
                _ => false,
            }
        });
        for template in set.templates_for(style) {
            if !own_templates(hss).any(|own| is_same_code(own, &template)) {
                insert_block(hss, HssBlock::Template(template));
            }
        }
        Ok(())
    })
}

/// Leaves only `set` of all the file's own templates and graphs, for `style`.
pub fn give_only_templates(
    document: &mut SubtitleDocument,
    style: &str,
    set: &TemplateSet,
) -> Result<(), HssEditError<Infallible>> {
    edit_hss(document, |hss| {
        hss.blocks
            .retain(|block| !matches!(block, HssBlock::Template(_) | HssBlock::Graph(_)));
        for template in set.templates_for(style) {
            insert_block(hss, HssBlock::Template(template));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_hss;

    const FILE: &str = "HikariSub Source 1
seed: a2b3c4d5

[style Romaji]
font: 40 Arial

[style Kanji]
font: 40 Arial

[karaoke k7d4n2ce] 0:01 0:03
style: Romaji
~ 0 hi

[template cccccccc]
kind: code
class: once
style: Romaji
body:
  speed = 2

[template rrrrrrrr]
style: Romaji
body:
  {\\frz!speed!}

[template bbbbbbbb]
style: Romaji
style: Kanji
body:
  {\\an5}

[template dddddddd]
style: Kanji
body:
  {\\frz!speed * 2!}
";

    fn texts(document: &SubtitleDocument) -> Vec<(Vec<String>, String)> {
        let templates = own_templates(HssBinding::of(document).unwrap().hss());
        templates
            .map(|t| (t.styles.clone(), t.body.join("\n")))
            .collect()
    }

    #[test]
    fn a_style_takes_a_set_and_the_other_styles_keep_theirs() {
        let opened = open_hss(FILE.as_bytes(), None);
        let mut document = SubtitleDocument::new(opened.document);
        let before = texts(&document);
        let kanji = TemplateSet::of_style(&document, "Kanji").unwrap();
        let saved = kanji.to_bytes("Spin").unwrap();
        let read = TemplateSet::read(&saved);
        assert_eq!(read, Some((Some("Spin".to_owned()), kanji.clone())));
        let romaji = TemplateSet::of_style(&document, "Romaji").unwrap();
        let kanji = kanji.with_new_ids(&document).unwrap();
        let what = templates_of_style(&document, "Romaji");
        assert_eq!((what.replaced, what.staying, what.karaoke), (2, 0, 1));

        give_templates(&mut document, "Romaji", &kanji).unwrap();
        let of = |styles: &[&str], body: &str| {
            let styles: Vec<String> = styles.iter().map(ToString::to_string).collect();
            (styles, body.to_owned())
        };
        assert_eq!(
            texts(&document),
            [
                of(&["Romaji"], "speed = 2"),
                of(&["Kanji"], "{\\an5}"),
                of(&["Kanji"], "{\\frz!speed * 2!}"),
                of(&["Romaji"], "{\\an5}"),
                of(&["Romaji"], "{\\frz!speed * 2!}"),
            ]
        );

        let romaji = romaji.with_new_ids(&document).unwrap();
        give_templates(&mut document, "Kanji", &romaji).unwrap();
        let romaji = romaji.with_new_ids(&document).unwrap();
        give_templates(&mut document, "Romaji", &romaji).unwrap();
        let bodies = |all: Vec<(Vec<String>, String)>| -> Vec<String> {
            all.into_iter().map(|(_, body)| body).collect()
        };
        let own = bodies(before)[..3].to_vec();
        assert_eq!(bodies(texts(&document)), [&own[..], &own[1..]].concat());
    }
}
