use std::borrow::Cow;
use std::cmp::Reverse;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::mux::picks::has_language;
use crate::mux::recipes::{
    MuxPreset, MuxRule, join_shell_options, track_from_source, track_to_add,
};
use crate::mux::{
    MuxError, MuxPlan, MuxSource, MuxTrackPlan, OutputTokens, TrackType, expand_output_pattern,
    expand_title,
};

const LARGEST_PRESET_FILE: u64 = 1024 * 1024;
const FROM_SOURCE: &str = "source";
const FROM_THIS: &str = "this";
const NO_LANGUAGE: &str = "und";

/// Where a preset is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetId {
    /// The keys of `[mux]` itself.
    ProjectDefault,
    /// `[mux.preset."<name>"]`.
    Project(String),
    /// `<name>.toml` in the User folder's `mux-presets/`.
    Personal(String),
}

impl PresetId {
    pub fn is_project(&self) -> bool {
        !matches!(self, Self::Personal(_))
    }
}

/// The presets that could be read, in menu order, and the ones that couldn't with the reason.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Presets {
    pub found: Vec<(PresetId, MuxPreset)>,
    pub refused: Vec<(PresetId, String)>,
}

impl Presets {
    fn add(&mut self, id: PresetId, preset: Result<MuxPreset, impl std::fmt::Display>) {
        match preset {
            Ok(preset) => self.found.push((id, preset)),
            Err(reason) => self.refused.push((id, reason.to_string())),
        }
    }

    /// Reads a Project's `[mux]` table.
    pub fn add_project(&mut self, mux: &toml::Table) {
        let mut default = mux.clone();
        let named = default.remove("preset");
        default.remove("files");
        if !default.is_empty() {
            self.add(
                PresetId::ProjectDefault,
                toml::Value::Table(default).try_into(),
            );
        }
        for (name, preset) in named.iter().filter_map(toml::Value::as_table).flatten() {
            self.add(PresetId::Project(name.clone()), preset.clone().try_into());
        }
    }

    /// Reads the preset files in `folder`.
    pub fn add_personal(&mut self, folder: &Path) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        let mut files: Vec<_> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|file| file.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            self.add(PresetId::Personal(name.into_owned()), read_preset(&file));
        }
    }

    pub fn get(&self, id: &PresetId) -> Option<&MuxPreset> {
        let found = self.found.iter().find(|(found, _)| found == id)?;
        Some(&found.1)
    }
}

fn read_preset(file: &Path) -> Result<MuxPreset, String> {
    let size = fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size > LARGEST_PRESET_FILE {
        return Err(format!("{size} bytes"));
    }
    let text = fs::read_to_string(file).map_err(|e| e.to_string())?;
    toml::from_str(&text).map_err(|e| e.to_string())
}

/// Whether `name` can name a personal preset's file on every system.
pub fn is_preset_file_name(name: &str) -> bool {
    let device = name.split('.').next().unwrap_or_default().trim_end();
    let is_numbered = |prefix: &str| {
        device
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            && device.len() == prefix.len() + 1
            && device.ends_with(|c: char| c.is_ascii_digit())
    };
    let is_device = ["con", "prn", "aux", "nul"]
        .iter()
        .any(|reserved| device.eq_ignore_ascii_case(reserved))
        || is_numbered("com")
        || is_numbered("lpt");
    !name.is_empty()
        && name.len() <= 120
        && name.trim() == name
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !is_device
        && !name.contains(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c))
}

/// Whether `file` is in `folder` or would be when it is made, links followed.
///
/// Each part is looked at in turn, so a path that leads away is refused before anything outside
/// `folder` is touched.
pub fn stays_inside(file: &Path, folder: &Path) -> bool {
    let climbs = if cfg!(windows) {
        Climbs::BeforeLinks
    } else {
        Climbs::FromLinkTargets
    };
    leads_inside(file, folder, climbs)
}

/// Where `..` behind a link leads.
#[derive(Clone, Copy, PartialEq)]
enum Climbs {
    /// Windows takes `..` out of a path before it follows any link.
    BeforeLinks,
    FromLinkTargets,
}

fn leads_inside(file: &Path, folder: &Path, climbs: Climbs) -> bool {
    const MOST_LINKS: usize = 40;
    let Ok(real_folder) = folder.canonicalize() else {
        return false;
    };
    let below = |path: &Path| {
        let rest = path.strip_prefix(folder);
        let rest = rest.or_else(|_| path.strip_prefix(&real_folder));
        let rest = rest.or_else(|_| path.strip_prefix(without_verbatim_prefix(&real_folder)));
        Some(rest.ok()?.to_path_buf())
    };
    let Some(mut rest) = below(file) else {
        return false;
    };
    let mut real = real_folder.clone();
    let mut links = 0;
    loop {
        let mut parts = rest.components();
        let Some(part) = parts.next() else {
            return true;
        };
        let after = parts.as_path().to_path_buf();
        match part {
            Component::CurDir => rest = after,
            Component::ParentDir
                if real != real_folder && (climbs == Climbs::FromLinkTargets || links == 0) =>
            {
                real.pop();
                rest = after;
            }
            Component::Normal(name) => {
                let next = real.join(name);
                let Ok(target) = fs::read_link(&next) else {
                    real = next;
                    rest = after;
                    continue;
                };
                links += 1;
                if links > MOST_LINKS {
                    return false;
                }
                if target.is_relative() && !target.has_root() {
                    rest = target.join(after);
                } else {
                    let Some(target) = below(&target) else {
                        return false;
                    };
                    real.clone_from(&real_folder);
                    rest = target.join(after);
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
}

/// Windows gives the real path of a folder as `\\?\C:\…` or `\\?\UNC\server\…`, but the target of a link as `C:\…` or
/// `\\server\…`.
fn without_verbatim_prefix(path: &Path) -> Cow<'_, Path> {
    let Some(plain) = path.to_str().and_then(|path| path.strip_prefix(r"\\?\")) else {
        return path.into();
    };
    match plain.strip_prefix(r"UNC\") {
        Some(share) => PathBuf::from(format!(r"\\{share}")).into(),
        None => Path::new(plain).into(),
    }
}

pub(super) type Expand = fn(&str, &OutputTokens) -> Result<String, MuxError>;

/// The patterns that a plan's output and title may come from, the ones nearest to the user first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamePatterns {
    outputs: Vec<String>,
    titles: Vec<String>,
}

impl NamePatterns {
    pub fn add(&mut self, output: Option<&str>, title: Option<&str>) {
        self.outputs.extend(output.map(str::to_owned));
        self.titles.extend(title.map(str::to_owned));
    }

    /// The pattern that gives `output`, also when it named the file from another folder.
    pub(super) fn of_output(&self, output: &str, tokens: &OutputTokens) -> Option<String> {
        let whole = output_giving(output, self.outputs.iter().map(String::as_str), tokens);
        let in_another_folder = || {
            let (folder, name) = output.split_at(output.rfind('/').map_or(0, |at| at + 1));
            let names = self.outputs.iter();
            let names = names.filter_map(|pattern| pattern.rsplit('/').next());
            let name = output_giving(name, names, tokens)?;
            let folder = match folder {
                "" => String::new(),
                folder => pattern_for(folder, tokens, expand_output_pattern)?,
            };
            Some(folder + &name)
        };
        whole
            .or_else(in_another_folder)
            .or_else(|| pattern_for(output, tokens, expand_output_pattern))
    }

    pub(super) fn of_title(&self, title: &str, tokens: &OutputTokens) -> Option<String> {
        self.known_title(title, tokens)
            .or_else(|| pattern_for(title, tokens, expand_title))
    }

    fn known_title(&self, title: &str, tokens: &OutputTokens) -> Option<String> {
        let mut titles = self.titles.iter();
        titles
            .find(|pattern| gives(expand_title, pattern, tokens, title))
            .cloned()
    }
}

fn output_giving<'a>(
    output: &str,
    patterns: impl Iterator<Item = &'a str>,
    tokens: &OutputTokens,
) -> Option<String> {
    patterns
        .flat_map(|pattern| [pattern.to_owned(), format!("{pattern}.mkv")])
        .find(|pattern| gives(expand_output_pattern, pattern, tokens, output))
}

fn gives(expand: Expand, pattern: &str, tokens: &OutputTokens, text: &str) -> bool {
    expand(pattern, tokens).is_ok_and(|given| given == text)
}

/// Turns the choices made for one video into rules for other videos ("Save as template…").
/// `output` is the output as the user sees it.
pub fn preset_from_plan(
    plan: &MuxPlan,
    source: &MuxSource,
    names: &NamePatterns,
    output: &str,
    tokens: &OutputTokens,
) -> MuxPreset {
    let mut rules: Vec<MuxRule> = plan
        .tracks
        .iter()
        .filter_map(|track| rule_for(track, source))
        .collect();
    rules.sort_by_key(|rule| Reverse(rule.language.as_ref().map_or(0, String::len)));
    let title = plan.title.as_deref().unwrap_or_default();
    let title = match plan.title == source.title {
        true => names.known_title(title, tokens),
        false => names.of_title(title, tokens),
    };
    MuxPreset {
        output: names.of_output(output, tokens),
        title,
        chapters: Some(plan.chapters_choice),
        legacy_font_types: plan.legacy_font_types,
        subset_fonts: plan.subset_fonts,
        options: join_shell_options(&plan.additional_options),
        rule: rules,
    }
}

fn rule_for(track: &MuxTrackPlan, source: &MuxSource) -> Option<MuxRule> {
    let (before, from) = if track.from_source {
        let own = source
            .tracks
            .iter()
            .find(|own| own.id == track.source_track_id)
            .filter(|own| track.keep || !own.from_earlier_hikarisub_mux)?;
        (track_from_source(&track.source_file, own), FROM_SOURCE)
    } else {
        (track_to_add(&track.source_file, None, None), FROM_THIS)
    };
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let changed = |now: Option<bool>, was: Option<bool>| now.filter(|_| now != was);
    let language = text(&track.language);
    Some(MuxRule {
        track_type: Some(track.track_type),
        language: before.language.clone().filter(|_| track.from_source),
        from: Some(from.to_owned()),
        keep: Some(track.keep),
        name: Some(text(&track.name)).filter(|name| *name != text(&before.name)),
        set_language: Some(language)
            .filter(|language| !language.is_empty() && *language != text(&before.language)),
        default: changed(track.flags.default, before.flags.default),
        enabled: changed(track.flags.enabled, before.flags.enabled),
        forced: changed(track.flags.forced, before.flags.forced),
    })
}

/// `text` with the names in it as name parts; `None` when braces in it would be read as one.
fn pattern_for(text: &str, tokens: &OutputTokens, expand: Expand) -> Option<String> {
    if text.is_empty() || text.replace("{crc32}", "").contains(['{', '}']) {
        return None;
    }
    let with = |text: &str, part: &str| {
        let value = expand(part, tokens).ok()?;
        let at = last_whole_word(text, &value)?;
        let (before, after) = (&text[..at], &text[at + value.len()..]);
        Some(format!("{before}{part}{after}"))
    };
    let mut files = ["{video}", "{hss}"].into_iter();
    let pattern = files.find_map(|part| with(text, part));
    let mut pattern = pattern.unwrap_or_else(|| text.to_owned());
    for part in ["{title}", "{episode}"] {
        if let Some(more) = with(&pattern, part) {
            pattern = more;
        }
    }
    Some(pattern)
}

fn last_whole_word(text: &str, word: &str) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    text.rmatch_indices(word).map(|(at, _)| at).find(|&at| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(|c| c == '{' || c.is_alphanumeric())
            && !after.is_some_and(|c| c == '}' || c.is_alphanumeric())
    })
}

impl MuxRule {
    pub(super) fn matches(&self, track: &MuxTrackPlan) -> bool {
        let is_wanted = |wanted: TrackType| wanted == track.track_type;
        let comes_from = |from: &str| from.eq_ignore_ascii_case(FROM_SOURCE) == track.from_source;
        let language = track.language.as_deref().unwrap_or(NO_LANGUAGE);
        self.track_type.is_none_or(is_wanted)
            && self.from.as_deref().is_none_or(comes_from)
            && self
                .language
                .as_deref()
                .is_none_or(|prefix| has_language(language, prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_path_becomes_the_spelling_that_link_targets_have() {
        for (real, plain) in [
            (r"\\?\C:\subs", r"C:\subs"),
            (r"\\?\UNC\nas\subs", r"\\nas\subs"),
            (r"\\nas\subs", r"\\nas\subs"),
        ] {
            assert_eq!(without_verbatim_prefix(Path::new(real)), Path::new(plain));
        }
    }

    #[test]
    fn an_output_leaves_its_folder_by_no_way() {
        let base = std::env::temp_dir().join(format!("hikari-presets-{}", std::process::id()));
        let project = base.join("project");
        fs::create_dir_all(project.join("subs")).unwrap();
        fs::create_dir_all(base.join("other")).unwrap();
        let inside = |file: &str| stays_inside(&project.join(file), &project);
        assert!(inside("mux/new/ep04.mkv"));
        assert!(inside("subs/../ep04.mkv"));
        assert!(!inside("../other/ep04.mkv"));
        assert!(!inside("new/../../other/ep04.mkv"));
        assert!(!stays_inside(&base.join("other/ep04.mkv"), &project));
        assert!(!stays_inside(&base.join("project-2/ep04.mkv"), &project));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(base.join("other"), project.join("away")).unwrap();
            symlink(base.join("not-there.mkv"), project.join("later.mkv")).unwrap();
            assert!(!inside("away/ep04.mkv"));
            assert!(!inside("later.mkv"));
            symlink("../../other/ep04.mkv", project.join("subs/up.mkv")).unwrap();
            symlink(project.join("subs"), project.join("in")).unwrap();
            symlink("round", project.join("round")).unwrap();
            assert!(!inside("subs/up.mkv"));
            assert!(inside("in/ep04.mkv"));
            let climbing = |file: &str, climbs| leads_inside(&project.join(file), &project, climbs);
            assert!(climbing("in/../ep04.mkv", Climbs::FromLinkTargets));
            assert!(!climbing("in/../../ep04.mkv", Climbs::BeforeLinks));
            fs::create_dir_all(project.join("a/b")).unwrap();
            symlink(project.join("a/b"), project.join("deep")).unwrap();
            assert!(climbing("deep/../../ep04.mkv", Climbs::FromLinkTargets));
            assert!(!climbing("deep/../../ep04.mkv", Climbs::BeforeLinks));
            assert!(climbing("a/../deep/ep04.mkv", Climbs::BeforeLinks));
            assert!(!inside("round/ep04.mkv"));
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_name_keeps_the_parts_that_gave_it_and_gets_the_ones_it_shows() {
        let tokens = OutputTokens {
            video: "raw".into(),
            hss: "show-ep04".into(),
            episode: "04".into(),
            title: "Card Show".into(),
            lang: "pl".into(),
            ..OutputTokens::default()
        };
        let mut names = NamePatterns::default();
        names.add(
            Some("out/{title} {episode} [{lang}]"),
            Some("{title} ep {episode}"),
        );
        let outputs = [
            (
                "out/Card Show 04 [pl].mkv",
                "out/{title} {episode} [{lang}].mkv",
            ),
            (
                "../raw/Card Show 04 [pl].mkv",
                "../{video}/{title} {episode} [{lang}].mkv",
            ),
            ("Card Show 04 [pl].mkv", "{title} {episode} [{lang}].mkv"),
            (
                "out/Card Show – 04 {crc32}.mkv",
                "out/{title} – {episode} {crc32}.mkv",
            ),
            ("out/show-ep04 v2.mkv", "out/{hss} v2.mkv"),
        ];
        for (output, pattern) in outputs {
            let kept = names.of_output(output, &tokens);
            assert_eq!(kept.as_deref(), Some(pattern));
        }
        assert_eq!(names.of_output("{04}/raw.mkv", &tokens), None);
        for (title, pattern) in [
            ("Card Show ep 04", "{title} ep {episode}"),
            ("Card Show – 04", "{title} – {episode}"),
            ("title 04", "title {episode}"),
        ] {
            let kept = names.of_title(title, &tokens);
            assert_eq!(kept.as_deref(), Some(pattern));
        }
    }

    #[test]
    fn a_broken_preset_leaves_the_others_and_bad_file_names_are_refused() {
        let project = r#"
            title = "{video}"
            [preset.BD]
            options = "--no-cues"
            [preset.Broken]
            chapters = "all"
        "#;
        let mut presets = Presets::default();
        presets.add_project(&project.parse().unwrap());
        let names: Vec<_> = presets.found.iter().map(|(id, _)| id.clone()).collect();
        assert_eq!(
            names,
            [PresetId::ProjectDefault, PresetId::Project("BD".into())]
        );
        assert_eq!(presets.refused[0].0, PresetId::Project("Broken".into()));
        for bad in [
            "", "..", ".hidden", "a/b", "a\\b", "c:x", "NUL", "com1.x", "a ", "a.",
        ] {
            assert!(!is_preset_file_name(bad), "{bad}");
        }
        assert!(is_preset_file_name("Blu-ray 日本語 (v2)"));
    }
}
