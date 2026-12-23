use crate::{Inputs, Made};
use hikari_hss::{EffectBlock, GeneratorContext, HssBlock};

pub(crate) fn lines(
    _effect: &EffectBlock,
    _source: &HssBlock,
    _ctx: &GeneratorContext<'_>,
    _inputs: &Inputs,
) -> Made {
    Ok(None)
}
