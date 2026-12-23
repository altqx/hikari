use crate::{Inputs, Made};
use hikari_hss::{GeneratorContext, GraphBlock, HssBlock};

pub(crate) fn lines(
    _graph: &GraphBlock,
    _source: &HssBlock,
    _ctx: &GeneratorContext<'_>,
    _inputs: &Inputs,
) -> Made {
    Ok(None)
}
