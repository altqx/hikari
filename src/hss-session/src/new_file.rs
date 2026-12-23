use crate::binding::{HssBinding, open_hss};
use hikari_document::SubtitleDocument;
use hikari_hss::{HssDocument, HssId, IdError, encode_hss};
use hikari_subtitle::NativeSource;

/// Makes a Document without a file a new `.hss` once it is its native source: a save adds everything to an empty file.
pub fn new_hss() -> Result<Option<NativeSource>, IdError> {
    let empty = encode_hss(&HssDocument::new(HssId::generate()?));
    Ok(open_hss(&empty, None).document.native)
}

/// Whether `document` is a `.hss` that holds nothing an `.ass` can't.
pub fn is_new_hss(document: &SubtitleDocument) -> bool {
    HssBinding::of(document).is_some_and(|binding| binding.hss().blocks.is_empty())
}
