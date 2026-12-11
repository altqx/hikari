use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::catalogs::{FontCatalogs, FontNameLower, compare_no_case, same_no_case};
use crate::service::{
    FontAttachment, FontReport, FontServiceEnvironment, FontServicePort, SelectionStage, SystemFace,
};

/// Platform semantics used for filter-character decoding and directory reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontListPlatform {
    Linux,
    Windows,
}

impl Default for FontListPlatform {
    fn default() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Summary of how the renderer resolved a single family request for the font picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickerResolutionKind {
    #[default]
    Missing,
    Requested,
    Substituted,
    Fallback,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickerResolution {
    pub kind: PickerResolutionKind,
    pub family: String,
    pub file: String,
    pub face_index: i64,
    pub emboldened: bool,
    pub italicized: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FamilyCheck {
    pub installed: bool,
    pub shown_in: String,
}

/// Result of reading an external fonts directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalFontsLoad {
    pub opened: bool,
    pub fonts: Vec<FontAttachment>,
}

fn lowered(s: &str, lower: &dyn Fn(char) -> char) -> String {
    s.chars().map(lower).collect()
}

fn has_no_case(list: &[String], name: &str, lower: &dyn Fn(char) -> char) -> bool {
    list.iter().any(|f| same_no_case(f, name, lower))
}

fn sort_no_case(list: &mut [String], lower: &dyn Fn(char) -> char) {
    list.sort_by(|a, b| compare_no_case(a, b, lower));
}

// MUST KILL: legacy incremental prefix cursor `k` is not reset between candidate fonts.
fn partial_search(
    fonts: &[String],
    partial: &str,
    lower: &dyn Fn(char) -> char,
) -> (Option<usize>, usize) {
    let pchars: Vec<char> = partial.chars().collect();
    if pchars.is_empty() {
        return (None, 0);
    }
    let mut k = 0usize;
    let mut last_match = 0usize;
    for (i, font) in fonts.iter().enumerate() {
        let fchars: Vec<char> = font.chars().map(lower).collect();
        if fchars.is_empty() || fchars[0] < pchars[0] {
            continue;
        }
        while k < pchars.len() && k < fchars.len() {
            if fchars[k] == pchars[k] {
                k += 1;
                last_match = i;
                if k >= pchars.len() {
                    return (Some(i), last_match);
                }
            } else if k > 0 && fchars[..k] != pchars[..k] {
                return (None, last_match);
            } else if fchars[k] > pchars[k] {
                return (Some(i), last_match);
            } else {
                break;
            }
        }
    }
    (None, last_match)
}

/// Extracts filter characters following legacy platform surrogate handling.
pub fn filter_characters(filter: &str, platform: FontListPlatform) -> Vec<char> {
    match platform {
        FontListPlatform::Windows => filter.chars().filter(|&c| (c as u32) <= 0xFFFF).collect(),
        FontListPlatform::Linux => filter.chars().collect(),
    }
}

/// Returns the primary display family name for `face`.
pub fn listed_family(face: &SystemFace) -> &str {
    if !face.listed_family.is_empty() {
        &face.listed_family
    } else {
        face.families.first().map_or("", String::as_str)
    }
}

/// Manages the cached system + external family lists and coverage-filtered subsets for the font picker.
pub struct FontFamilies<'a> {
    service: &'a dyn FontServicePort,
    lower: FontNameLower,
    platform: FontListPlatform,
    environment: FontServiceEnvironment,
    system_faces: Option<Vec<SystemFace>>,
    all: Vec<String>,
    filtered: Option<Vec<String>>,
    filter: String,
}

impl<'a> FontFamilies<'a> {
    pub fn new(
        service: &'a dyn FontServicePort,
        lower: FontNameLower,
        platform: FontListPlatform,
    ) -> Self {
        Self {
            service,
            lower,
            platform,
            environment: FontServiceEnvironment::default(),
            system_faces: None,
            all: Vec::new(),
            filtered: None,
            filter: String::new(),
        }
    }

    pub fn set_environment(&mut self, environment: FontServiceEnvironment) {
        self.environment = environment;
        self.all.clear();
        self.filtered = None;
    }

    pub fn set_system_faces(&mut self, faces: Vec<SystemFace>) {
        self.system_faces = Some(faces);
        self.all.clear();
        self.filtered = None;
    }

    fn picker_faces(&self) -> Vec<SystemFace> {
        if let Some(scanned) = &self.system_faces
            && self.environment.system_fonts
        {
            let mut ext_only = self.environment.clone();
            ext_only.system_fonts = false;
            let mut faces = scanned.clone();
            faces.extend(self.service.picker_faces(&ext_only));
            return faces;
        }
        self.service.picker_faces(&self.environment)
    }

    pub fn enumerate(&mut self) {
        let faces = self.picker_faces();
        let covers = if self.filtered.is_some() {
            let chars = filter_characters(&self.filter, self.platform);
            Some(self.service.faces_cover(&faces, &self.environment, &chars))
        } else {
            None
        };
        let mut all = Vec::new();
        let mut filtered = Vec::new();
        for (i, face) in faces.iter().enumerate() {
            let name = listed_family(face);
            if name.is_empty() {
                continue;
            }
            if !has_no_case(&all, name, self.lower.as_ref()) {
                all.push(name.to_owned());
            }
            if let Some(ref bits) = covers
                && bits.get(i).copied().unwrap_or(false)
                && !has_no_case(&filtered, name, self.lower.as_ref())
            {
                filtered.push(name.to_owned());
            }
        }
        sort_no_case(&mut all, self.lower.as_ref());
        self.all = all;
        if self.filtered.is_some() {
            sort_no_case(&mut filtered, self.lower.as_ref());
            self.filtered = Some(filtered);
        }
    }

    pub fn fonts(&mut self) -> &[String] {
        if self.all.is_empty() {
            self.enumerate();
        }
        &self.all
    }

    pub fn filtered_fonts(&mut self, filter: &str) -> &[String] {
        self.filter = filter.to_owned();
        if self.filtered.is_none() {
            self.filtered = Some(Vec::new());
            self.enumerate();
        }
        self.filtered.as_deref().unwrap_or(&[])
    }

    pub fn refilter(&mut self, filter: &str) {
        self.filter = filter.to_owned();
        if self.filtered.is_some() {
            self.enumerate();
        }
    }

    pub fn unreadable_external_fonts(&self) -> Vec<String> {
        if self.environment.external_fonts.is_empty() {
            return Vec::new();
        }
        let mut only_external = self.environment.clone();
        only_external.system_fonts = false;
        let faces = self.service.picker_faces(&only_external);
        self.environment
            .external_fonts
            .iter()
            .filter(|font| !faces.iter().any(|f| f.external_file == font.name))
            .map(|font| font.name.clone())
            .collect()
    }
}

/// Inserts `all_fonts` and `without_catalog` into `names` using legacy clamped insertion positions.
pub fn catalog_choices(names: &[String], all_fonts: &str, without_catalog: &str) -> Vec<String> {
    let mut list = names.to_vec();
    let insert = |list: &mut Vec<String>, what: &str, position: usize| {
        let max_pos = list.len().saturating_sub(1);
        let pos = position.min(max_pos);
        list.insert(pos, what.to_owned());
    };
    insert(&mut list, all_fonts, 0);
    insert(&mut list, without_catalog, 1);
    list
}

/// Returns the fonts shown for catalog choice index `selection` (`0` = all, `1` = uncategorized, `>=2` = named catalog).
pub fn catalog_view(
    selection: usize,
    value: &str,
    fonts: &[String],
    catalogs: &mut FontCatalogs,
) -> Vec<String> {
    if selection == 0 {
        return fonts.to_vec();
    }
    if selection == 1 {
        let mut list = fonts.to_vec();
        for catalog in catalogs.catalogs() {
            for font in &catalog.fonts {
                if let Some(pos) = list.iter().position(|f| f == font) {
                    list.remove(pos);
                }
            }
        }
        return list;
    }
    let mut list = Vec::new();
    if let Some(cfonts) = catalogs.sorted_fonts(value) {
        for font in cfonts {
            if fonts.iter().any(|f| f == font) {
                list.push(font.clone());
            }
        }
    }
    list
}

pub fn font_list_partial_index(
    fonts: &[String],
    partial: &str,
    lower: &dyn Fn(char) -> char,
) -> Option<usize> {
    let select = |pos: usize| {
        if fonts.is_empty() {
            None
        } else {
            Some(pos.min(fonts.len() - 1))
        }
    };
    if partial.is_empty() {
        return select(0);
    }
    let (found, last_match) = partial_search(fonts, &lowered(partial, lower), lower);
    select(found.unwrap_or(last_match))
}

pub fn font_list_name_index(
    fonts: &[String],
    name: &str,
    lower: &dyn Fn(char) -> char,
) -> Option<usize> {
    if let Some(pos) = fonts.iter().position(|f| same_no_case(f, name, lower)) {
        return Some(pos);
    }
    font_list_partial_index(fonts, name, lower)
}

pub fn catalog_list_partial_index(
    fonts: &[String],
    partial: &str,
    lower: &dyn Fn(char) -> char,
) -> usize {
    if partial.is_empty() {
        return 0;
    }
    let (found, last_match) = partial_search(fonts, &lowered(partial, lower), lower);
    found.unwrap_or(last_match)
}

pub fn picker_resolution(report: &FontReport, at: usize) -> PickerResolution {
    let Some(request) = report.requests.get(at) else {
        return PickerResolution::default();
    };
    let Some(base) = request
        .faces
        .iter()
        .filter_map(|&idx| report.faces.get(idx))
        .find(|f| f.code == 0)
    else {
        return PickerResolution::default();
    };
    let kind = if request.requested_family_found {
        PickerResolutionKind::Requested
    } else if base.stage == SelectionStage::Requested {
        PickerResolutionKind::Substituted
    } else {
        PickerResolutionKind::Fallback
    };
    let family = base
        .family_names
        .first()
        .cloned()
        .unwrap_or_else(|| base.postscript_name.clone());
    let where_str = if !base.attachment.is_empty() {
        &base.attachment
    } else {
        &base.path
    };
    let file = Path::new(where_str)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    PickerResolution {
        kind,
        family,
        file,
        face_index: base.face_index,
        emboldened: base.emboldened,
        italicized: base.italicized,
    }
}

pub fn family_check(resolution: &PickerResolution) -> FamilyCheck {
    FamilyCheck {
        installed: resolution.kind == PickerResolutionKind::Requested,
        shown_in: if resolution.kind == PickerResolutionKind::Missing {
            String::new()
        } else {
            resolution.family.clone()
        },
    }
}

fn wildcard_matches(pattern: &str, name: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return name.starts_with(prefix);
    }
    name == pattern
}

/// Loads readable `.ttf`/`.otf`/`.ttc`/`.pfb` files from an external folder prefix following legacy semantics.
pub fn load_external_fonts(
    path_prefix: &str,
    lower: &dyn Fn(char) -> char,
    platform: FontListPlatform,
) -> ExternalFontsLoad {
    let mut out = ExternalFontsLoad::default();
    let pattern = format!("{path_prefix}*");
    let slash = match platform {
        FontListPlatform::Windows => pattern.rfind(['\\', '/']),
        FontListPlatform::Linux => pattern.rfind('/'),
    };
    let (folder, filespec) = match slash {
        None => (".", pattern.as_str()),
        Some(0) => ("/", &pattern[1..]),
        Some(idx) => (&pattern[..idx], &pattern[idx + 1..]),
    };
    let Ok(read_dir) = fs::read_dir(folder) else {
        return out;
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if wildcard_matches(filespec, &name) {
            entries.push((entry.path(), name));
        }
    }
    // FindFirstFileW always finds "." on Windows; an empty folder reports closed on Linux.
    if platform == FontListPlatform::Linux && entries.is_empty() {
        return out;
    }
    out.opened = true;
    for (entry_path, file_name) in entries {
        let Ok(meta) = fs::metadata(&entry_path) else {
            continue;
        };
        if meta.is_dir() || (meta.len() & 0xFFFF_FFFF) == 0 {
            continue;
        }
        let ext_raw = file_name
            .rfind('.')
            .map_or(file_name.as_str(), |dot| &file_name[dot + 1..]);
        let ext = lowered(ext_raw, lower);
        if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "pfb") {
            continue;
        }
        let Ok(raw) = fs::read(&entry_path) else {
            continue;
        };
        out.fonts.push(FontAttachment {
            name: format!("{path_prefix}{file_name}"),
            bytes: Arc::from(raw),
        });
    }
    out
}
