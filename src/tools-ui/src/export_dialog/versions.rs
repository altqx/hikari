use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{Context, div, prelude::*, px};
use hikari_document::{LineId, SubtitleDocument};
use hikari_hss_session::HssBinding;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::CheckBox;
use serde_json::{Map, Value, json};

use super::{ExportDialogView, ExportFormat, ExportLineScope};
use crate::hss_export::{AssContents, HssVersion};

const VERSIONS_KEY: &str = "versions";
const EMBED_KEY: &str = "embedFiles";
const SOURCES_KEY: &str = "includeSources";

impl HssVersion {
    pub(super) const ALL: [Self; 3] = [Self::Everything, Self::ForcedOnly, Self::NoSoundLines];

    fn id(self) -> &'static str {
        match self {
            Self::Everything => "everything",
            Self::ForcedOnly => "forced",
            Self::NoSoundLines => "no-sdh",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Everything => "export-version-everything",
            Self::ForcedOnly => "export-version-forced",
            Self::NoSoundLines => "export-version-no-sound",
        }
    }

    pub(super) fn file(self, file: &Path) -> PathBuf {
        if self == Self::Everything {
            return file.to_path_buf();
        }
        let mut name = file.file_stem().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(self.id());
        if let Some(extension) = file.extension() {
            name.push(".");
            name.push(extension);
        }
        file.with_file_name(name)
    }
}

pub(super) struct HssChoices {
    versions: Vec<HssVersion>,
    pub(super) contents: AssContents,
}

impl Default for HssChoices {
    fn default() -> Self {
        Self {
            versions: vec![HssVersion::Everything],
            contents: AssContents::default(),
        }
    }
}

impl HssChoices {
    pub(super) fn remembered(choice: &Map<String, Value>) -> Self {
        let mut choices = Self::default();
        if let Some(ids) = choice.get(VERSIONS_KEY).and_then(Value::as_array) {
            let has = |version: &HssVersion| ids.iter().any(|id| id == version.id());
            let versions: Vec<_> = HssVersion::ALL.into_iter().filter(has).collect();
            if !versions.is_empty() {
                choices.versions = versions;
            }
        }
        let is_on = |key| choice.get(key).and_then(Value::as_bool);
        if let Some(on) = is_on(EMBED_KEY) {
            choices.contents.embed_files = on;
        }
        if let Some(on) = is_on(SOURCES_KEY) {
            choices.contents.include_sources = on;
        }
        choices
    }

    pub(super) fn remember_in(&self, choice: &mut Value) {
        choice[EMBED_KEY] = json!(self.contents.embed_files);
        choice[SOURCES_KEY] = json!(self.contents.include_sources);
    }

    pub(super) fn remember_versions_in(&self, choice: &mut Value) {
        let versions: Vec<_> = self.versions.iter().map(|version| version.id()).collect();
        choice[VERSIONS_KEY] = json!(versions);
    }
}

#[derive(Default)]
pub(super) struct MarkedLines {
    forced: HashSet<LineId>,
    sound: HashSet<LineId>,
}

impl MarkedLines {
    pub(super) fn of(document: &SubtitleDocument, comments: bool) -> Self {
        let mut marked = Self::default();
        let Some(binding) = HssBinding::of(document) else {
            return marked;
        };
        for (id, details) in binding.line_details(document) {
            let line = document.line(id);
            if !line.is_some_and(|line| comments || !(line.comment || line.unparsed)) {
                continue;
            }
            if details.forced {
                marked.forced.insert(id);
            }
            if details.sound {
                marked.sound.insert(id);
            }
        }
        marked
    }

    fn count(
        &self,
        version: HssVersion,
        chosen: usize,
        written_by: impl Fn(LineId) -> usize,
    ) -> usize {
        let count = |lines: &HashSet<LineId>| lines.iter().map(|id| written_by(*id)).sum();
        match version {
            HssVersion::Everything => chosen,
            HssVersion::ForcedOnly => count(&self.forced),
            HssVersion::NoSoundLines => chosen.saturating_sub(count(&self.sound)),
        }
    }
}

impl ExportDialogView {
    pub fn versions_visible(&self) -> bool {
        self.is_hss && self.plugin_format.is_none()
    }

    pub fn versions(&self) -> &[HssVersion] {
        if self.versions_visible() {
            &self.hss_choices.versions
        } else {
            &[HssVersion::Everything]
        }
    }

    pub fn set_version(&mut self, version: HssVersion, on: bool, cx: &mut Context<Self>) {
        let versions = &mut self.hss_choices.versions;
        versions.retain(|it| *it != version);
        if on {
            versions.push(version);
            versions.sort_unstable();
        }
        self.question = None;
        cx.notify();
    }

    pub fn set_ass_contents(&mut self, contents: AssContents, cx: &mut Context<Self>) {
        self.hss_choices.contents = contents;
        cx.notify();
    }

    pub(super) fn count_versions(
        &mut self,
        (all, selected, shown): (usize, usize, usize),
        cx: &mut Context<Self>,
    ) -> [usize; 3] {
        let Some(session) = self.target_session(cx) else {
            return [0; 3];
        };
        let session = session.read(cx);
        let marked = self.line_counts.marked();
        let written_by = |id, is_chosen: bool| match is_chosen {
            true => self.line_counts.written_by(id),
            false => 0,
        };
        HssVersion::ALL.map(|version| match self.line_scope {
            ExportLineScope::All => marked.count(version, all, |id| written_by(id, true)),
            ExportLineScope::Selected => {
                let chosen = &session.selection().selected;
                marked.count(version, selected, |id| written_by(id, chosen.contains(&id)))
            }
            ExportLineScope::Shown => {
                let chosen = self.shown_lines.as_ref();
                let is_shown = |id| chosen.is_none_or(|lines| lines.contains(&id));
                marked.count(version, shown, |id| written_by(id, is_shown(id)))
            }
        })
    }

    pub(super) fn versions_column(&self, counts: [usize; 3], cx: &Context<Self>) -> gpui::Div {
        let chosen = self.versions();
        let rows = HssVersion::ALL.into_iter().zip(counts);
        let rows = rows.map(|(version, count)| {
            let file = version.file(Path::new(&self.destination));
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let label = crate::with_app_i18n(cx, |i18n| {
                let mut args = FluentArgs::new();
                args.set("version", FluentValue::from(i18n.get(version.name())));
                args.set("file", FluentValue::from(name));
                args.set("count", FluentValue::from(count as i64));
                i18n.format("export-version", &args)
            });
            let this = cx.entity().downgrade();
            CheckBox::new(version.name(), label)
                .checked(chosen.contains(&version))
                .disabled(self.reported)
                .on_toggle(move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| this.set_version(version, on, cx));
                })
        });
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(rows)
    }

    pub(super) fn ass_contents_rows(&self, cx: &Context<Self>) -> Vec<CheckBox> {
        if !self.versions_visible() || self.format != ExportFormat::Ass {
            return Vec::new();
        }
        type Set = fn(&mut AssContents, bool);
        let contents = self.hss_choices.contents;
        let embed: Set = |contents, on| contents.embed_files = on;
        let sources: Set = |contents, on| contents.include_sources = on;
        [
            ("export-embed-files", contents.embed_files, embed),
            ("export-include-sources", contents.include_sources, sources),
        ]
        .into_iter()
        .map(|(key, is_on, set)| {
            let this = cx.entity().downgrade();
            let label = crate::with_app_i18n(cx, |i18n| i18n.get(key).into_owned());
            CheckBox::new(key, label)
                .checked(is_on)
                .disabled(self.reported)
                .on_toggle(move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        let mut contents = this.hss_choices.contents;
                        set(&mut contents, on);
                        this.set_ass_contents(contents, cx);
                    });
                })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_has_a_file_of_its_own() {
        let files = |name: &str| HssVersion::ALL.map(|version| version.file(Path::new(name)));
        let expected = ["/s/ep.04.ass", "/s/ep.04.forced.ass", "/s/ep.04.no-sdh.ass"];
        assert_eq!(files("/s/ep.04.ass"), expected.map(PathBuf::from));
    }
}
