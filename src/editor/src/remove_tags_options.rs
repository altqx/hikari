use gpui::{App, Entity};
use hikari_editor_core::{
    BlockScope, CleanupOptions, TAG_FAMILY_COUNT, TagCleanupOptions, TagFamilies, TagFamily,
};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::SettingsEntity;
use serde_json::{Value, json};

pub const MAX_REMOVE_OPTIONS_JSON_BYTES: usize = 64 * 1024;

/// Which lines the Remove Tags dialog targets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RemoveTagsLines {
    #[default]
    Selected,
    File,
}

/// Last-used Remove Tags dialog configuration stored under `tags.removeOptions`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RememberedRemoveTagsOptions {
    pub options: TagCleanupOptions,
    pub lines: RemoveTagsLines,
}

fn family_from_index(index: u64) -> Option<TagFamily> {
    match index {
        0 => Some(TagFamily::Colour),
        1 => Some(TagFamily::Alpha),
        2 => Some(TagFamily::Border),
        3 => Some(TagFamily::Shadow),
        4 => Some(TagFamily::Blur),
        5 => Some(TagFamily::Font),
        6 => Some(TagFamily::Scale),
        7 => Some(TagFamily::Spacing),
        8 => Some(TagFamily::Rotation),
        9 => Some(TagFamily::Shear),
        10 => Some(TagFamily::FontStyle),
        11 => Some(TagFamily::Position),
        12 => Some(TagFamily::Origin),
        13 => Some(TagFamily::Alignment),
        14 => Some(TagFamily::Clip),
        15 => Some(TagFamily::Fade),
        16 => Some(TagFamily::Transform),
        17 => Some(TagFamily::Karaoke),
        18 => Some(TagFamily::Reset),
        19 => Some(TagFamily::WrapStyle),
        20 => Some(TagFamily::Drawing),
        21 => Some(TagFamily::Other),
        _ => None,
    }
}

/// Parses a `tags.removeOptions` JSON payload, returning defaults for empty, malformed, or oversized input.
pub fn parse_remove_tags_options(raw: &str) -> RememberedRemoveTagsOptions {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_REMOVE_OPTIONS_JSON_BYTES {
        return RememberedRemoveTagsOptions::default();
    }
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) else {
        return RememberedRemoveTagsOptions::default();
    };

    let mut families = TagFamilies::EMPTY;
    if let Some(Value::Array(items)) = obj.get("families") {
        for item in items.iter().take(TAG_FAMILY_COUNT * 2) {
            if let Some(idx) = item.as_u64()
                && let Some(family) = family_from_index(idx)
            {
                families.insert(family);
            }
        }
    }

    let mut cleanup = CleanupOptions::default();
    if let Some(Value::Object(c)) = obj.get("cleanup") {
        cleanup.remove_comments = c.get("removeComments").and_then(Value::as_bool) == Some(true);
        cleanup.merge_blocks = c.get("mergeBlocks").and_then(Value::as_bool) == Some(true);
        cleanup.drop_redundant = c.get("dropRedundant").and_then(Value::as_bool) == Some(true);
        cleanup.clean_tags = c.get("cleanTags").and_then(Value::as_bool) == Some(true);
        cleanup.delete_empty_lines =
            c.get("deleteEmptyLines").and_then(Value::as_bool) == Some(true);
    }

    let lines = match obj.get("lines").and_then(Value::as_str) {
        Some("file") => RemoveTagsLines::File,
        _ => RemoveTagsLines::Selected,
    };

    let scope = match obj.get("scope").and_then(Value::as_str) {
        Some("start") => BlockScope::Start,
        Some("inline") => BlockScope::Inline,
        _ => BlockScope::All,
    };

    RememberedRemoveTagsOptions {
        options: TagCleanupOptions {
            families,
            scope,
            cleanup,
        },
        lines,
    }
}

/// Serializes `value` into the `tags.removeOptions` JSON format.
pub fn serialize_remove_tags_options(value: &RememberedRemoveTagsOptions) -> String {
    let mut families: Vec<u8> = Vec::new();
    for idx in 0..(TAG_FAMILY_COUNT as u64) {
        if let Some(family) = family_from_index(idx)
            && value.options.families.contains(family)
        {
            families.push(family as u8);
        }
    }
    let lines = match value.lines {
        RemoveTagsLines::Selected => "selected",
        RemoveTagsLines::File => "file",
    };
    let scope = match value.options.scope {
        BlockScope::All => "all",
        BlockScope::Start => "start",
        BlockScope::Inline => "inline",
    };
    let c = value.options.cleanup;
    json!({
        "families": families,
        "cleanup": {
            "removeComments": c.remove_comments,
            "mergeBlocks": c.merge_blocks,
            "dropRedundant": c.drop_redundant,
            "cleanTags": c.clean_tags,
            "deleteEmptyLines": c.delete_empty_lines,
        },
        "lines": lines,
        "scope": scope,
    })
    .to_string()
}

/// Reads `tags.removeOptions` from `settings` for `window`.
pub fn load_remove_tags_options(
    settings: &SettingsEntity,
    window: WindowId,
) -> RememberedRemoveTagsOptions {
    let raw = settings.text(ids::TAGS_REMOVE_OPTIONS, window);
    parse_remove_tags_options(&raw)
}

/// Persists `value` to `tags.removeOptions` in `settings`.
pub fn save_remove_tags_options(
    settings: &Entity<SettingsEntity>,
    value: &RememberedRemoveTagsOptions,
    cx: &mut App,
) -> bool {
    let encoded = serialize_remove_tags_options(value);
    settings
        .update(cx, |s, scx| {
            s.set(ids::TAGS_REMOVE_OPTIONS, SettingValue::Text(encoded), scx)
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_tags_options_roundtrips_and_rejects_malformed_or_oversized_json() {
        let mut families = TagFamilies::EMPTY;
        families.insert(TagFamily::Blur);
        families.insert(TagFamily::Clip);
        let remembered = RememberedRemoveTagsOptions {
            options: TagCleanupOptions {
                families,
                scope: BlockScope::Inline,
                cleanup: CleanupOptions {
                    remove_comments: true,
                    merge_blocks: true,
                    drop_redundant: false,
                    clean_tags: true,
                    delete_empty_lines: false,
                },
            },
            lines: RemoveTagsLines::File,
        };

        let encoded = serialize_remove_tags_options(&remembered);
        assert_eq!(parse_remove_tags_options(&encoded), remembered);

        assert_eq!(
            parse_remove_tags_options("not-json{"),
            RememberedRemoveTagsOptions::default()
        );
        assert_eq!(
            parse_remove_tags_options("[1, 2, 3]"),
            RememberedRemoveTagsOptions::default()
        );

        let oversized = format!(
            "{{\"lines\":\"file\",\"pad\":\"{}\"}}",
            "x".repeat(MAX_REMOVE_OPTIONS_JSON_BYTES + 64)
        );
        assert_eq!(
            parse_remove_tags_options(&oversized),
            RememberedRemoveTagsOptions::default()
        );

        let partial = parse_remove_tags_options(r#"{"families":[4,999,-1,"bad"],"scope":"start"}"#);
        assert!(partial.options.families.contains(TagFamily::Blur));
        assert!(!partial.options.families.contains(TagFamily::Colour));
        assert_eq!(partial.options.scope, BlockScope::Start);
        assert_eq!(partial.lines, RemoveTagsLines::Selected);
    }
}
