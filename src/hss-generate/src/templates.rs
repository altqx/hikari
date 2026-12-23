use crate::{Inputs, Made};
use hikari_hss::{GeneratorContext, KaraokeBlock, TemplateBlock};

pub(crate) fn lines(
    _templates: &[&TemplateBlock],
    _karaoke: &KaraokeBlock,
    _ctx: &GeneratorContext<'_>,
    _inputs: &Inputs,
) -> Made {
    Ok(None)
}
