use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::catalogs::FontCatalogs;
use crate::service::{FontAttachment, FontReport, SelectionStage, SystemFace};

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalFontsLoad {
    pub opened: bool,
    pub fonts: Vec<FontAttachment>,
}

fn lowered(s: &str, lower: &dyn Fn(char) -> char) -> String {
    s.chars().map(lower).collect()
}

/// Extracts filter characters following legacy platform surrogate handling.
pub fn filter_characters(filter: &str, platform: FontListPlatform) -> Vec<char> {
    match platform {
        FontListPlatform::Windows => filter.chars().filter(|&c| (c as u32) <= 0xFFFF).collect(),
        FontListPlatform::Linux => filter.chars().collect(),
    }
}

pub fn listed_family(face: &SystemFace) -> &str {
    if !face.listed_family.is_empty() {
        &face.listed_family
    } else {
        face.families.first().map_or("", String::as_str)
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
