use std::borrow::Cow;

use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::catalogue_text_args;

/// A setting's label or description, with the tags and codes it names filled in.
pub fn catalogue_text<'a>(i18n: &'a I18n, ftl: &'static str) -> Cow<'a, str> {
    let named = catalogue_text_args(ftl);
    if named.is_empty() {
        return i18n.get(ftl);
    }
    let mut args = FluentArgs::new();
    for (name, value) in named {
        args.set(*name, *value);
    }
    Cow::Owned(i18n.format(ftl, &args))
}

#[cfg(test)]
mod tests {
    use hikari_settings::{CATALOGUE_ROWS, catalogue_label};

    use super::*;

    #[test]
    fn every_catalogued_text_has_its_arguments() {
        let i18n = I18n::bundled();
        for row in CATALOGUE_ROWS {
            for ftl in [Some(row.label_ftl), row.description_ftl]
                .into_iter()
                .flatten()
            {
                let text = catalogue_text(&i18n, ftl);
                assert!(!text.contains("$arg"), "{ftl}: {text}");
            }
        }
        assert_eq!(
            catalogue_label("editor.softLineBreak", &|id| catalogue_text(&i18n, id)),
            "Shift+Enter inserts a soft line break (\\n)"
        );
    }
}
