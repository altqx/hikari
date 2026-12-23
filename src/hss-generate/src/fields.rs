use crate::source_document;
use hikari_document::SubtitleDocument;
use hikari_hss::{ExtraItem, GeneratorContext, GeneratorFailure, HssBlock};

pub(crate) fn field(key: &str, value: String) -> ExtraItem {
    ExtraItem::Field {
        key: key.to_owned(),
        value: Some(value),
        body: Vec::new(),
        comments: Vec::new(),
    }
}

pub(crate) fn flag(key: &str) -> ExtraItem {
    ExtraItem::Flag {
        key: key.to_owned(),
        comments: Vec::new(),
    }
}

pub(crate) fn values<'a>(items: &'a [ExtraItem], key: &'a str) -> impl Iterator<Item = &'a str> {
    items.iter().filter_map(move |item| match item {
        ExtraItem::Field { key: k, value, .. } if k == key => Some(value.as_deref().unwrap_or("")),
        _ => None,
    })
}

pub(crate) fn has_flag(items: &[ExtraItem], key: &str) -> bool {
    let is_set = |item: &ExtraItem| matches!(item, ExtraItem::Flag { key: k, .. } if k == key);
    items.iter().any(is_set)
}

/// The first value of `key` as `read` understands it, `None` when the block leaves it out.
pub(crate) fn read<T>(
    items: &[ExtraItem],
    key: &str,
    read: impl Fn(&str) -> Option<T>,
) -> Result<Option<T>, GeneratorFailure> {
    let Some(value) = values(items, key).next() else {
        return Ok(None);
    };
    let value = read(value).ok_or_else(|| GeneratorFailure::Field(key.to_owned()))?;
    Ok(Some(value))
}

/// The source Line alone, as the tool finds it in an `.ass`.
pub(crate) fn source_alone(
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
) -> Result<SubtitleDocument, GeneratorFailure> {
    source_document([source.clone()], ctx).map_err(|_| GeneratorFailure::Field("source".to_owned()))
}
