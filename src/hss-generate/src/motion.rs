use crate::{Inputs, Made};
use hikari_hss::{GeneratorContext, HssBlock, MotionBlock};

pub(crate) fn lines(
    _motion: &MotionBlock,
    _source: &HssBlock,
    _ctx: &GeneratorContext<'_>,
    _inputs: &Inputs,
) -> Made {
    Ok(None)
}
