//! What the template gallery offers: where each card's templates come from, and whose Lua they hold.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use gpui::{App, SharedString};
use hikari_automation::{KaraokePreset, line_of_macro, read_karaoke_preset};
use hikari_automation_ui::{BUILTIN_PRESETS, PluginKaraokePreset, load_preset_at};
use hikari_document::{SubtitleDocument, atomic_write};
use hikari_hss::{HssId, TemplateBlock, TemplateBlockSubtitleExt, TemplaterKind};
use hikari_hss_generate::{LuaCodeId, templates_code};
use hikari_hss_session::{HSS_EXTENSION, TemplateSet, styles_with_templates};
use hikari_lua_protocol::MacroDialogueLine;
use hikari_shell::{SettingsHandle, is_hss_lua_remembered, plugin_content};
use hikari_subtitle::LineFields as _;

use super::dialog_window::{tr, tr_args};

const SAVED_FOLDER: &str = "karaoke-templates";
const LARGEST_FILE: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    ThisFile,
    Yours,
    Shipped,
    Plugins,
}

impl Section {
    pub(super) const ALL: [Self; 4] = [Self::ThisFile, Self::Yours, Self::Shipped, Self::Plugins];

    pub(super) const fn title_id(self) -> &'static str {
        match self {
            Self::ThisFile => "hss-gallery-this-file",
            Self::Yours => "hss-gallery-yours",
            Self::Shipped => "hss-gallery-shipped",
            Self::Plugins => "hss-gallery-plugins",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Card {
    pub(super) section: Section,
    pub(super) title: SharedString,
    pub(super) description: SharedString,
    pub(super) set: TemplateSet,
    /// The Line has these templates now.
    pub(super) is_in_use: bool,
    /// Its Lua may run: it holds none, HikariSub ships it, or the user said yes to it.
    pub(super) is_trusted: bool,
    pub(super) file: Option<PathBuf>,
}

/// The Lua of a set by itself, whatever karaoke it runs on.
pub(super) fn code_of(set: &TemplateSet, style: &str) -> Option<LuaCodeId> {
    let templates = set.templates_for(style);
    templates_code(&templates.iter().collect::<Vec<_>>(), &[])
}

/// The Lua of a set in no style, as its own file is remembered with.
fn saved_code(set: &TemplateSet) -> Option<LuaCodeId> {
    code_of(set, "")
}

struct ShippedText {
    title: SharedString,
    description: SharedString,
}

/// Everything the cards are made from, for another thread.
pub(super) struct CardSources {
    document: SubtitleDocument,
    style: String,
    is_file_trusted: bool,
    shipped: Vec<ShippedText>,
    plugins: Vec<PluginKaraokePreset>,
    saved: Option<PathBuf>,
    from_style: Vec<(String, SharedString)>,
}

pub(super) fn saved_folder(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let folder = settings.file_store()?.files().folder();
    Some(folder.join(SAVED_FOLDER))
}

impl CardSources {
    /// `is_file_trusted` tells whether all of the document's Lua may run.
    pub(super) fn of(
        document: &SubtitleDocument,
        style: &str,
        is_file_trusted: bool,
        cx: &App,
    ) -> Self {
        let plugins = plugin_content(cx).karaoke_presets.into_iter();
        let shipped = BUILTIN_PRESETS.iter().map(|preset| ShippedText {
            title: tr(cx, preset.title_id),
            description: tr(cx, preset.description_id),
        });
        let from_style = styles_with_templates(document).into_iter().map(|style| {
            let text = tr_args(cx, "hss-gallery-of-style", &[("style", style.clone())]);
            (style, text)
        });
        Self {
            document: document.clone(),
            style: style.to_owned(),
            is_file_trusted,
            shipped: shipped.collect(),
            plugins: plugins
                .map(|preset| PluginKaraokePreset {
                    plugin_name: preset.plugin_name,
                    file: preset.file,
                    bytes: None,
                })
                .collect(),
            saved: saved_folder(cx),
            from_style: from_style.collect(),
        }
    }

    /// Reads files, so not for the UI thread. The cards still need [`trust_remembered`].
    pub(super) fn cards(self) -> Vec<Card> {
        let mut cards = Vec::new();
        for (style, description) in &self.from_style {
            let Some(set) = TemplateSet::of_style(&self.document, style) else {
                continue;
            };
            let is_trusted = self.is_file_trusted || saved_code(&set).is_none();
            cards.push(Card {
                section: Section::ThisFile,
                title: style.clone().into(),
                description: description.clone(),
                set,
                is_in_use: *style == self.style,
                is_trusted,
                file: None,
            });
        }
        cards.sort_by_key(|card| !card.is_in_use);
        cards.extend(self.saved.iter().flat_map(|folder| saved_cards(folder)));
        for (preset, text) in BUILTIN_PRESETS.iter().zip(self.shipped) {
            let set = read_karaoke_preset(preset.bytes).and_then(|preset| set_of_preset(&preset));
            cards.extend(set.map(|set| Card {
                section: Section::Shipped,
                title: text.title,
                description: text.description,
                set,
                is_in_use: false,
                is_trusted: true,
                file: None,
            }));
        }
        for (at, plugin) in self.plugins.iter().enumerate() {
            let preset = load_preset_at(BUILTIN_PRESETS.len() + at, &self.plugins);
            let found = preset.and_then(|preset| Some((set_of_preset(&preset)?, preset)));
            cards.extend(found.map(|(set, preset)| Card {
                section: Section::Plugins,
                title: preset.title.into(),
                description: format!("{} · {}", plugin.plugin_name, preset.description).into(),
                is_trusted: saved_code(&set).is_none(),
                set,
                is_in_use: false,
                file: None,
            }));
        }
        cards
    }
}

/// Trusts the user's saved templates whose Lua they said yes to.
pub(super) fn trust_remembered(cards: &mut [Card], cx: &App) {
    for card in cards {
        if let (Some(file), Some(code)) = (&card.file, saved_code(&card.set)) {
            card.is_trusted = is_hss_lua_remembered(file, &code, cx);
        }
    }
}

fn set_of_preset(preset: &KaraokePreset) -> Option<TemplateSet> {
    let templater = match preset.kara_ok {
        true => TemplaterKind::Karaok,
        false => TemplaterKind::Aegisub,
    };
    let blocks = preset.lines.iter().map(|line| {
        let line = line_of_macro(&MacroDialogueLine {
            comment: true,
            layer: i32::try_from(line.layer).unwrap_or_default(),
            effect: line.effect.clone(),
            text: line.text.clone(),
            ..MacroDialogueLine::default()
        });
        let id = HssId::generate().ok()?;
        Some(TemplateBlock::from_aegisub_subtitle_line(
            id,
            &line.view(),
            templater,
        ))
    });
    TemplateSet::new(blocks.collect::<Option<Vec<_>>>()?)
}

fn read_saved(file: &Path) -> Option<Card> {
    let opened = fs::File::open(file).ok()?;
    if !opened.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let mut opened = opened.take(LARGEST_FILE + 1);
    opened.read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LARGEST_FILE {
        return None;
    }
    let (title, set) = TemplateSet::read(&bytes)?;
    let name = || file.file_stem().map(|name| name.to_string_lossy().into());
    Some(Card {
        section: Section::Yours,
        title: title.or_else(name)?.into(),
        description: SharedString::default(),
        is_trusted: saved_code(&set).is_none(),
        set,
        is_in_use: false,
        file: Some(file.to_path_buf()),
    })
}

fn saved_cards(folder: &Path) -> Vec<Card> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let files = entries.map(|entry| entry.path()).filter(|file| {
        file.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(HSS_EXTENSION))
    });
    let mut cards: Vec<Card> = files.filter_map(|file| read_saved(&file)).collect();
    cards.sort_by_key(|card| (card.title.to_lowercase(), card.file.clone()));
    cards
}

/// Saves `set` as one of the user's own. Gives its card, and the Lua the user says yes to with it.
pub(super) fn save(
    folder: &Path,
    title: &str,
    set: &TemplateSet,
) -> Option<(Card, Option<LuaCodeId>)> {
    fs::create_dir_all(folder).ok()?;
    let is_plain = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
    let name: String = title.chars().filter(|c| is_plain(*c)).take(60).collect();
    let id = HssId::generate().ok()?;
    let file = folder.join(format!("{} {id}.{HSS_EXTENSION}", name.trim()));
    atomic_write(&file, &set.to_bytes(title).ok()?, None).ok()?;
    let card = read_saved(&file)?;
    let code = saved_code(&card.set);
    Some((card, code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_template_comes_back_and_its_lua_waits_until_it_is_remembered() {
        let folder = std::env::temp_dir().join(format!("hikari-gallery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let preset = read_karaoke_preset(BUILTIN_PRESETS[0].bytes).unwrap();
        let set = set_of_preset(&preset).unwrap();
        let (saved, code) = save(&folder, "Mine: <1>", &set).unwrap();
        fs::write(folder.join("broken.hss"), "HikariSub").unwrap();

        let found = saved_cards(&folder);
        assert_eq!(found.len(), 1);
        assert_eq!((&*found[0].title, &found[0].set), ("Mine: <1>", &saved.set));
        assert_eq!(found[0].set.templates_for("A").len(), preset.lines.len());
        assert_eq!(found[0].is_trusted, code.is_none());
        fs::remove_dir_all(&folder).unwrap();
    }
}
