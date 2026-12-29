use std::cmp::Ordering;
use std::sync::Arc;

use gpui::{Image, ImageFormat};
use hikari_i18n::I18n;
use hikari_updates::{compare_semver, parse_semver};

pub const WHATS_NEW_MAX_ITEMS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNewItem {
    pub icon: String,
    pub name: String,
    pub text: String,
}

const WHATS_NEW_IDS: [&str; 18] = [
    "whats-new-hikarisub-s-new-look",
    "whats-new-a-quieter-look",
    "whats-new-calmer-colours-document-tabs-in",
    "whats-new-full-screen-for-typesetting-too",
    "whats-new-a-simple-mode-keeps-the",
    "whats-new-settings-in-one-window",
    "whats-new-search-finds-any-setting-and",
    "whats-new-more-from-plugins",
    "whats-new-plugins-can-add-formats-themes",
    "whats-new-a-source-line-and-the",
    "whats-new-faster-and-lighter-on-memory",
    "whats-new-hikarisub-is-rebuilt-from-the",
    "whats-new-source-control",
    "whats-new-see-what-changed-line-by",
    "whats-new-mux-to-mkv",
    "whats-new-put-the-video-subtitles-chapters",
    "whats-new-hikarisub-source-files",
    "whats-new-an-hss-file-keeps-karaoke",
];

struct BundledRelease {
    version: &'static str,
    text: &'static str,
    picture: Option<&'static [u8]>,
}

const BUNDLED_RELEASES: [BundledRelease; 2] = [
    BundledRelease {
        version: "0.1.0-beta.6",
        text: include_str!("../../../assets/whats-new/0.1.0-beta.6.toml"),
        picture: Some(include_bytes!("../../../assets/whats-new/0.1.0-beta.6.jpg")),
    },
    BundledRelease {
        version: "0.1.0-beta.8",
        text: include_str!("../../../assets/whats-new/0.1.0-beta.8.toml"),
        picture: Some(include_bytes!("../../../assets/whats-new/0.1.0-beta.8.jpg")),
    },
];

fn bundled_release(version: &str) -> Option<&'static BundledRelease> {
    let target = parse_semver(version)?;
    BUNDLED_RELEASES
        .iter()
        .filter_map(|release| Some((parse_semver(release.version)?, release)))
        .filter(|(version, _)| compare_semver(version, &target) != Ordering::Greater)
        .max_by(|(a, _), (b, _)| compare_semver(a, b))
        .map(|(_, release)| release)
}

fn translated(source: &str, i18n: &I18n) -> String {
    i18n.translate_source(source, &WHATS_NEW_IDS).into_owned()
}

/// The highlights of the running version, or of the newest older release that has any.
#[derive(Default)]
pub struct WhatsNewContent {
    caption: String,
    credit: String,
    picture: Option<Arc<Image>>,
    items: Vec<WhatsNewItem>,
}

impl WhatsNewContent {
    pub fn for_version(version: &str) -> Self {
        bundled_release(version)
            .and_then(|release| {
                let parsed = parse_whats_new(release.text)?;
                Some(Self {
                    caption: parsed.caption,
                    credit: parsed.credit,
                    picture: release.picture.map(|bytes| {
                        Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes.to_vec()))
                    }),
                    items: parsed.items.into_iter().take(WHATS_NEW_MAX_ITEMS).collect(),
                })
            })
            .unwrap_or_default()
    }

    pub fn caption(&self, i18n: &I18n) -> String {
        translated(&self.caption, i18n)
    }

    pub fn credit(&self) -> &str {
        &self.credit
    }

    pub fn picture(&self) -> Option<Arc<Image>> {
        self.picture.clone()
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self, i18n: &I18n) -> Vec<WhatsNewItem> {
        self.items
            .iter()
            .map(|item| WhatsNewItem {
                icon: item.icon.clone(),
                name: translated(&item.name, i18n),
                text: translated(&item.text, i18n),
            })
            .collect()
    }
}

struct ParsedWhatsNewFile {
    caption: String,
    credit: String,
    items: Vec<WhatsNewItem>,
}

fn string_field(table: &toml::Table, key: &str) -> String {
    table
        .get(key)
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn parse_whats_new(text: &str) -> Option<ParsedWhatsNewFile> {
    let value: toml::Table = text.parse().ok()?;
    let items = value
        .get("item")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .map(|item| WhatsNewItem {
            icon: string_field(item, "icon"),
            name: string_field(item, "name"),
            text: string_field(item, "text"),
        })
        .collect();
    Some(ParsedWhatsNewFile {
        caption: string_field(&value, "caption"),
        credit: string_field(&value, "credit"),
        items,
    })
}

#[cfg(test)]
mod tests {
    use hikari_i18n::Pseudo;

    use super::*;

    #[test]
    fn every_bundled_whats_new_text_can_be_translated() {
        let mut i18n = I18n::bundled();
        i18n.set_pseudo(Pseudo::Accents);
        for release in &BUNDLED_RELEASES {
            let parsed = parse_whats_new(release.text).expect(release.version);
            assert!(!parsed.items.is_empty(), "{}", release.version);
            let names = parsed
                .items
                .iter()
                .flat_map(|item| [&item.name, &item.text]);
            for text in names.chain([&parsed.caption]).filter(|t| !t.is_empty()) {
                assert_ne!(&translated(text, &i18n), text);
            }
        }
    }
}
