use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_document::{
    AttachmentFile, AttachmentWarning, Command, CommandRefusal, DocumentId, SubtitleDocument,
    attachment_warnings_for_files, can_attach, safe_attachment_name,
};
use hikari_fonts::{
    CoverageCheck, FaceTraits, FontAttachment, FontCategory, FontServiceEnvironment,
    FontServicePort, MAX_FONT_FILE_BYTES, SystemFace, canonical_script_name, check_chars_coverage,
    detect_char_script, font_names, has_glyph, infer_traits_from_name, inspect_face_traits,
    is_font_extension, listed_family, read_font_file, script_sample_chars, sha256_hex,
    suggest_installed_equivalents, try_external_faces,
};
use hikari_subtitle::{
    AttachmentKind, SubtitleFormat, attachment_bytes, attachment_name, attachments, decode_styles,
};
use hikari_workspace::project_file::ProjectFile;
use serde_json::{Map, Value, json};

use crate::file_ops::{
    KeptInFolder, check_write_place, granted_folder, load_confined_subtitle_document,
    project_folder,
};
use crate::folder::{path_inside, weakly_canonical};
use crate::host::{ApiHost, FontHost, StagedFile};
use crate::operations::{resolve_document, target};
use crate::registry::{
    Api, ApiError, ApiResult, Caller, GrantedFolder, PROJECT_FOLDER_HANDLE, err, err_with, errors,
    fail, fail_with,
};

const DEFAULT_LIST_LIMIT: usize = 200;
const MAX_LIST_LIMIT: usize = 500;
const DEFAULT_SEARCH_LIMIT: usize = 25;
const MAX_SEARCH_LIMIT: usize = 100;
const DEFAULT_MAX_MISSING_GLYPHS: usize = 200;
const MAX_FONT_SUGGESTIONS: usize = 5;
const MAX_SAMPLE_MISSING_CHARS: usize = 12;
const MAX_PROJECT_SCAN_DEPTH: usize = 3;
const MAX_PROJECT_SCAN_FILES: usize = 512;
const BYTE_ORDER_MARK: char = '\u{FEFF}';

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum FontTier {
    Attached,
    Project,
    System,
}

impl FontTier {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Attached => "attached",
            Self::Project => "project",
            Self::System => "system",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "attached" => Some(Self::Attached),
            "project" => Some(Self::Project),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct FontEntry {
    tier: FontTier,
    family: String,
    families: Vec<String>,
    style: String,
    postscript_name: String,
    weight: i32,
    width: i32,
    italic: bool,
    face_index: u32,
    display_file: String,
    source_path: Option<PathBuf>,
    bytes: Option<Arc<[u8]>>,
    system_face: Option<SystemFace>,
}

#[derive(Clone)]
struct AttachedFontRecord {
    row_index: usize,
    name: String,
    size: usize,
    families: Vec<String>,
    bytes: Arc<[u8]>,
}

struct FontInventory {
    entries: Vec<FontEntry>,
    attached_records: Vec<AttachedFontRecord>,
    project_folders: Vec<String>,
    service_env: FontServiceEnvironment,
}

fn bad_param(pointer: &str, why: &str) -> Box<ApiError> {
    err_with(
        errors::INVALID_PARAMS,
        format!("Parameter {pointer}: {why}."),
        json!({ "pointer": pointer }),
    )
}

fn normalize_family(name: &str) -> String {
    name.trim().trim_start_matches('@').to_ascii_lowercase()
}

fn file_basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

fn file_stem_lower(name: &str) -> String {
    let base = file_basename(name);
    let stem = base.rsplit_once('.').map_or(base.as_str(), |(s, _)| s);
    stem.to_ascii_lowercase()
}

fn path_has_font_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_font_extension)
}

fn legacy_atoi(s: &str) -> i32 {
    let trimmed = s.trim_start();
    let mut chars = trimmed.chars().peekable();
    let mut sign = 1i64;
    if let Some(&c) = chars.peek() {
        if c == '-' {
            sign = -1;
            chars.next();
        } else if c == '+' {
            chars.next();
        }
    }
    let mut val = 0i64;
    for c in chars {
        if let Some(d) = c.to_digit(10) {
            val = val.saturating_mul(10).saturating_add(d as i64);
        } else {
            break;
        }
    }
    (sign * val) as i32
}

fn parse_sources(params: &Value) -> Result<Option<HashSet<FontTier>>, Box<ApiError>> {
    let Some(arr) = params.get("sources").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut out = HashSet::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(raw) = item.as_str() else {
            return Err(bad_param(
                &format!("/sources/{idx}"),
                "expected a source tier string",
            ));
        };
        let Some(tier) = FontTier::parse(raw) else {
            return Err(bad_param(
                &format!("/sources/{idx}"),
                "expected one of system, project, attached",
            ));
        };
        out.insert(tier);
    }
    Ok(Some(out))
}

fn optional_document<'a>(
    host: &'a ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<Option<(DocumentId, &'a hikari_document::DocumentSession)>, Box<ApiError>> {
    let Some(docs) = host.documents.as_deref() else {
        if params.get("document").is_some() {
            return Err(err(errors::UNAVAILABLE, "No documents are available."));
        }
        return Ok(None);
    };
    if params.get("document").is_some() {
        let id = resolve_document(docs, caller, params)?;
        let session = docs
            .session(id)
            .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?;
        return Ok(Some((id, session)));
    }
    Ok(docs
        .editing_target()
        .and_then(|id| docs.session(id).map(|session| (id, session))))
}

fn project_root_for(
    host: &ApiHost<'_>,
    caller: &Caller,
    doc_id: Option<DocumentId>,
) -> Option<PathBuf> {
    if !caller.project.is_empty() {
        return Some(PathBuf::from(&caller.project));
    }
    if caller.reviewed {
        return None;
    }
    let project = host.project?;
    let state = doc_id
        .and_then(|id| project.project_of(id))
        .or_else(|| project.project())?;
    (!state.root.is_empty()).then(|| PathBuf::from(state.root))
}

fn relative_display(root: Option<&Path>, path: &Path) -> String {
    if let Some(root) = root {
        let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let canon_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(rel) = canon_path.strip_prefix(&canon_root) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn collect_project_font_files(
    root: Option<&Path>,
    folder: &Path,
    kept: Option<&KeptInFolder<'_>>,
    depth: usize,
    out: &mut Vec<(PathBuf, String)>,
) {
    if depth > MAX_PROJECT_SCAN_DEPTH || out.len() >= MAX_PROJECT_SCAN_FILES {
        return;
    }
    let Ok(canon_folder) = fs::canonicalize(folder) else {
        return;
    };
    let canon_root = root.and_then(|r| fs::canonicalize(r).ok());
    if let Some(ref cr) = canon_root
        && !canon_folder.starts_with(cr)
    {
        return;
    }
    let Ok(read_dir) = fs::read_dir(&canon_folder) else {
        return;
    };
    let mut children: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
    children.sort();
    for child in children {
        if out.len() >= MAX_PROJECT_SCAN_FILES {
            break;
        }
        let Ok(canon_child) = fs::canonicalize(&child) else {
            continue;
        };
        if !canon_child.starts_with(&canon_folder) {
            continue;
        }
        if let Some(ref cr) = canon_root
            && !canon_child.starts_with(cr)
        {
            continue;
        }
        let rel = relative_display(root, &canon_child);
        if canon_child.is_dir() {
            if let Some(kept) = kept
                && kept.check(&rel, &canon_child, true).is_err()
            {
                continue;
            }
            collect_project_font_files(root, &canon_child, kept, depth + 1, out);
        } else if canon_child.is_file() && path_has_font_extension(&canon_child) {
            if let Some(kept) = kept
                && kept.check(&rel, &canon_child, false).is_err()
            {
                continue;
            }
            out.push((canon_child, rel));
        }
    }
}

fn extract_attached_fonts(doc: &SubtitleDocument) -> Vec<AttachedFontRecord> {
    let listed = attachments(doc.parts());
    let mut out = Vec::new();
    for (row_index, item) in listed.iter().enumerate() {
        if item.kind != AttachmentKind::Font {
            continue;
        }
        let name = String::from_utf8_lossy(&item.name).into_owned();
        let bytes: Arc<[u8]> = attachment_bytes(doc.parts(), row_index).into();
        let families = font_names(&bytes);
        out.push(AttachedFontRecord {
            row_index,
            name,
            size: item.decoded_size,
            families,
            bytes,
        });
    }
    out
}

fn dedup_blank_variable_faces(entries: &mut Vec<FontEntry>) {
    let named_keys: HashSet<(FontTier, String, String)> = entries
        .iter()
        .filter(|e| !e.style.is_empty() || !e.postscript_name.is_empty())
        .map(|e| {
            (
                e.tier,
                normalize_family(&e.family),
                e.display_file.to_ascii_lowercase(),
            )
        })
        .collect();
    if named_keys.is_empty() {
        return;
    }
    entries.retain(|e| {
        !e.style.is_empty()
            || !e.postscript_name.is_empty()
            || !named_keys.contains(&(
                e.tier,
                normalize_family(&e.family),
                e.display_file.to_ascii_lowercase(),
            ))
    });
}

fn build_inventory(
    host: &ApiHost<'_>,
    caller: &Caller,
    doc: Option<(Option<DocumentId>, &SubtitleDocument)>,
    tiers: Option<&HashSet<FontTier>>,
) -> FontInventory {
    let want = |tier: FontTier| tiers.is_none_or(|set| set.contains(&tier));
    let mut entries = Vec::new();
    let mut attached_records = Vec::new();
    let mut project_folders = Vec::new();
    let mut env_attachments = Vec::new();
    let mut env_external = Vec::new();

    if let Some((_, subtitle_doc)) = doc {
        attached_records = extract_attached_fonts(subtitle_doc);
        if want(FontTier::Attached) {
            for rec in &attached_records {
                if rec.bytes.is_empty() {
                    continue;
                }
                let attachment = FontAttachment {
                    name: rec.name.clone(),
                    bytes: Arc::clone(&rec.bytes),
                };
                env_attachments.push(attachment.clone());
                if let Ok(faces) = try_external_faces(&attachment) {
                    for face in faces {
                        let family = listed_family(&face).to_owned();
                        if family.is_empty() {
                            continue;
                        }
                        entries.push(FontEntry {
                            tier: FontTier::Attached,
                            family,
                            families: face.families,
                            style: face.style,
                            postscript_name: face.postscript_name,
                            weight: face.weight,
                            width: face.width,
                            italic: face.italic,
                            face_index: face.index.max(0) as u32,
                            display_file: rec.name.clone(),
                            source_path: None,
                            bytes: Some(Arc::clone(&rec.bytes)),
                            system_face: None,
                        });
                    }
                }
            }
        }
    }

    let doc_id = doc.and_then(|(id, _)| id);
    let project_root = project_root_for(host, caller, doc_id);
    if want(FontTier::Project)
        && let Some(ref root) = project_root
        && let Ok(canon_root) = fs::canonicalize(root)
    {
        let granted_proj = project_folder(host, caller);
        let allowed_for_caller = !caller.reviewed || granted_proj.is_some();
        let kept = granted_proj
            .as_ref()
            .and_then(|folder| KeptInFolder::new(host, caller, folder));

        if allowed_for_caller {
            let mut candidate_dirs: Vec<PathBuf> = Vec::new();
            if let Some(font_host) = host.fonts {
                candidate_dirs.extend(font_host.project_font_folders(doc_id));
            }
            for configured in ProjectFile::open(root).font_folders() {
                if !candidate_dirs.contains(&configured) {
                    candidate_dirs.push(configured);
                }
            }
            let default_dir = root.join("fonts");
            if default_dir.is_dir() && !candidate_dirs.contains(&default_dir) {
                candidate_dirs.push(default_dir);
            }

            let mut seen_dirs = HashSet::new();
            let mut seen_hashes = HashSet::new();
            for dir in candidate_dirs {
                let Ok(canon_dir) = fs::canonicalize(&dir) else {
                    continue;
                };
                if !canon_dir.starts_with(&canon_root) {
                    continue;
                }
                if !seen_dirs.insert(canon_dir.clone()) {
                    continue;
                }
                let rel_dir = relative_display(Some(root.as_path()), &canon_dir);
                if let Some(ref kept) = kept
                    && kept.check(&rel_dir, &canon_dir, true).is_err()
                {
                    continue;
                }
                project_folders.push(rel_dir);
                let mut files = Vec::new();
                collect_project_font_files(
                    Some(root.as_path()),
                    &canon_dir,
                    kept.as_ref(),
                    0,
                    &mut files,
                );
                for (path, rel) in files {
                    let Some(raw) = read_font_file(&path) else {
                        continue;
                    };
                    let bytes: Arc<[u8]> = raw.into();
                    let hash = sha256_hex(&bytes);
                    if !seen_hashes.insert(hash) {
                        continue;
                    }
                    let attachment = FontAttachment {
                        name: rel.clone(),
                        bytes: Arc::clone(&bytes),
                    };
                    env_external.push(attachment.clone());
                    if let Ok(faces) = try_external_faces(&attachment) {
                        for face in faces {
                            let family = listed_family(&face).to_owned();
                            if family.is_empty() {
                                continue;
                            }
                            entries.push(FontEntry {
                                tier: FontTier::Project,
                                family,
                                families: face.families,
                                style: face.style,
                                postscript_name: face.postscript_name,
                                weight: face.weight,
                                width: face.width,
                                italic: face.italic,
                                face_index: face.index.max(0) as u32,
                                display_file: rel.clone(),
                                source_path: Some(path.clone()),
                                bytes: Some(Arc::clone(&bytes)),
                                system_face: None,
                            });
                        }
                    }
                }
            }

            if let Some(font_host) = host.fonts {
                for ext in font_host.project_fonts(doc_id) {
                    if ext.bytes.is_empty() {
                        continue;
                    }
                    let display = file_basename(&ext.name);
                    if let Some(ref kept) = kept {
                        let synthetic = canon_root.join(&display);
                        if kept.check(&display, &synthetic, false).is_err() {
                            continue;
                        }
                    }
                    let hash = sha256_hex(&ext.bytes);
                    if !seen_hashes.insert(hash) {
                        continue;
                    }
                    env_external.push(ext.clone());
                    if let Ok(faces) = try_external_faces(&ext) {
                        for face in faces {
                            let family = listed_family(&face).to_owned();
                            if family.is_empty() {
                                continue;
                            }
                            entries.push(FontEntry {
                                tier: FontTier::Project,
                                family,
                                families: face.families,
                                style: face.style,
                                postscript_name: face.postscript_name,
                                weight: face.weight,
                                width: face.width,
                                italic: face.italic,
                                face_index: face.index.max(0) as u32,
                                display_file: display.clone(),
                                source_path: None,
                                bytes: Some(Arc::clone(&ext.bytes)),
                                system_face: None,
                            });
                        }
                    }
                }
            }
        }
    }

    if want(FontTier::System)
        && let Some(service) = host.fonts.and_then(FontHost::service)
    {
        let allowed_dirs: Vec<PathBuf> = service
            .font_directories()
            .into_iter()
            .filter_map(|d| fs::canonicalize(d).ok())
            .collect();
        for face in service.system_faces() {
            let family = listed_family(&face).to_owned();
            if family.is_empty() {
                continue;
            }
            let display_file = if !face.path.is_empty() {
                file_basename(&face.path)
            } else {
                file_basename(&face.external_file)
            };
            let source_path = if !face.path.is_empty() {
                let candidate = PathBuf::from(&face.path);
                if allowed_dirs.is_empty() {
                    Some(candidate)
                } else {
                    fs::canonicalize(&candidate)
                        .ok()
                        .filter(|real| allowed_dirs.iter().any(|dir| real.starts_with(dir)))
                }
            } else {
                None
            };
            entries.push(FontEntry {
                tier: FontTier::System,
                family,
                families: face.families.clone(),
                style: face.style.clone(),
                postscript_name: face.postscript_name.clone(),
                weight: if face.weight > 0 { face.weight } else { 400 },
                width: if face.width > 0 { face.width } else { 100 },
                italic: face.italic,
                face_index: face.index.max(0) as u32,
                display_file,
                source_path,
                bytes: None,
                system_face: Some(face),
            });
        }
    }

    dedup_blank_variable_faces(&mut entries);

    let service_env = FontServiceEnvironment {
        generation: 0,
        system_fonts: true,
        default_family: String::new(),
        attachments: env_attachments,
        external_fonts: env_external,
    };

    FontInventory {
        entries,
        attached_records,
        project_folders,
        service_env,
    }
}

fn load_entry_bytes(
    entry: &FontEntry,
    cache: &mut HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> Option<Arc<[u8]>> {
    if let Some(ref bytes) = entry.bytes {
        return Some(Arc::clone(bytes));
    }
    let path = entry.source_path.as_ref()?;
    if let Some(cached) = cache.get(path) {
        return cached.clone();
    }
    let loaded = read_font_file(path)
        .filter(|raw| {
            let att = FontAttachment {
                name: entry.display_file.clone(),
                bytes: Arc::from(raw.as_slice()),
            };
            try_external_faces(&att).is_ok_and(|faces| !faces.is_empty())
        })
        .map(Arc::<[u8]>::from);
    cache.insert(path.clone(), loaded.clone());
    loaded
}

fn entry_traits(entry: &FontEntry, cache: &mut HashMap<PathBuf, Option<Arc<[u8]>>>) -> FaceTraits {
    if let Some(bytes) = load_entry_bytes(entry, cache) {
        return inspect_face_traits(&bytes, entry.face_index, &entry.family);
    }
    let (monospace, category) = infer_traits_from_name(&entry.family);
    FaceTraits {
        monospace,
        category,
        variable_axes: Vec::new(),
        scripts: Vec::new(),
    }
}

fn entry_matches_family(entry: &FontEntry, norm_family: &str) -> bool {
    normalize_family(&entry.family) == norm_family
        || entry
            .families
            .iter()
            .any(|f| normalize_family(f) == norm_family)
        || (!entry.postscript_name.is_empty()
            && normalize_family(&entry.postscript_name) == norm_family)
}

fn entry_covers_chars(
    entry: &FontEntry,
    chars: &[char],
    service: Option<&dyn FontServicePort>,
    env: &FontServiceEnvironment,
    cache: &mut HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> CoverageCheck {
    if let Some(bytes) = load_entry_bytes(entry, cache) {
        return check_chars_coverage(&bytes, entry.face_index, chars);
    }
    if let (Some(svc), Some(sf)) = (service, &entry.system_face) {
        let mut covered = Vec::new();
        let mut missing = Vec::new();
        for &ch in chars {
            let ok = svc
                .faces_cover(std::slice::from_ref(sf), env, &[ch])
                .first()
                .copied()
                .unwrap_or(false);
            if ok {
                covered.push(ch);
            } else {
                missing.push(ch);
            }
        }
        return CoverageCheck { covered, missing };
    }
    CoverageCheck {
        covered: Vec::new(),
        missing: chars.to_vec(),
    }
}

fn entry_has_glyph(
    entry: &FontEntry,
    ch: char,
    service: Option<&dyn FontServicePort>,
    env: &FontServiceEnvironment,
    cache: &mut HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> bool {
    if let Some(bytes) = load_entry_bytes(entry, cache) {
        return has_glyph(&bytes, entry.face_index, ch);
    }
    if let (Some(svc), Some(sf)) = (service, &entry.system_face) {
        return svc
            .faces_cover(std::slice::from_ref(sf), env, &[ch])
            .first()
            .copied()
            .unwrap_or(false);
    }
    false
}

fn face_to_json(entry: &FontEntry, traits: &FaceTraits) -> Value {
    let axes: Vec<Value> = traits
        .variable_axes
        .iter()
        .map(|a| {
            json!({
                "tag": a.tag,
                "name": a.name,
                "min": f64::from(a.min),
                "default": f64::from(a.default),
                "max": f64::from(a.max),
            })
        })
        .collect();
    json!({
        "family": entry.family,
        "families": entry.families,
        "style": entry.style,
        "postscriptName": entry.postscript_name,
        "weight": entry.weight,
        "width": entry.width,
        "italic": entry.italic,
        "monospace": traits.monospace,
        "category": traits.category.as_str(),
        "source": entry.tier.as_str(),
        "file": entry.display_file,
        "faceIndex": entry.face_index,
        "variableAxes": axes,
        "scripts": traits.scripts,
    })
}

fn codepoint_json(ch: char) -> Value {
    json!({
        "codepoint": format!("U+{:04X}", ch as u32),
        "char": ch.to_string(),
    })
}

fn parse_scripts_param(params: &Value) -> Result<Vec<&'static str>, Box<ApiError>> {
    let Some(arr) = params.get("scripts").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(raw) = item.as_str() else {
            return Err(bad_param(
                &format!("/scripts/{idx}"),
                "expected a script name string",
            ));
        };
        let Some(canonical) = canonical_script_name(raw) else {
            return Err(bad_param(
                &format!("/scripts/{idx}"),
                &format!("unknown script \"{raw}\""),
            ));
        };
        if !out.contains(&canonical) {
            out.push(canonical);
        }
    }
    Ok(out)
}

fn distinct_check_chars(text: Option<&str>, scripts: &[&'static str]) -> Vec<char> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |ch: char| {
        if ch != '\0'
            && ch != BYTE_ORDER_MARK
            && !matches!(ch, '\r' | '\n' | '\t')
            && seen.insert(ch)
        {
            out.push(ch);
        }
    };
    if let Some(t) = text {
        for ch in t.chars() {
            push(ch);
        }
    }
    for &script in scripts {
        if let Some(sample) = script_sample_chars(script) {
            for ch in sample.chars() {
                push(ch);
            }
        }
    }
    out
}

fn pick_best_face<'a>(
    entries: &'a [FontEntry],
    family: &str,
    want_bold: bool,
    want_italic: bool,
) -> Option<&'a FontEntry> {
    let norm = normalize_family(family);
    let target_weight = if want_bold { 700 } else { 400 };
    entries
        .iter()
        .filter(|e| entry_matches_family(e, &norm))
        .min_by_key(|e| {
            (
                e.tier,
                usize::from(e.italic != want_italic),
                (e.weight - target_weight).abs(),
                e.family.to_ascii_lowercase(),
                e.face_index,
            )
        })
}

pub(crate) fn op_fonts_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let doc = optional_document(host, caller, params)?;
    if host.fonts.is_none() && doc.is_none() && caller.project.is_empty() {
        return fail(
            errors::UNAVAILABLE,
            "No font service or Document is available.",
        );
    }
    let sources = parse_sources(params)?;
    let family_filter = params
        .get("family")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, MAX_LIST_LIMIT))
        .unwrap_or(DEFAULT_LIST_LIMIT);

    let mut inv = build_inventory(
        host,
        caller,
        doc.map(|(id, session)| (Some(id), session.document())),
        sources.as_ref(),
    );

    if let Some(ref needle) = family_filter {
        inv.entries.retain(|e| {
            e.family.to_ascii_lowercase().contains(needle)
                || e.families
                    .iter()
                    .any(|f| f.to_ascii_lowercase().contains(needle))
                || e.postscript_name.to_ascii_lowercase().contains(needle)
        });
    }

    inv.entries.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| {
                a.family
                    .to_ascii_lowercase()
                    .cmp(&b.family.to_ascii_lowercase())
            })
            .then_with(|| a.weight.cmp(&b.weight))
            .then_with(|| a.italic.cmp(&b.italic))
            .then_with(|| a.style.cmp(&b.style))
            .then_with(|| a.display_file.cmp(&b.display_file))
    });

    let total = inv.entries.len();
    let truncated = offset.saturating_add(limit) < total;
    let mut cache = HashMap::new();
    let faces: Vec<Value> = inv
        .entries
        .iter()
        .skip(offset)
        .take(limit)
        .map(|entry| {
            let traits = entry_traits(entry, &mut cache);
            face_to_json(entry, &traits)
        })
        .collect();

    Ok(json!({
        "total": total,
        "truncated": truncated,
        "projectFolders": inv.project_folders,
        "faces": faces,
    }))
}

#[derive(Default)]
struct VariantUsage {
    styles: BTreeSet<String>,
    line_ids: BTreeSet<u64>,
}

#[derive(Default)]
struct FamilyUsage {
    display_name: String,
    styles: BTreeSet<String>,
    line_ids: BTreeSet<u64>,
    variants: BTreeMap<(i32, bool), VariantUsage>,
    chars: BTreeMap<char, (BTreeSet<u64>, usize)>,
}

struct DocumentFontScan {
    styles_count: usize,
    families: BTreeMap<String, FamilyUsage>,
}

enum FontSpan<'a> {
    Plain(&'a str),
    Font(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Reset(&'a str),
}

fn parse_font_spans(text: &str) -> Vec<FontSpan<'_>> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut drawing = false;

    while pos < len {
        if bytes[pos] == b'{' {
            let block_start = pos + 1;
            let block_end = text[block_start..]
                .find('}')
                .map_or(len, |off| block_start + off);
            let block = &text[block_start..block_end];
            for raw_tag in block.split('\\').skip(1) {
                let tag = raw_tag.trim_end_matches(')');
                if let Some(rest) = tag.strip_prefix("fn") {
                    out.push(FontSpan::Font(rest));
                } else if let Some(rest) = tag.strip_prefix('b')
                    && (rest.is_empty()
                        || rest.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-')))
                {
                    out.push(FontSpan::Bold(rest));
                } else if let Some(rest) = tag.strip_prefix('i')
                    && (rest.is_empty()
                        || rest.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-')))
                {
                    out.push(FontSpan::Italic(rest));
                } else if let Some(rest) = tag.strip_prefix('p')
                    && (rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit()))
                {
                    drawing = !rest.trim().is_empty() && legacy_atoi(rest) != 0;
                } else if tag == "r"
                    || (tag.starts_with('r') && !tag.starts_with("rnd") && !tag.starts_with("rot"))
                {
                    drawing = false;
                    out.push(FontSpan::Reset(&tag[1..]));
                }
            }
            pos = if block_end < len { block_end + 1 } else { len };
        } else {
            let next_brace = text[pos..].find('{').map_or(len, |off| pos + off);
            if !drawing && next_brace > pos {
                out.push(FontSpan::Plain(&text[pos..next_brace]));
            }
            pos = next_brace;
        }
    }
    out
}

fn scan_document_fonts(doc: &SubtitleDocument) -> DocumentFontScan {
    let decoded = decode_styles(doc);
    let styles_count = decoded.len();
    let mut style_map: HashMap<String, (String, i32, bool)> = HashMap::new();
    let mut families: BTreeMap<String, FamilyUsage> = BTreeMap::new();

    let mut register_style = |style_name: &str, fontname: &str, weight: i32, italic: bool| {
        let trimmed = fontname.trim();
        if trimmed.is_empty() {
            return;
        }
        let norm = normalize_family(trimmed);
        let usage = families.entry(norm).or_insert_with(|| FamilyUsage {
            display_name: trimmed.trim_start_matches('@').to_owned(),
            ..FamilyUsage::default()
        });
        usage.styles.insert(style_name.to_owned());
        usage
            .variants
            .entry((weight, italic))
            .or_default()
            .styles
            .insert(style_name.to_owned());
    };

    for style in &decoded {
        let name = String::from_utf8_lossy(&style.name).trim().to_owned();
        let fontname = String::from_utf8_lossy(&style.fontname).trim().to_owned();
        let weight = if style.bold { 700 } else { 400 };
        let italic = style.italic;
        register_style(&name, &fontname, weight, italic);
        style_map.insert(name, (fontname, weight, italic));
    }

    for line in doc.lines() {
        if line.comment {
            continue;
        }
        let raw = if line.translation().is_empty() {
            &line.text
        } else {
            line.translation()
        };
        let text = String::from_utf8_lossy(raw);
        let style_name = String::from_utf8_lossy(&line.style).trim().to_owned();
        let (base_font, base_weight, base_italic) = style_map
            .get(&style_name)
            .cloned()
            .unwrap_or_else(|| (String::new(), 400, false));
        let mut current_font = base_font.clone();
        let mut current_weight = base_weight;
        let mut current_italic = base_italic;

        for span in parse_font_spans(&text) {
            match span {
                FontSpan::Font(val) => {
                    let trimmed = val.trim();
                    current_font = if trimmed.is_empty() {
                        base_font.clone()
                    } else {
                        trimmed.to_owned()
                    };
                }
                FontSpan::Bold(val) => {
                    let trimmed = val.trim();
                    current_weight = if trimmed.is_empty() {
                        base_weight
                    } else {
                        match legacy_atoi(trimmed) {
                            0 => 400,
                            1 => 700,
                            n if n >= 100 => n,
                            _ => 400,
                        }
                    };
                }
                FontSpan::Italic(val) => {
                    let trimmed = val.trim();
                    current_italic = if trimmed.is_empty() {
                        base_italic
                    } else {
                        legacy_atoi(trimmed) != 0
                    };
                }
                FontSpan::Reset(target_style) => {
                    let trimmed = target_style.trim();
                    let (font, weight, italic) = if trimmed.is_empty() {
                        (base_font.clone(), base_weight, base_italic)
                    } else {
                        style_map
                            .get(trimmed)
                            .cloned()
                            .unwrap_or_else(|| (base_font.clone(), base_weight, base_italic))
                    };
                    current_font = font;
                    current_weight = weight;
                    current_italic = italic;
                }
                FontSpan::Plain(plain) => {
                    if current_font.is_empty() {
                        continue;
                    }
                    let cleaned = plain
                        .replace("\\N", "")
                        .replace("\\n", "")
                        .replace("\\h", " ");
                    let norm = normalize_family(&current_font);
                    let usage = families.entry(norm).or_insert_with(|| FamilyUsage {
                        display_name: current_font.trim_start_matches('@').to_owned(),
                        ..FamilyUsage::default()
                    });
                    usage.line_ids.insert(line.id.0);
                    usage
                        .variants
                        .entry((current_weight, current_italic))
                        .or_default()
                        .line_ids
                        .insert(line.id.0);
                    for ch in cleaned.chars() {
                        if ch == BYTE_ORDER_MARK || (ch as u32) < 0x20 {
                            continue;
                        }
                        let entry = usage.chars.entry(ch).or_default();
                        entry.0.insert(line.id.0);
                        entry.1 += 1;
                    }
                }
            }
        }
    }

    DocumentFontScan {
        styles_count,
        families,
    }
}

fn face_covers_weight(face: &FontEntry, traits: &FaceTraits, weight: i32) -> bool {
    if let Some(wght) = traits.variable_axes.iter().find(|a| a.tag == "wght")
        && wght.min <= weight as f32
        && wght.max >= weight as f32
    {
        return true;
    }
    if weight >= 700 {
        face.weight >= 700
    } else {
        face.weight < 700
    }
}

fn face_covers_italic(face: &FontEntry, traits: &FaceTraits, italic: bool) -> bool {
    if let Some(ital) = traits.variable_axes.iter().find(|a| a.tag == "ital") {
        if italic && ital.max >= 1.0 {
            return true;
        }
        if !italic && ital.min <= 0.0 {
            return true;
        }
    }
    if italic
        && traits
            .variable_axes
            .iter()
            .any(|a| a.tag == "slnt" && (a.min < 0.0 || a.max > 0.0))
    {
        return true;
    }
    face.italic == italic
}

fn check_faux_style(faces: &[(&FontEntry, FaceTraits)], weight: i32, italic: bool) -> (bool, bool) {
    let want_bold = weight >= 700;
    let has_exact = faces
        .iter()
        .any(|(f, t)| face_covers_weight(f, t, weight) && face_covers_italic(f, t, italic));
    if has_exact {
        return (false, false);
    }

    match (want_bold, italic) {
        (true, true) => {
            let has_bold_only = faces
                .iter()
                .any(|(f, t)| face_covers_weight(f, t, weight) && face_covers_italic(f, t, false));
            let has_italic_only = faces
                .iter()
                .any(|(f, t)| face_covers_weight(f, t, 400) && face_covers_italic(f, t, true));
            if has_bold_only {
                (false, true)
            } else if has_italic_only {
                (true, false)
            } else {
                (true, true)
            }
        }
        (true, false) => (true, false),
        (false, true) => (false, true),
        (false, false) => (false, false),
    }
}

fn attachment_is_used(rec: &AttachedFontRecord, used_families: &HashSet<String>) -> bool {
    if rec
        .families
        .iter()
        .any(|f| used_families.contains(&normalize_family(f)))
    {
        return true;
    }
    rec.families.is_empty() && used_families.contains(&file_stem_lower(&rec.name))
}

struct InstalledFamily<'a> {
    display_name: String,
    best_tier: FontTier,
    sources: Vec<&'static str>,
    preferred: &'a FontEntry,
}

fn build_installed_families(entries: &[FontEntry]) -> BTreeMap<String, InstalledFamily<'_>> {
    let mut by_norm: BTreeMap<String, Vec<&FontEntry>> = BTreeMap::new();
    for entry in entries {
        by_norm
            .entry(normalize_family(&entry.family))
            .or_default()
            .push(entry);
    }
    let mut out = BTreeMap::new();
    for (norm, faces) in by_norm {
        let preferred = *faces
            .iter()
            .min_by_key(|e| {
                (
                    e.tier,
                    usize::from(e.italic),
                    (e.weight - 400).abs(),
                    e.face_index,
                )
            })
            .expect("non-empty family group");
        let mut sources: Vec<&'static str> = faces.iter().map(|e| e.tier.as_str()).collect();
        sources.sort_unstable();
        sources.dedup();
        out.insert(
            norm,
            InstalledFamily {
                display_name: preferred.family.clone(),
                best_tier: preferred.tier,
                sources,
                preferred,
            },
        );
    }
    out
}

fn system_faces_cover_supported(
    faces: &[SystemFace],
    service: &dyn FontServicePort,
    env: &FontServiceEnvironment,
) -> bool {
    let probe = &faces[..faces.len().min(3)];
    !probe.is_empty()
        && service
            .faces_cover(probe, env, &[])
            .into_iter()
            .any(|ok| ok)
}

fn probe_entry_coverage_transient(
    entry: &FontEntry,
    chars: &[char],
    cache: &HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> Option<CoverageCheck> {
    if let Some(ref bytes) = entry.bytes {
        return Some(check_chars_coverage(bytes, entry.face_index, chars));
    }
    let path = entry.source_path.as_ref()?;
    if let Some(cached) = cache.get(path) {
        return cached
            .as_ref()
            .map(|bytes| check_chars_coverage(bytes, entry.face_index, chars));
    }
    let raw = read_font_file(path)?;
    Some(check_chars_coverage(&raw, entry.face_index, chars))
}

fn entry_category_without_disk(
    entry: &FontEntry,
    cache: &HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> FontCategory {
    if let Some(ref bytes) = entry.bytes {
        return inspect_face_traits(bytes, entry.face_index, &entry.family).category;
    }
    if let Some(ref path) = entry.source_path
        && let Some(Some(bytes)) = cache.get(path)
    {
        return inspect_face_traits(bytes, entry.face_index, &entry.family).category;
    }
    infer_traits_from_name(&entry.family).1
}

fn suggest_for_missing_family(
    requested: &str,
    usage_chars: &[char],
    installed: &BTreeMap<String, InstalledFamily<'_>>,
    available_names: &[String],
    service: Option<&dyn FontServicePort>,
    env: &FontServiceEnvironment,
    cache: &HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> Vec<Value> {
    let raw_suggestions = suggest_installed_equivalents(requested, available_names, 12);
    if raw_suggestions.is_empty() {
        return Vec::new();
    }

    let non_latin_chars: Vec<char> = usage_chars
        .iter()
        .copied()
        .filter(|&ch| detect_char_script(ch).is_some_and(|s| s != "latin" && s != "latin_extended"))
        .collect();

    let candidates: Vec<(hikari_fonts::FontSuggestion, &InstalledFamily<'_>)> = raw_suggestions
        .into_iter()
        .filter_map(|sug| {
            let cand = installed.get(&normalize_family(&sug.family))?;
            Some((sug, cand))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }

    let mut sys_indices = Vec::new();
    let mut sys_faces = Vec::new();
    for (idx, (_, cand)) in candidates.iter().enumerate() {
        if cand.preferred.bytes.is_none()
            && let Some(ref sf) = cand.preferred.system_face
        {
            sys_indices.push(idx);
            sys_faces.push(sf.clone());
        }
    }

    let mut sys_non_latin_ok: HashMap<usize, bool> = HashMap::new();
    let mut sys_all_ok: HashMap<usize, bool> = HashMap::new();
    let use_service_cover = if !usage_chars.is_empty()
        && let Some(svc) = service
        && !sys_faces.is_empty()
        && system_faces_cover_supported(&sys_faces, svc, env)
    {
        if !non_latin_chars.is_empty() {
            let nl_cov = svc.faces_cover(&sys_faces, env, &non_latin_chars);
            for (&idx, ok) in sys_indices.iter().zip(nl_cov) {
                sys_non_latin_ok.insert(idx, ok);
            }
        }
        let all_cov = svc.faces_cover(&sys_faces, env, usage_chars);
        for (&idx, ok) in sys_indices.iter().zip(all_cov) {
            sys_all_ok.insert(idx, ok);
        }
        true
    } else {
        false
    };

    let mut ranked = Vec::new();
    for (idx, (sug, cand)) in candidates.into_iter().enumerate() {
        let covers_used_text = if usage_chars.is_empty() {
            true
        } else if use_service_cover && let Some(&all_ok) = sys_all_ok.get(&idx) {
            if !non_latin_chars.is_empty() && !sys_non_latin_ok.get(&idx).copied().unwrap_or(false)
            {
                continue;
            }
            all_ok
        } else if let Some(check) =
            probe_entry_coverage_transient(cand.preferred, usage_chars, cache)
        {
            if !non_latin_chars.is_empty() {
                let covered_set: HashSet<char> = check.covered.iter().copied().collect();
                if !non_latin_chars.iter().any(|ch| covered_set.contains(ch)) {
                    continue;
                }
            }
            check.covers_all()
        } else {
            true
        };
        ranked.push((covers_used_text, sug.score, cand.best_tier, sug, cand));
    }

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| {
                a.3.family
                    .to_ascii_lowercase()
                    .cmp(&b.3.family.to_ascii_lowercase())
            })
    });

    ranked
        .into_iter()
        .take(MAX_FONT_SUGGESTIONS)
        .map(|(covers_used_text, _, _, sug, cand)| {
            json!({
                "family": cand.display_name,
                "sources": cand.sources,
                "matchKind": sug.match_kind.as_str(),
                "coversUsedText": covers_used_text,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn suggest_for_script_mismatch(
    mismatched_norm: &str,
    mismatched_category: FontCategory,
    missing_script_chars: &[char],
    all_used_chars: &[char],
    installed: &BTreeMap<String, InstalledFamily<'_>>,
    service: Option<&dyn FontServicePort>,
    env: &FontServiceEnvironment,
    cache: &HashMap<PathBuf, Option<Arc<[u8]>>>,
) -> Vec<String> {
    if missing_script_chars.is_empty() {
        return Vec::new();
    }

    let mut ranked: Vec<(bool, bool, FontTier, String)> = Vec::new();
    let mut sys_cands: Vec<&InstalledFamily<'_>> = Vec::new();
    let mut sys_faces: Vec<SystemFace> = Vec::new();
    let mut fallback_cands: Vec<&InstalledFamily<'_>> = Vec::new();

    for (norm, cand) in installed {
        if norm == mismatched_norm {
            continue;
        }
        if let Some(ref bytes) = cand.preferred.bytes {
            if !check_chars_coverage(bytes, cand.preferred.face_index, missing_script_chars)
                .covers_all()
            {
                continue;
            }
            let covers_all_used =
                check_chars_coverage(bytes, cand.preferred.face_index, all_used_chars).covers_all();
            let category_match = mismatched_category != FontCategory::Unknown
                && entry_category_without_disk(cand.preferred, cache) == mismatched_category;
            ranked.push((
                covers_all_used,
                category_match,
                cand.best_tier,
                cand.display_name.clone(),
            ));
        } else if let Some(ref sf) = cand.preferred.system_face {
            sys_cands.push(cand);
            sys_faces.push(sf.clone());
        } else {
            fallback_cands.push(cand);
        }
    }

    if !sys_cands.is_empty() {
        let mut handled_by_service = false;
        if let Some(svc) = service {
            let probe_cover = svc.faces_cover(&sys_faces, env, missing_script_chars);
            let matched: Vec<(&InstalledFamily<'_>, SystemFace)> = sys_cands
                .iter()
                .zip(sys_faces.iter())
                .zip(probe_cover)
                .filter(|&(_, ok)| ok)
                .map(|((&cand, sf), _)| (cand, sf.clone()))
                .collect();
            if !matched.is_empty() {
                handled_by_service = true;
                let matched_faces: Vec<SystemFace> =
                    matched.iter().map(|(_, sf)| sf.clone()).collect();
                let all_used_cover = svc.faces_cover(&matched_faces, env, all_used_chars);
                for ((cand, _), covers_all_used) in matched.into_iter().zip(all_used_cover) {
                    let category_match = mismatched_category != FontCategory::Unknown
                        && entry_category_without_disk(cand.preferred, cache)
                            == mismatched_category;
                    ranked.push((
                        covers_all_used,
                        category_match,
                        cand.best_tier,
                        cand.display_name.clone(),
                    ));
                }
            } else if system_faces_cover_supported(&sys_faces, svc, env) {
                handled_by_service = true;
            }
        }
        if !handled_by_service {
            fallback_cands.extend(sys_cands);
        }
    }

    for cand in fallback_cands {
        let Some(check) =
            probe_entry_coverage_transient(cand.preferred, missing_script_chars, cache)
        else {
            continue;
        };
        if !check.covers_all() {
            continue;
        }
        let covers_all_used = probe_entry_coverage_transient(cand.preferred, all_used_chars, cache)
            .is_some_and(|c| c.covers_all());
        let category_match = mismatched_category != FontCategory::Unknown
            && entry_category_without_disk(cand.preferred, cache) == mismatched_category;
        ranked.push((
            covers_all_used,
            category_match,
            cand.best_tier,
            cand.display_name.clone(),
        ));
    }

    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.to_ascii_lowercase().cmp(&b.3.to_ascii_lowercase()))
    });
    ranked
        .into_iter()
        .take(MAX_FONT_SUGGESTIONS)
        .map(|(_, _, _, name)| name)
        .collect()
}

pub(crate) fn op_fonts_audit(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let has_doc = params.get("document").is_some();
    let path_param = params.get("path").and_then(Value::as_str);
    let folder_param = params.get("folder").and_then(Value::as_str);
    if has_doc && path_param.is_some() {
        return fail_with(
            errors::INVALID_PARAMS,
            "Provide either document or path, not both.",
            json!({ "pointer": "" }),
        );
    }
    if folder_param.is_some() && path_param.is_none() {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /folder: folder is only used with path.",
            json!({ "pointer": "/folder" }),
        );
    }
    let owned_doc: Option<SubtitleDocument>;
    let (doc_id, revision, display_path, document): (
        Option<DocumentId>,
        u64,
        Option<String>,
        &SubtitleDocument,
    ) = if let Some(raw_path) = path_param {
        let (loaded, file) =
            load_confined_subtitle_document(api, host, caller, raw_path, folder_param, "/path")?;
        owned_doc = Some(loaded);
        (
            None,
            0,
            Some(file.display_path),
            owned_doc.as_ref().expect("just set"),
        )
    } else {
        let (id, session) = target(host, caller, params)?;
        (Some(id), session.revision(), None, session.document())
    };
    let include_unused_styles = params
        .get("includeUnusedStyles")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let max_missing_glyphs = params
        .get("maxMissingGlyphs")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, 1000))
        .unwrap_or(DEFAULT_MAX_MISSING_GLYPHS);

    let inv = build_inventory(host, caller, Some((doc_id, document)), None);
    let installed_families = build_installed_families(&inv.entries);
    let available_family_names: Vec<String> = installed_families
        .values()
        .map(|f| f.display_name.clone())
        .collect();
    let service = host.fonts.and_then(FontHost::service);
    let scan = scan_document_fonts(document);
    let mut cache = HashMap::new();

    let mut used_fonts = Vec::new();
    let mut missing_families = Vec::new();
    let mut missing_glyphs = Vec::new();
    let mut missing_glyphs_count = 0usize;
    let mut script_mismatches = Vec::new();
    let mut faux_styles = Vec::new();
    let mut used_family_norms = HashSet::new();

    for (norm, usage) in &scan.families {
        if !include_unused_styles && usage.line_ids.is_empty() {
            continue;
        }
        used_family_norms.insert(norm.clone());
        let matching_faces: Vec<&FontEntry> = inv
            .entries
            .iter()
            .filter(|e| entry_matches_family(e, norm))
            .collect();
        let available = !matching_faces.is_empty();
        let styles: Vec<String> = usage.styles.iter().cloned().collect();
        let line_ids: Vec<u64> = usage.line_ids.iter().copied().collect();

        let mut sources: Vec<&str> = matching_faces.iter().map(|e| e.tier.as_str()).collect();
        sources.sort_unstable();
        sources.dedup();

        let matching_with_traits: Vec<(&FontEntry, FaceTraits)> = matching_faces
            .iter()
            .map(|&entry| (entry, entry_traits(entry, &mut cache)))
            .collect();

        let mut variants_json = Vec::new();
        for (&(weight, italic), vusage) in &usage.variants {
            if !include_unused_styles && vusage.line_ids.is_empty() {
                continue;
            }
            let (faux_bold, faux_italic) = if available {
                check_faux_style(&matching_with_traits, weight, italic)
            } else {
                (false, false)
            };
            if faux_bold || faux_italic {
                faux_styles.push(json!({
                    "family": usage.display_name,
                    "requestedWeight": weight,
                    "requestedItalic": italic,
                    "fauxBold": faux_bold,
                    "fauxItalic": faux_italic,
                    "styles": vusage.styles.iter().cloned().collect::<Vec<_>>(),
                    "lineIds": vusage.line_ids.iter().copied().collect::<Vec<_>>(),
                }));
            }
            variants_json.push(json!({
                "bold": weight,
                "italic": italic,
                "lineCount": vusage.line_ids.len(),
                "fauxBold": faux_bold,
                "fauxItalic": faux_italic,
            }));
        }

        let used_non_ws_chars: Vec<char> = usage
            .chars
            .keys()
            .copied()
            .filter(|c| !c.is_whitespace())
            .collect();

        if !available {
            let suggestions = suggest_for_missing_family(
                &usage.display_name,
                &used_non_ws_chars,
                &installed_families,
                &available_family_names,
                service,
                &inv.service_env,
                &cache,
            );
            let mut entry = json!({
                "family": usage.display_name,
                "styles": styles,
                "lineIds": line_ids,
                "lineCount": usage.line_ids.len(),
            });
            if !suggestions.is_empty()
                && let Some(obj) = entry.as_object_mut()
            {
                obj.insert("suggestions".to_owned(), Value::Array(suggestions));
            }
            missing_families.push(entry);
        } else {
            let preferred = pick_best_face(&inv.entries, &usage.display_name, false, false);
            let preferred_category = preferred
                .map(|face| entry_traits(face, &mut cache).category)
                .unwrap_or(FontCategory::Unknown);
            #[derive(Default)]
            struct ScriptStats {
                total_chars: usize,
                missing_chars: Vec<char>,
                missing_line_ids: BTreeSet<u64>,
            }
            let mut script_stats: BTreeMap<&'static str, ScriptStats> = BTreeMap::new();

            for (&ch, (char_lines, count)) in &usage.chars {
                let covered = preferred.is_some_and(|face| {
                    entry_has_glyph(face, ch, service, &inv.service_env, &mut cache)
                }) || matching_faces
                    .iter()
                    .any(|face| entry_has_glyph(face, ch, service, &inv.service_env, &mut cache));
                if !covered {
                    missing_glyphs_count += 1;
                    if missing_glyphs.len() < max_missing_glyphs {
                        missing_glyphs.push(json!({
                            "family": usage.display_name,
                            "codepoint": format!("U+{:04X}", ch as u32),
                            "char": ch.to_string(),
                            "lineIds": char_lines.iter().copied().collect::<Vec<_>>(),
                            "count": count,
                        }));
                    }
                }
                if let Some(script) = detect_char_script(ch) {
                    let st = script_stats.entry(script).or_default();
                    st.total_chars += 1;
                    if !covered {
                        st.missing_chars.push(ch);
                        st.missing_line_ids.extend(char_lines.iter().copied());
                    }
                }
            }

            for (script, st) in script_stats {
                if st.missing_chars.is_empty() {
                    continue;
                }
                let suggested_families = suggest_for_script_mismatch(
                    norm,
                    preferred_category,
                    &st.missing_chars,
                    &used_non_ws_chars,
                    &installed_families,
                    service,
                    &inv.service_env,
                    &cache,
                );
                let sample_missing: Vec<String> = st
                    .missing_chars
                    .iter()
                    .take(MAX_SAMPLE_MISSING_CHARS)
                    .map(char::to_string)
                    .collect();
                script_mismatches.push(json!({
                    "family": usage.display_name,
                    "script": script,
                    "styles": styles,
                    "lineIds": st.missing_line_ids.iter().copied().collect::<Vec<_>>(),
                    "missingCount": st.missing_chars.len(),
                    "totalScriptChars": st.total_chars,
                    "sampleMissingChars": sample_missing,
                    "suggestedFamilies": suggested_families,
                }));
            }
        }

        used_fonts.push(json!({
            "family": usage.display_name,
            "styles": styles,
            "lineCount": usage.line_ids.len(),
            "available": available,
            "sources": sources,
            "variants": variants_json,
        }));
    }

    let mut attached_fonts = Vec::new();
    let mut unused_attachments = Vec::new();
    for rec in &inv.attached_records {
        let used = attachment_is_used(rec, &used_family_norms);
        attached_fonts.push(json!({
            "name": rec.name,
            "families": rec.families,
            "size": rec.size,
            "used": used,
        }));
        if !used {
            unused_attachments.push(json!({
                "name": rec.name,
                "families": rec.families,
                "size": rec.size,
            }));
        }
    }

    let ok = missing_families.is_empty()
        && missing_glyphs.is_empty()
        && script_mismatches.is_empty()
        && faux_styles.is_empty();
    let mut result = json!({
        "document": doc_id.map(|id| Value::from(id.0)).unwrap_or(Value::Null),
        "revision": revision,
        "ok": ok,
        "summary": {
            "stylesCount": scan.styles_count,
            "usedFamiliesCount": used_fonts.len(),
            "missingFamiliesCount": missing_families.len(),
            "missingGlyphsCount": missing_glyphs_count,
            "fauxStylesCount": faux_styles.len(),
            "attachedFontsCount": attached_fonts.len(),
            "unusedAttachmentsCount": unused_attachments.len(),
        },
        "usedFonts": used_fonts,
        "missingFamilies": missing_families,
        "missingGlyphs": missing_glyphs,
        "fauxStyles": faux_styles,
        "attachedFonts": attached_fonts,
        "unusedAttachments": unused_attachments,
    });
    if let Some(path) = display_path
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert("path".to_owned(), Value::String(path));
    }
    if !script_mismatches.is_empty()
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert(
            "scriptMismatches".to_owned(),
            Value::Array(script_mismatches),
        );
    }
    Ok(result)
}

pub(crate) fn op_fonts_check_coverage(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let doc = optional_document(host, caller, params)?;
    if host.fonts.is_none() && doc.is_none() && caller.project.is_empty() {
        return fail(
            errors::UNAVAILABLE,
            "No font service or Document is available.",
        );
    }
    let families: Vec<String> = params
        .get("families")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if families.is_empty() {
        return Err(bad_param("/families", "provide at least one font family"));
    }
    let text = params.get("text").and_then(Value::as_str);
    let scripts = parse_scripts_param(params)?;
    let chars = distinct_check_chars(text, &scripts);
    if chars.is_empty() {
        return Err(bad_param(
            "",
            "provide non-empty text or at least one script to check",
        ));
    }
    let want_bold = params.get("bold").and_then(Value::as_bool).unwrap_or(false);
    let want_italic = params
        .get("italic")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let inv = build_inventory(
        host,
        caller,
        doc.map(|(id, session)| (Some(id), session.document())),
        None,
    );
    let service = host.fonts.and_then(FontHost::service);
    let mut cache = HashMap::new();
    let mut results = Vec::with_capacity(families.len());

    for family in families {
        let Some(face) = pick_best_face(&inv.entries, &family, want_bold, want_italic) else {
            results.push(json!({
                "family": family,
                "available": false,
                "coversAll": false,
                "coverageRatio": 0.0,
                "coveredCount": 0,
                "missingCount": chars.len(),
                "coveredCodepoints": [],
                "missingCodepoints": chars.iter().copied().map(codepoint_json).collect::<Vec<_>>(),
                "scriptsCovered": [],
                "scriptsMissing": scripts,
            }));
            continue;
        };
        let check = entry_covers_chars(face, &chars, service, &inv.service_env, &mut cache);
        let covered_set: HashSet<char> = check.covered.iter().copied().collect();
        let mut scripts_covered = Vec::new();
        let mut scripts_missing = Vec::new();
        for &script in &scripts {
            let sample = script_sample_chars(script).unwrap_or_default();
            if sample.chars().all(|ch| covered_set.contains(&ch)) {
                scripts_covered.push(script);
            } else {
                scripts_missing.push(script);
            }
        }
        results.push(json!({
            "family": family,
            "available": true,
            "source": face.tier.as_str(),
            "coversAll": check.covers_all(),
            "coverageRatio": check.ratio(),
            "coveredCount": check.covered.len(),
            "missingCount": check.missing.len(),
            "coveredCodepoints": check.covered.iter().copied().map(codepoint_json).collect::<Vec<_>>(),
            "missingCodepoints": check.missing.iter().copied().map(codepoint_json).collect::<Vec<_>>(),
            "scriptsCovered": scripts_covered,
            "scriptsMissing": scripts_missing,
        }));
    }

    Ok(json!({
        "checkedCount": chars.len(),
        "results": results,
    }))
}

fn query_score(entry: &FontEntry, query_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let family_lower = entry.family.to_ascii_lowercase();
    if family_lower == query_lower
        || entry
            .families
            .iter()
            .any(|f| f.to_ascii_lowercase() == query_lower)
    {
        return Some(1000);
    }
    if family_lower.starts_with(query_lower)
        || entry
            .families
            .iter()
            .any(|f| f.to_ascii_lowercase().starts_with(query_lower))
    {
        return Some(700);
    }
    if family_lower
        .split_whitespace()
        .any(|word| word.starts_with(query_lower))
    {
        return Some(500);
    }
    if family_lower.contains(query_lower)
        || entry
            .families
            .iter()
            .any(|f| f.to_ascii_lowercase().contains(query_lower))
    {
        return Some(300);
    }
    if entry.style.to_ascii_lowercase().contains(query_lower)
        || entry
            .postscript_name
            .to_ascii_lowercase()
            .contains(query_lower)
    {
        return Some(150);
    }
    None
}

pub(crate) fn op_fonts_search(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let doc = optional_document(host, caller, params)?;
    if host.fonts.is_none() && doc.is_none() && caller.project.is_empty() {
        return fail(
            errors::UNAVAILABLE,
            "No font service or Document is available.",
        );
    }
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let text = params.get("text").and_then(Value::as_str);
    let scripts = parse_scripts_param(params)?;
    let sources = parse_sources(params)?;
    let min_weight = params
        .get("minWeight")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let max_weight = params
        .get("maxWeight")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let want_italic = params.get("italic").and_then(Value::as_bool);
    let want_monospace = params.get("monospace").and_then(Value::as_bool);
    let want_category = match params.get("category").and_then(Value::as_str) {
        Some(raw) => Some(FontCategory::parse(raw).ok_or_else(|| {
            bad_param(
                "/category",
                "expected one of serif, sans, monospace, display, script",
            )
        })?),
        None => None,
    };
    let require_full = params
        .get("requireFullCoverage")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, MAX_SEARCH_LIMIT))
        .unwrap_or(DEFAULT_SEARCH_LIMIT);

    let check_chars = distinct_check_chars(text, &scripts);
    let inv = build_inventory(
        host,
        caller,
        doc.map(|(id, session)| (Some(id), session.document())),
        sources.as_ref(),
    );
    let service = host.fonts.and_then(FontHost::service);
    let mut cache = HashMap::new();

    struct Ranked {
        score: i64,
        tier: FontTier,
        family_lower: String,
        weight: i32,
        italic: bool,
        value: Value,
    }

    let mut ranked = Vec::new();
    for entry in &inv.entries {
        let Some(q_score) = query_score(entry, &query) else {
            continue;
        };
        if let Some(min_w) = min_weight
            && entry.weight < min_w
        {
            continue;
        }
        if let Some(max_w) = max_weight
            && entry.weight > max_w
        {
            continue;
        }
        if let Some(it) = want_italic
            && entry.italic != it
        {
            continue;
        }
        let traits = entry_traits(entry, &mut cache);
        if let Some(mono) = want_monospace
            && traits.monospace != mono
        {
            continue;
        }
        if let Some(cat) = want_category
            && traits.category != cat
        {
            continue;
        }

        let (coverage_ratio, missing_count) = if check_chars.is_empty() {
            (1.0, 0usize)
        } else {
            let check =
                entry_covers_chars(entry, &check_chars, service, &inv.service_env, &mut cache);
            if require_full && !check.covers_all() {
                continue;
            }
            (check.ratio(), check.missing.len())
        };

        let tier_bonus = match entry.tier {
            FontTier::Attached => 120,
            FontTier::Project => 80,
            FontTier::System => 0,
        };
        let coverage_bonus = (coverage_ratio * 500.0).round() as i64;
        let weight_penalty = (entry.weight - 400).abs() as i64 / 20;
        let total_score = i64::from(q_score) + coverage_bonus + tier_bonus - weight_penalty;

        let mut value = face_to_json(entry, &traits);
        if let Some(obj) = value.as_object_mut() {
            obj.insert("score".to_owned(), json!(total_score));
            obj.insert("coverageRatio".to_owned(), json!(coverage_ratio));
            obj.insert("missingCount".to_owned(), json!(missing_count));
        }

        ranked.push(Ranked {
            score: total_score,
            tier: entry.tier,
            family_lower: entry.family.to_ascii_lowercase(),
            weight: entry.weight,
            italic: entry.italic,
            value,
        });
    }

    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.tier.cmp(&b.tier))
            .then_with(|| a.family_lower.cmp(&b.family_lower))
            .then_with(|| a.weight.cmp(&b.weight))
            .then_with(|| a.italic.cmp(&b.italic))
    });

    let total = ranked.len();
    let truncated = total > limit;
    let matches: Vec<Value> = ranked.into_iter().take(limit).map(|r| r.value).collect();

    Ok(json!({
        "total": total,
        "truncated": truncated,
        "matches": matches,
    }))
}

fn reject_unsafe_relative(pointer: &str, raw: &str) -> Result<String, Box<ApiError>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(bad_param(pointer, "path must not be empty"));
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || (trimmed.len() >= 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':')
    {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("\"{trimmed}\" must be a relative path inside the workspace folder."),
            json!({ "path": trimmed, "reason": "outside_workspace" }),
        ));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.eq_ignore_ascii_case(".hikari")
            || segment.eq_ignore_ascii_case(".git")
        {
            return Err(err_with(
                errors::NOT_GRANTED,
                format!("\"{trimmed}\" contains a disallowed path segment."),
                json!({ "path": trimmed, "reason": "path_traversal" }),
            ));
        }
    }
    Ok(trimmed.to_owned())
}

fn resolve_confined_dir(
    host: &ApiHost<'_>,
    caller: &Caller,
    folder: &GrantedFolder,
    rel: &str,
) -> Result<(PathBuf, String), Box<ApiError>> {
    let clean_rel = reject_unsafe_relative("/directory", rel)?;
    let real = path_inside(Path::new(&folder.path), &clean_rel).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{clean_rel}\": {why}."),
            json!({ "path": clean_rel }),
        )
    })?;
    if let Some(kept) = KeptInFolder::new(host, caller, folder) {
        kept.check(&clean_rel, &real, true)?;
    }
    check_write_place(host, caller, &real.to_string_lossy(), &clean_rel)?;
    Ok((real, clean_rel))
}

fn default_collect_directory(
    host: &ApiHost<'_>,
    caller: &Caller,
    folder: &GrantedFolder,
) -> Result<(PathBuf, String), Box<ApiError>> {
    let root = Path::new(&folder.path);
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for configured in ProjectFile::open(root).font_folders() {
        let resolved = weakly_canonical(&configured).unwrap_or(configured);
        if let Ok(rel) = resolved.strip_prefix(&canon_root) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty()
                && let Ok(pair) = resolve_confined_dir(host, caller, folder, &rel_str)
            {
                return Ok(pair);
            }
        }
    }
    resolve_confined_dir(host, caller, folder, "fonts")
}

fn write_or_stage_font_file(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    path: &Path,
    rel_name: &str,
    bytes: &[u8],
) -> Result<bool, Box<ApiError>> {
    let path_str = path.to_string_lossy();
    check_write_place(host, caller, &path_str, rel_name)?;
    if caller.reviewed {
        let Some(review) = host.review.as_deref_mut() else {
            return Err(err(errors::READ_ONLY, "AI writes require a review host."));
        };
        let before = host
            .files
            .as_deref()
            .and_then(|files| files.read(&path_str, MAX_FONT_FILE_BYTES + 1));
        review.stage_file(StagedFile {
            caller_id: &caller.id,
            caller_label: &caller.label,
            path: &path_str,
            name: rel_name,
            before,
            after: bytes,
        });
        return Ok(true);
    }
    let Some(files) = host.files.as_deref_mut() else {
        return Err(err(errors::UNAVAILABLE, "Files are not available."));
    };
    if files.write(&path_str, bytes) {
        return Ok(false);
    }
    Err(err_with(
        errors::REFUSED,
        format!("\"{rel_name}\" could not be written."),
        json!({ "reason": "not_written" }),
    ))
}

fn validate_sfnt_bytes(name: &str, bytes: &[u8]) -> Result<Vec<String>, Box<ApiError>> {
    if bytes.is_empty() || bytes.len() > MAX_FONT_FILE_BYTES {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{name}\" is empty or exceeds the maximum font size."),
            json!({ "file": name, "reason": "invalid_font" }),
        ));
    }
    let att = FontAttachment {
        name: name.to_owned(),
        bytes: Arc::from(bytes),
    };
    let faces = try_external_faces(&att).map_err(|_| {
        err_with(
            errors::REFUSED,
            format!("\"{name}\" is not a valid SFNT or TTC font file."),
            json!({ "file": name, "reason": "invalid_font" }),
        )
    })?;
    if faces.is_empty() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{name}\" contains no readable font faces."),
            json!({ "file": name, "reason": "invalid_font" }),
        ));
    }
    let mut names = Vec::new();
    for face in faces {
        let primary = listed_family(&face).to_owned();
        if !primary.is_empty() && !names.contains(&primary) {
            names.push(primary);
        }
    }
    Ok(names)
}

fn resolve_workspace_font_file(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    folder_handle: &str,
    rel_path: &str,
) -> Result<(String, Vec<u8>, String), Box<ApiError>> {
    let clean_rel = reject_unsafe_relative("/files", rel_path)?;
    let folder = granted_folder(api, host, caller, folder_handle)?;
    let real = path_inside(Path::new(&folder.path), &clean_rel).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{clean_rel}\": {why}."),
            json!({ "path": clean_rel }),
        )
    })?;
    if real.is_dir() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" is a folder."),
            json!({ "path": clean_rel, "reason": "folder" }),
        ));
    }
    if !fs::metadata(&real).is_ok_and(|meta| meta.is_file()) {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" is not a regular file."),
            json!({ "path": clean_rel, "reason": "not_regular_file" }),
        ));
    }
    if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
        kept.check(&clean_rel, &real, false)?;
    }
    if !path_has_font_extension(&real) {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" does not have a supported font file extension."),
            json!({ "path": clean_rel, "reason": "not_a_font" }),
        ));
    }
    let bytes = read_font_file(&real).ok_or_else(|| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{clean_rel}\" could not be read as a font file."),
            json!({ "path": clean_rel }),
        )
    })?;
    let families = validate_sfnt_bytes(&clean_rel, &bytes)?;
    let raw_name = file_basename(&clean_rel);
    let safe_name = safe_attachment_name(&raw_name, true).ok_or_else(|| {
        err_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" does not have a safe file name."),
            json!({ "path": clean_rel }),
        )
    })?;
    let family = families
        .into_iter()
        .next()
        .unwrap_or_else(|| safe_name.clone());
    Ok((safe_name, bytes, family))
}

fn unique_output_name(base_name: &str, used_names: &mut HashSet<String>) -> String {
    if used_names.insert(base_name.to_ascii_lowercase()) {
        return base_name.to_owned();
    }
    let (stem, ext) = match base_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (base_name, None),
    };
    let mut counter = 2usize;
    loop {
        let candidate = match ext {
            Some(e) => format!("{stem}-{counter}.{e}"),
            None => format!("{stem}-{counter}"),
        };
        if used_names.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
        counter += 1;
    }
}

pub(crate) fn op_fonts_collect(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.fonts.is_none() {
        return fail(errors::UNAVAILABLE, "Fonts are not available on this host.");
    }
    let folder_handle = params
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or(PROJECT_FOLDER_HANDLE);
    let folder = granted_folder(api, host, caller, folder_handle)?;
    let overwrite = params
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !dry_run && !folder.writable {
        return fail_with(
            errors::NOT_GRANTED,
            format!("Folder \"{}\" was granted for reading only.", folder.handle),
            json!({ "folder": folder.handle }),
        );
    }

    let (target_dir, rel_dir) = match params.get("directory").and_then(Value::as_str) {
        Some(dir) => resolve_confined_dir(host, caller, &folder, dir)?,
        None => default_collect_directory(host, caller, &folder)?,
    };

    let explicit_families: Option<Vec<String>> =
        params.get("families").and_then(Value::as_array).map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        });

    struct PlannedWrite {
        family: String,
        safe_name: String,
        rel_path: String,
        dest_path: PathBuf,
        source: FontTier,
        sha256: String,
        bytes: Arc<[u8]>,
    }

    let mut missing_families = Vec::new();
    let mut warnings = Vec::new();
    let mut planned = Vec::new();
    {
        let doc = if explicit_families.is_some() {
            optional_document(host, caller, params)?
        } else {
            Some(target(host, caller, params)?)
        };

        let families_to_collect: Vec<String> = match explicit_families {
            Some(list) => list,
            None => {
                let (_, session) = doc.expect("target document required");
                scan_document_fonts(session.document())
                    .families
                    .into_values()
                    .map(|u| u.display_name)
                    .collect()
            }
        };

        let inv = build_inventory(
            host,
            caller,
            doc.map(|(id, session)| (Some(id), session.document())),
            None,
        );
        let kept = KeptInFolder::new(host, caller, &folder);
        let mut cache = HashMap::new();
        let mut seen_hashes = HashSet::new();
        let mut used_names = HashSet::new();

        for family in families_to_collect {
            let norm = normalize_family(&family);
            let matching: Vec<&FontEntry> = inv
                .entries
                .iter()
                .filter(|e| entry_matches_family(e, &norm))
                .collect();
            if matching.is_empty() {
                if !missing_families.contains(&family) {
                    missing_families.push(family);
                }
                continue;
            }
            let mut any_readable = false;
            for entry in matching {
                let Some(bytes) = load_entry_bytes(entry, &mut cache) else {
                    continue;
                };
                any_readable = true;
                let raw_name = if entry.display_file.is_empty() {
                    format!("{}.ttf", entry.family)
                } else {
                    file_basename(&entry.display_file)
                };
                let Some(base_safe_name) = safe_attachment_name(&raw_name, true) else {
                    warnings.push(format!(
                        "Skipped unsafe filename for family \"{}\".",
                        entry.family
                    ));
                    continue;
                };
                let hash = sha256_hex(&bytes);
                if !seen_hashes.insert(hash.clone()) {
                    continue;
                }
                let safe_name = unique_output_name(&base_safe_name, &mut used_names);
                let rel_path = format!("{rel_dir}/{safe_name}");
                let dest_path = path_inside(Path::new(&folder.path), &rel_path).map_err(|why| {
                    err_with(
                        errors::NOT_GRANTED,
                        format!("\"{rel_path}\": {why}."),
                        json!({ "path": rel_path }),
                    )
                })?;
                if let Some(ref kept) = kept {
                    kept.check(&rel_path, &dest_path, false)?;
                }
                planned.push(PlannedWrite {
                    family: entry.family.clone(),
                    safe_name,
                    rel_path,
                    dest_path,
                    source: entry.tier,
                    sha256: hash,
                    bytes,
                });
            }
            if !any_readable && !missing_families.contains(&family) {
                missing_families.push(family);
            }
        }
    }

    let _ = target_dir;
    let mut staged_any = false;
    let mut collected = Vec::new();
    for item in planned {
        let dest_str = item.dest_path.to_string_lossy();
        let exists = item.dest_path.exists()
            || host
                .review
                .as_deref()
                .and_then(|r| r.staged(&dest_str))
                .is_some();
        let status = if exists && !overwrite {
            "skipped_exists"
        } else if dry_run {
            "planned"
        } else {
            let staged = write_or_stage_font_file(
                host,
                caller,
                &item.dest_path,
                &item.rel_path,
                &item.bytes,
            )?;
            staged_any |= staged;
            if staged { "staged" } else { "written" }
        };
        collected.push(json!({
            "family": item.family,
            "file": item.safe_name,
            "relativePath": item.rel_path,
            "source": item.source.as_str(),
            "size": item.bytes.len(),
            "sha256": item.sha256,
            "status": status,
        }));
    }

    Ok(json!({
        "directory": rel_dir,
        "staged": staged_any,
        "dryRun": dry_run,
        "collected": collected,
        "missingFamilies": missing_families,
        "warnings": warnings,
    }))
}

fn format_attachment_warning(warning: &AttachmentWarning) -> String {
    match warning {
        AttachmentWarning::LargeFile { name, bytes } => {
            format!("\"{name}\" is large ({bytes} bytes).")
        }
        AttachmentWarning::RestrictedLicence { name } => {
            format!("\"{name}\" declares font embedding restrictions in OS/2 fsType.")
        }
        AttachmentWarning::LargeTotal { bytes } => {
            format!("Total embedded attachment size is large ({bytes} bytes).")
        }
    }
}

pub(crate) fn op_fonts_attach(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let families_param: Vec<String> = params
        .get("families")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let files_param: Vec<String> = params
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let remove_param: Vec<String> = params
        .get("remove")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let attach_used = params
        .get("attachUsed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let prune_unused = params
        .get("pruneUnused")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let replace_existing = params
        .get("replaceExisting")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let folder_handle = params
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or(PROJECT_FOLDER_HANDLE);
    let step_name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Update font attachments");

    if families_param.is_empty()
        && files_param.is_empty()
        && remove_param.is_empty()
        && !attach_used
        && !prune_unused
    {
        return Err(bad_param(
            "",
            "provide at least one of families, attachUsed, files, pruneUnused, or remove",
        ));
    }

    let (id, current_revision, doc_snapshot) = {
        let (id, session) = target(host, caller, params)?;
        if session.is_read_only() {
            return fail(
                errors::READ_ONLY,
                "The Document is read-only and cannot modify font attachments.",
            );
        }
        if session.is_protected() {
            return fail(
                errors::PROTECTED,
                "The comparison reference cannot be changed.",
            );
        }
        if session.parts().format != SubtitleFormat::Ass || !can_attach(session) {
            return fail_with(
                errors::REFUSED,
                "Only ASS/HSS documents support embedded font attachments.",
                json!({ "reason": "unsupported_format" }),
            );
        }
        let rev = session.revision();
        if let Some(expected) = params.get("revision").and_then(Value::as_u64)
            && expected != rev
        {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed since that revision; read it again.",
                json!({ "current": rev }),
            );
        }
        (id, rev, session.document().clone())
    };

    let mut to_attach: Vec<(String, String, &'static str, Vec<u8>)> = Vec::new();
    let mut seen_attach_keys: HashSet<(String, String)> = HashSet::new();

    for rel_path in &files_param {
        let (safe_name, bytes, family) =
            resolve_workspace_font_file(api, host, caller, folder_handle, rel_path)?;
        let hash = sha256_hex(&bytes);
        if seen_attach_keys.insert((safe_name.to_ascii_lowercase(), hash)) {
            to_attach.push((safe_name, family, "workspace", bytes));
        }
    }

    let inv = build_inventory(host, caller, Some((Some(id), &doc_snapshot)), None);
    let scan = scan_document_fonts(&doc_snapshot);
    let mut cache = HashMap::new();

    let mut wanted_families = families_param;
    if attach_used {
        for usage in scan.families.values() {
            if !wanted_families
                .iter()
                .any(|f| normalize_family(f) == normalize_family(&usage.display_name))
            {
                wanted_families.push(usage.display_name.clone());
            }
        }
    }

    let mut missing_families = Vec::new();
    for family in wanted_families {
        let norm = normalize_family(&family);
        let matching: Vec<&FontEntry> = inv
            .entries
            .iter()
            .filter(|e| e.tier != FontTier::Attached && entry_matches_family(e, &norm))
            .collect();
        let already_attached = inv
            .entries
            .iter()
            .any(|e| e.tier == FontTier::Attached && entry_matches_family(e, &norm));
        if matching.is_empty() {
            if !already_attached && !missing_families.contains(&family) {
                missing_families.push(family);
            }
            continue;
        }
        let mut any_readable = false;
        for entry in matching {
            let Some(bytes) = load_entry_bytes(entry, &mut cache) else {
                continue;
            };
            any_readable = true;
            let raw_name = if entry.display_file.is_empty() {
                format!("{}.ttf", entry.family)
            } else {
                file_basename(&entry.display_file)
            };
            let Some(safe_name) = safe_attachment_name(&raw_name, true) else {
                continue;
            };
            let hash = sha256_hex(&bytes);
            if seen_attach_keys.insert((safe_name.to_ascii_lowercase(), hash)) {
                to_attach.push((
                    safe_name,
                    entry.family.clone(),
                    entry.tier.as_str(),
                    bytes.to_vec(),
                ));
            }
        }
        if !any_readable && !already_attached && !missing_families.contains(&family) {
            missing_families.push(family);
        }
    }

    let used_family_norms: HashSet<String> = scan.families.keys().cloned().collect();
    let mut rows_to_remove: BTreeSet<usize> = BTreeSet::new();
    let mut removed_names: Vec<String> = Vec::new();

    if prune_unused {
        for rec in &inv.attached_records {
            if !attachment_is_used(rec, &used_family_norms) && rows_to_remove.insert(rec.row_index)
            {
                removed_names.push(rec.name.clone());
            }
        }
    }

    for target_name in &remove_param {
        for rec in &inv.attached_records {
            if rec.name == *target_name && rows_to_remove.insert(rec.row_index) {
                removed_names.push(rec.name.clone());
            }
        }
    }

    let surviving_names: HashSet<String> = inv
        .attached_records
        .iter()
        .filter(|rec| !rows_to_remove.contains(&rec.row_index))
        .map(|rec| rec.name.to_ascii_lowercase())
        .collect();

    let mut final_additions = Vec::new();
    let mut skipped = Vec::new();
    let mut planned_names = HashSet::new();
    for (safe_name, family, source, bytes) in to_attach {
        let encoded_name = attachment_name(AttachmentKind::Font, safe_name.as_bytes());
        let encoded_key = String::from_utf8_lossy(&encoded_name).to_ascii_lowercase();
        if surviving_names.contains(&encoded_key) && !replace_existing {
            skipped.push(json!({
                "name": String::from_utf8_lossy(&encoded_name),
                "reason": "already_attached",
            }));
            continue;
        }
        let free_name = loop {
            let name = unique_output_name(&safe_name, &mut planned_names);
            let encoded = attachment_name(AttachmentKind::Font, name.as_bytes());
            let key = String::from_utf8_lossy(&encoded).to_ascii_lowercase();
            if replace_existing || !surviving_names.contains(&key) {
                break encoded;
            }
        };
        final_additions.push((free_name, family, source, bytes));
    }

    let existing_bytes: u64 = inv
        .attached_records
        .iter()
        .filter(|rec| !rows_to_remove.contains(&rec.row_index))
        .fold(0u64, |acc, rec| acc.saturating_add(rec.size as u64));
    let warning_files: Vec<AttachmentFile> = final_additions
        .iter()
        .map(|(encoded_name, _, _, bytes)| AttachmentFile {
            name: String::from_utf8_lossy(encoded_name).into_owned(),
            bytes: bytes.clone(),
        })
        .collect();
    let warnings: Vec<String> = attachment_warnings_for_files(true, existing_bytes, &warning_files)
        .iter()
        .map(format_attachment_warning)
        .collect();

    if rows_to_remove.is_empty() && final_additions.is_empty() {
        return Ok(json!({
            "document": id.0,
            "revision": current_revision,
            "changed": false,
            "attached": [],
            "removed": [],
            "skipped": skipped,
            "missingFamilies": missing_families,
            "warnings": warnings,
        }));
    }

    let attached_meta: Vec<Value> = final_additions
        .iter()
        .map(|(encoded_name, family, source, bytes)| {
            json!({
                "name": String::from_utf8_lossy(encoded_name),
                "family": family,
                "source": source,
                "size": bytes.len(),
                "sha256": sha256_hex(bytes),
            })
        })
        .collect();

    let docs = host
        .documents
        .as_deref_mut()
        .ok_or_else(|| err(errors::UNAVAILABLE, "No documents are available."))?;
    let session = docs
        .session_mut(id)
        .ok_or_else(|| err(errors::NOT_FOUND, "The Document was closed."))?;
    let before = caller.reviewed.then(|| session.document().clone());
    let previous = session.content_id();

    let remove_desc: Vec<usize> = rows_to_remove.into_iter().rev().collect();
    let cmd = Command::new(
        step_name.as_bytes(),
        current_revision,
        BTreeSet::new(),
        false,
        move |doc| {
            for row in &remove_desc {
                if !doc.remove_attachment(*row) {
                    return false;
                }
            }
            for (encoded_name, _, _, bytes) in &final_additions {
                if replace_existing {
                    let listed = attachments(doc.parts());
                    for (idx, item) in listed.iter().enumerate().rev() {
                        if item.kind == AttachmentKind::Font
                            && item.name.eq_ignore_ascii_case(encoded_name)
                        {
                            doc.remove_attachment(idx);
                        }
                    }
                }
                if !doc.add_attachment(AttachmentKind::Font, encoded_name, bytes) {
                    return false;
                }
            }
            true
        },
    );

    match session.run(cmd) {
        Ok(()) => {
            if caller.reviewed
                && let (Some(review), Some(before_doc)) =
                    (host.review.as_deref_mut(), before.as_ref())
            {
                review.record_document_edit(
                    id,
                    &caller.id,
                    &caller.label,
                    step_name,
                    before_doc,
                    previous,
                    session,
                );
            }
            let new_revision = session.revision();
            docs.committed(id);
            Ok(json!({
                "document": id.0,
                "revision": new_revision,
                "changed": true,
                "attached": attached_meta,
                "removed": removed_names,
                "skipped": skipped,
                "missingFamilies": missing_families,
                "warnings": warnings,
            }))
        }
        Err(CommandRefusal::StaleRevision) => fail_with(
            errors::STALE_REVISION,
            "The Document changed since that revision; read it again.",
            json!({ "current": session.revision() }),
        ),
        Err(CommandRefusal::ReadOnly) => fail(
            errors::READ_ONLY,
            "The Document is read-only and cannot modify font attachments.",
        ),
        Err(CommandRefusal::Protected) => fail(
            errors::PROTECTED,
            "The comparison reference cannot be changed.",
        ),
        Err(_) => fail_with(
            errors::REFUSED,
            "Could not update font attachments on this Document.",
            Map::new().into(),
        ),
    }
}
