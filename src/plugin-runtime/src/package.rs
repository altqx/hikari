use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;

use hikari_plugin_protocol::manifest::{
    ColourTheme, ContentFile, Dictionary, Manifest, ManifestProblem, parse_manifest,
};
use hikari_plugin_protocol::text::{
    Catalog, catalog_in_files, merge_catalog, missing_text, text_key,
};
use serde_json::Value;

use crate::archive::{UnpackLimits, UnpackProblem, UnpackProblemKind, good_package_path};
use crate::media::{interface_icon_problem, media_problem};
use crate::qml_imports::{is_qml_source, qml_import_problem};
use crate::zip::zip_entries;

pub const MANIFEST_NAME: &str = "hikari-plugin.json";
pub const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_PLATFORM_PACKAGE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_PACKAGE_FILES: usize = 4096;

pub fn this_platform() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-arm64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x64"
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
    )))]
    {
        "unknown"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageFile {
    pub path: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageProblemKind {
    NotAPackage,
    Link,
    TooLarge,
    BadPath,
    NoManifest,
    Manifest,
    MissingMain,
    Media,
    MissingPanel,
    QmlImport,
    MissingContent,
    BadContent,
    MissingProgram,
    MainProgramUnavailable,
    MissingText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageProblem {
    pub kind: PackageProblemKind,
    pub path: String,
    pub manifest: Option<Box<ManifestProblem>>,
    pub detail: String,
    pub limit: usize,
    pub at: String,
}

impl PackageProblem {
    pub fn new(
        kind: PackageProblemKind,
        path: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            path: path.into(),
            manifest: None,
            detail: detail.into(),
            limit: MAX_PACKAGE_BYTES,
            at: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub files: Vec<PackageFile>,
}

impl Package {
    pub fn find_file(&self, path: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.data.as_slice())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeSummary {
    pub theme_type: String,
    pub accent_titles: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeCheckError {
    pub path: String,
    pub message: String,
}

pub type ContentFileCheck = Box<dyn Fn(&[u8]) -> Option<String> + Send + Sync>;
pub type ThemeFileCheck = Box<dyn Fn(&[u8]) -> Result<ThemeSummary, ThemeCheckError> + Send + Sync>;

#[derive(Default)]
pub struct ContentFileChecks {
    pub style_catalogue: Option<ContentFileCheck>,
    pub karaoke_preset: Option<ContentFileCheck>,
    pub dictionary_aff: Option<ContentFileCheck>,
    pub dictionary_dic: Option<ContentFileCheck>,
    pub graph: Option<ContentFileCheck>,
    pub layout: Option<ContentFileCheck>,
    pub theme: Option<ThemeFileCheck>,
    pub icon_roles: Vec<String>,
}

fn find_file<'a>(files: &'a [PackageFile], path: &str) -> Option<&'a PackageFile> {
    files.iter().find(|f| f.path == path)
}

fn qml_problem(manifest: &Manifest, files: &[PackageFile]) -> Option<PackageProblem> {
    if !manifest.has_qml_panels() {
        return None;
    }
    for panel in &manifest.panels {
        if !panel.qml.is_empty() && find_file(files, &panel.qml).is_none() {
            return Some(PackageProblem::new(
                PackageProblemKind::MissingPanel,
                &panel.qml,
                "",
            ));
        }
        if !panel.entry.is_empty() && find_file(files, &panel.entry).is_none() {
            return Some(PackageProblem::new(
                PackageProblemKind::MissingPanel,
                &panel.entry,
                "",
            ));
        }
    }
    for file in files {
        if is_qml_source(&file.path) {
            let text = String::from_utf8_lossy(&file.data);
            if let Some(refused) = qml_import_problem(&file.path, &text) {
                return Some(PackageProblem::new(
                    PackageProblemKind::QmlImport,
                    &file.path,
                    refused,
                ));
            }
        }
    }
    None
}

fn check_content_file(
    path: &str,
    check: &Option<ContentFileCheck>,
    files: &[PackageFile],
) -> Option<PackageProblem> {
    let Some(file) = find_file(files, path) else {
        return Some(PackageProblem::new(
            PackageProblemKind::MissingContent,
            path,
            "",
        ));
    };
    if let Some(checker) = check
        && let Some(refused) = checker(&file.data)
    {
        return Some(PackageProblem::new(
            PackageProblemKind::BadContent,
            path,
            refused,
        ));
    }
    None
}

fn check_content_list(
    content: &[ContentFile],
    check: &Option<ContentFileCheck>,
    files: &[PackageFile],
) -> Option<PackageProblem> {
    for item in content {
        if let Some(problem) = check_content_file(&item.path, check, files) {
            return Some(problem);
        }
    }
    None
}

fn check_dictionaries(
    dictionaries: &[Dictionary],
    checks: &ContentFileChecks,
    files: &[PackageFile],
) -> Option<PackageProblem> {
    for dict in dictionaries {
        if let Some(problem) = check_content_file(&dict.aff, &checks.dictionary_aff, files) {
            return Some(problem);
        }
        if let Some(problem) = check_content_file(&dict.dic, &checks.dictionary_dic, files) {
            return Some(problem);
        }
    }
    None
}

fn default_theme_check(bytes: &[u8]) -> Result<ThemeSummary, ThemeCheckError> {
    let text = std::str::from_utf8(bytes).map_err(|_| ThemeCheckError {
        path: "/".to_owned(),
        message: "theme is not UTF-8".to_owned(),
    })?;
    let val: Value = serde_json::from_str(text).map_err(|e| ThemeCheckError {
        path: "/".to_owned(),
        message: format!("invalid JSON: {e}"),
    })?;
    let Some(obj) = val.as_object() else {
        return Err(ThemeCheckError {
            path: "/".to_owned(),
            message: "expected a JSON object".to_owned(),
        });
    };
    let Some(theme_type) = obj.get("type").and_then(Value::as_str) else {
        return Err(ThemeCheckError {
            path: "/type".to_owned(),
            message: "missing theme type".to_owned(),
        });
    };
    if !matches!(
        theme_type,
        "light" | "dark" | "highContrastLight" | "highContrastDark"
    ) {
        return Err(ThemeCheckError {
            path: "/type".to_owned(),
            message: format!("unknown theme type {theme_type}"),
        });
    }
    if !obj.get("roles").is_some_and(Value::is_object)
        && !obj.get("colours").is_some_and(Value::is_object)
        && !obj.get("colors").is_some_and(Value::is_object)
    {
        return Err(ThemeCheckError {
            path: "/".to_owned(),
            message: "missing colour roles".to_owned(),
        });
    }
    let mut accent_titles = Vec::new();
    if let Some(accents) = obj.get("accents").and_then(Value::as_array) {
        for accent in accents {
            let title = accent
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            accent_titles.push(title);
        }
    }
    Ok(ThemeSummary {
        theme_type: theme_type.to_owned(),
        accent_titles,
    })
}

fn check_themes(
    themes: &[ColourTheme],
    checks: &ContentFileChecks,
    files: &[PackageFile],
    english: &Catalog,
) -> Option<PackageProblem> {
    for theme in themes {
        let Some(file) = find_file(files, &theme.path) else {
            return Some(PackageProblem::new(
                PackageProblemKind::MissingContent,
                &theme.path,
                "",
            ));
        };
        let loaded = match &checks.theme {
            Some(checker) => checker(&file.data),
            None => default_theme_check(&file.data),
        };
        let summary = match loaded {
            Ok(s) => s,
            Err(err) => {
                let path = if err.path.is_empty() {
                    "/"
                } else {
                    err.path.as_str()
                };
                return Some(PackageProblem::new(
                    PackageProblemKind::BadContent,
                    &theme.path,
                    format!("fails the theme check at {path}: {}", err.message),
                ));
            }
        };
        if summary.theme_type != theme.theme_type {
            return Some(PackageProblem::new(
                PackageProblemKind::BadContent,
                &theme.path,
                format!(
                    "is a {} theme, and hikari-plugin.json lists it as {}",
                    summary.theme_type, theme.theme_type
                ),
            ));
        }
        for (i, title) in summary.accent_titles.iter().enumerate() {
            if let Some(key) = text_key(title)
                && !english.contains_key(key)
            {
                let mut p = PackageProblem::new(PackageProblemKind::MissingText, &theme.path, key);
                p.at = format!("/accents/{i}/title");
                return Some(p);
            }
        }
    }
    None
}

fn check_interface_icon_file(path: &str, files: &[PackageFile]) -> Option<PackageProblem> {
    let Some(file) = find_file(files, path) else {
        return Some(PackageProblem::new(
            PackageProblemKind::MissingContent,
            path,
            "",
        ));
    };
    if let Some(refused) = interface_icon_problem(file) {
        return Some(PackageProblem::new(
            PackageProblemKind::BadContent,
            path,
            refused,
        ));
    }
    None
}

fn check_interface_icons(
    manifest: &Manifest,
    roles: &[String],
    files: &[PackageFile],
) -> Option<PackageProblem> {
    for theme in &manifest.icon_themes {
        let folder = theme.folder.trim_end_matches('/');
        for role in roles {
            let path = format!("{folder}/{role}.svg");
            if let Some(problem) = check_interface_icon_file(&path, files) {
                return Some(problem);
            }
        }
    }
    for icon in &manifest.icons {
        if let Some(problem) = check_interface_icon_file(&icon.path, files) {
            return Some(problem);
        }
    }
    None
}

fn check_texts(
    manifest: &Manifest,
    files: &[PackageFile],
    english: &Catalog,
) -> Option<PackageProblem> {
    for file in files {
        if file.path.starts_with("i18n/") && file.path.ends_with(".json") {
            let Ok(text) = std::str::from_utf8(&file.data) else {
                return Some(PackageProblem::new(
                    PackageProblemKind::BadContent,
                    &file.path,
                    "isn't a JSON object of strings",
                ));
            };
            let mut ignored = Catalog::new();
            if merge_catalog(&mut ignored, text, &file.path).is_err() {
                return Some(PackageProblem::new(
                    PackageProblemKind::BadContent,
                    &file.path,
                    "isn't a JSON object of strings",
                ));
            }
        }
    }
    if let Some((at, key)) = missing_text(manifest, english) {
        let mut p = PackageProblem::new(PackageProblemKind::MissingText, MANIFEST_NAME, key);
        p.at = at;
        return Some(p);
    }
    None
}

fn unpack_problem(problem: UnpackProblem) -> PackageProblem {
    let kind = match problem.kind {
        UnpackProblemKind::Link => PackageProblemKind::Link,
        UnpackProblemKind::TooLarge => PackageProblemKind::TooLarge,
        _ => PackageProblemKind::NotAPackage,
    };
    PackageProblem {
        limit: MAX_PLATFORM_PACKAGE_BYTES,
        ..PackageProblem::new(kind, problem.path, "")
    }
}

/// Unpacks a `.hikariplugin` file in memory; [`open_package`] checks what it holds.
pub fn unpack_package(package: &[u8]) -> Result<Vec<PackageFile>, PackageProblem> {
    let limits = UnpackLimits {
        bytes: MAX_PLATFORM_PACKAGE_BYTES as u64,
        files: MAX_PACKAGE_FILES,
    };
    let entries = zip_entries(package, limits).map_err(unpack_problem)?;
    entries
        .iter()
        .filter(|entry| !entry.is_folder())
        .map(|entry| {
            Ok(PackageFile {
                path: entry.path.to_owned(),
                data: entry.read().map_err(unpack_problem)?,
            })
        })
        .collect()
}

/// Validates and opens an in-memory plugin package against manifest, path, media, panel, content, and i18n rules.
pub fn open_package(
    files: Vec<PackageFile>,
    api_version: i64,
    checks: &ContentFileChecks,
) -> Result<Package, PackageProblem> {
    if files.len() > MAX_PACKAGE_FILES {
        return Err(PackageProblem::new(PackageProblemKind::TooLarge, "", ""));
    }

    let mut total = 0usize;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut manifest_idx: Option<usize> = None;
    for (idx, file) in files.iter().enumerate() {
        total = total.saturating_add(file.data.len());
        if total > MAX_PLATFORM_PACKAGE_BYTES {
            let mut p = PackageProblem::new(PackageProblemKind::TooLarge, "", "");
            p.limit = MAX_PLATFORM_PACKAGE_BYTES;
            return Err(p);
        }
        let lower = file.path.to_ascii_lowercase();
        if !good_package_path(&file.path) || !seen.insert(lower) {
            return Err(PackageProblem::new(
                PackageProblemKind::BadPath,
                &file.path,
                "",
            ));
        }
        if file.path == MANIFEST_NAME {
            manifest_idx = Some(idx);
        }
    }

    let mut folders: HashSet<&str> = HashSet::new();
    for path in &seen {
        for (idx, _) in path.match_indices('/') {
            folders.insert(&path[..idx]);
        }
    }
    for path in &seen {
        if folders.contains(path.as_str()) {
            let original = files
                .iter()
                .find(|f| f.path.eq_ignore_ascii_case(path))
                .map_or(path.as_str(), |f| f.path.as_str());
            return Err(PackageProblem::new(
                PackageProblemKind::BadPath,
                original,
                "",
            ));
        }
    }

    let Some(manifest_idx) = manifest_idx else {
        return Err(PackageProblem::new(
            PackageProblemKind::NoManifest,
            MANIFEST_NAME,
            "",
        ));
    };

    let manifest_text = std::str::from_utf8(&files[manifest_idx].data).map_err(|_| {
        PackageProblem::new(
            PackageProblemKind::Manifest,
            MANIFEST_NAME,
            "manifest is not valid UTF-8",
        )
    })?;
    let manifest = parse_manifest(manifest_text, api_version).map_err(|mp| PackageProblem {
        kind: PackageProblemKind::Manifest,
        path: MANIFEST_NAME.to_owned(),
        manifest: Some(Box::new(mp)),
        detail: String::new(),
        limit: MAX_PACKAGE_BYTES,
        at: String::new(),
    })?;

    let holds = |path: &str| find_file(&files, path).is_some();
    if !manifest.main.is_empty() && !holds(&manifest.main) {
        return Err(PackageProblem::new(
            PackageProblemKind::MissingMain,
            &manifest.main,
            "",
        ));
    }
    if !manifest.wasm.is_empty() && !holds(&manifest.wasm) {
        return Err(PackageProblem::new(
            PackageProblemKind::MissingMain,
            &manifest.wasm,
            "",
        ));
    }

    let platform = this_platform();
    if let Some(main_prog) = manifest.program(&manifest.main_program)
        && !main_prog.platforms.contains_key(platform)
    {
        return Err(PackageProblem::new(
            PackageProblemKind::MainProgramUnavailable,
            &main_prog.title,
            "",
        ));
    }

    let mut for_one_platform = false;
    for program in &manifest.programs {
        for (plat, run) in &program.platforms {
            if run.download.is_some() || holds(&run.path) {
                continue;
            }
            if plat == platform {
                return Err(PackageProblem::new(
                    PackageProblemKind::MissingProgram,
                    &run.path,
                    "",
                ));
            }
            for_one_platform = true;
        }
    }
    if total > MAX_PACKAGE_BYTES && !for_one_platform {
        return Err(PackageProblem::new(PackageProblemKind::TooLarge, "", ""));
    }

    if let Some(problem) = media_problem(&manifest, &files) {
        return Err(problem);
    }
    if let Some(problem) = qml_problem(&manifest, &files) {
        return Err(problem);
    }
    if let Some(problem) = check_content_list(&manifest.styles, &checks.style_catalogue, &files)
        .or_else(|| check_content_list(&manifest.karaoke_presets, &checks.karaoke_preset, &files))
        .or_else(|| check_dictionaries(&manifest.dictionaries, checks, &files))
        .or_else(|| check_content_list(&manifest.graphs, &checks.graph, &files))
        .or_else(|| check_content_list(&manifest.layouts, &checks.layout, &files))
        .or_else(|| check_interface_icons(&manifest, &checks.icon_roles, &files))
    {
        return Err(problem);
    }

    let file_pairs: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|f| (f.path.clone(), f.data.clone()))
        .collect();
    let english = catalog_in_files(&file_pairs, "").map_err(|_| {
        PackageProblem::new(
            PackageProblemKind::BadContent,
            "i18n/en.json",
            "isn't a JSON object of strings",
        )
    })?;
    if let Some(problem) = check_texts(&manifest, &files, &english) {
        return Err(problem);
    }
    if let Some(problem) = check_themes(&manifest.themes, checks, &files, &english) {
        return Err(problem);
    }

    Ok(Package { manifest, files })
}

/// Reads a plugin folder from disk, skipping dotfiles and refusing symlinks or oversize trees.
pub fn read_plugin_folder(folder: &Path) -> Result<Vec<PackageFile>, PackageProblem> {
    if !folder.is_dir() {
        return Err(PackageProblem::new(
            PackageProblemKind::NoManifest,
            MANIFEST_NAME,
            "",
        ));
    }
    let mut files = Vec::new();
    let mut total = 0usize;
    collect_folder(folder, "", &mut files, &mut total)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn collect_folder(
    dir: &Path,
    prefix: &str,
    out: &mut Vec<PackageFile>,
    total: &mut usize,
) -> Result<(), PackageProblem> {
    let rd = fs::read_dir(dir)
        .map_err(|_| PackageProblem::new(PackageProblemKind::BadPath, prefix, ""))?;
    for entry_res in rd {
        let entry =
            entry_res.map_err(|_| PackageProblem::new(PackageProblemKind::BadPath, prefix, ""))?;
        let Ok(name) = entry.file_name().into_string() else {
            return Err(PackageProblem::new(PackageProblemKind::BadPath, prefix, ""));
        };
        if name.starts_with('.') {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let meta = fs::symlink_metadata(entry.path())
            .map_err(|_| PackageProblem::new(PackageProblemKind::BadPath, &rel, ""))?;
        if meta.file_type().is_symlink() {
            return Err(PackageProblem::new(PackageProblemKind::BadPath, &rel, ""));
        }
        if meta.is_dir() {
            collect_folder(&entry.path(), &rel, out, total)?;
        } else if meta.is_file() {
            if out.len() == MAX_PACKAGE_FILES {
                return Err(PackageProblem::new(PackageProblemKind::TooLarge, "", ""));
            }
            let remaining = MAX_PLATFORM_PACKAGE_BYTES.saturating_sub(*total);
            let file = fs::File::open(entry.path())
                .map_err(|_| PackageProblem::new(PackageProblemKind::BadPath, &rel, ""))?;
            let mut data = Vec::new();
            std::io::Read::read_to_end(
                &mut std::io::Read::take(file, (remaining as u64).saturating_add(1)),
                &mut data,
            )
            .map_err(|_| PackageProblem::new(PackageProblemKind::BadPath, &rel, ""))?;
            if data.len() > remaining {
                let mut p = PackageProblem::new(PackageProblemKind::TooLarge, "", "");
                p.limit = MAX_PLATFORM_PACKAGE_BYTES;
                return Err(p);
            }
            *total = total.saturating_add(data.len());
            out.push(PackageFile { path: rel, data });
        }
    }
    Ok(())
}
