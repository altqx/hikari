use crate::atomic::atomic_write;
use crate::document_files::{ProjectGarbageEdit, active_line_to_save, edited_keys};
use crate::draft::DraftChange;
use crate::loader::WakeFn;
use crate::session::DocumentSession;
use crate::state::{AutosaveResult, AutosaveStatus, SaveError};
use crate::store::with_save_extras;
use hikari_ass::{SaveOptions, encode_subtitle};
use hikari_subtitle::{
    DetailsChange, DocumentParts, DocumentTime, Extradata, LineStatus, NativeCopy, NativeSource,
    SavePlace, SharedLine, SubtitleFormat,
};
use hikari_task_pool::TaskPool;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const RECOVERY_FORMAT: &str = "hikari-recovery 1";

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 1_469_598_103_934_665_603;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

fn push_field(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.push(b' ');
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b'\n');
    out.extend_from_slice(value);
    out.push(b'\n');
}

fn parse_fields(data: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut fields = BTreeMap::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(rel_nl) = memchr::memchr(b'\n', &data[pos..]) else {
            break;
        };
        let header = &data[pos..pos + rel_nl];
        let Some(rel_sp) = memchr::memchr(b' ', header) else {
            break;
        };
        let Ok(name) = std::str::from_utf8(&header[..rel_sp]) else {
            break;
        };
        let Ok(len_str) = std::str::from_utf8(&header[rel_sp + 1..]) else {
            break;
        };
        let Ok(length) = len_str.parse::<usize>() else {
            break;
        };
        let value_start = pos + rel_nl + 1;
        let Some(value_end) = value_start.checked_add(length) else {
            break;
        };
        if value_end > data.len() {
            break;
        }
        fields.insert(name.to_owned(), data[value_start..value_end].to_vec());
        pos = value_end.saturating_add(1);
    }
    fields
}

fn field_str<'a>(fields: &'a BTreeMap<String, Vec<u8>>, name: &str) -> Option<&'a str> {
    fields.get(name).and_then(|v| std::str::from_utf8(v).ok())
}

fn field_i64(fields: &BTreeMap<String, Vec<u8>>, name: &str) -> Option<i64> {
    field_str(fields, name)?.parse().ok()
}

fn field_opt_frame(fields: &BTreeMap<String, Vec<u8>>, name: &str) -> Option<Option<i64>> {
    let text = field_str(fields, name)?;
    if text == "none" {
        Some(None)
    } else {
        text.parse::<i64>().ok().map(Some)
    }
}

/// Snapshot persisted in one recovery generation, compatible with `hikari-recovery 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryContent {
    pub extension: String,
    pub title: String,
    pub original_path: String,
    pub written_ms: u64,
    pub bytes: Vec<u8>,
    pub draft_row: Option<usize>,
    pub draft: Option<DraftChange>,
    pub frame_rate: Option<(i64, i64)>,
    /// Files the bytes name that weren't on disk, by their path beside the document.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Summary of one document's recovery bundle on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryBundle {
    pub key: String,
    pub session: String,
    pub generations: Vec<u64>,
}

/// Decoded recovery bundle with its newest intact generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryEntry {
    pub key: String,
    pub session: String,
    pub generations: Vec<u64>,
    pub latest: RecoveryContent,
}

fn push_details(out: &mut Vec<u8>, details: &DetailsChange) {
    if let Some(speaker) = &details.speaker {
        push_field(
            out,
            "draft.speaker",
            speaker.as_deref().unwrap_or("").as_bytes(),
        );
    }
    if let Some(status) = details.status {
        let status = status.map_or("", LineStatus::as_str);
        push_field(out, "draft.status", status.as_bytes());
    }
    for (key, flag) in [
        ("draft.forced", details.forced),
        ("draft.sound", details.sound),
    ] {
        if let Some(on) = flag {
            push_field(out, key, if on { b"1" } else { b"0" });
        }
    }
}

fn read_details(fields: &BTreeMap<String, Vec<u8>>) -> DetailsChange {
    let flag = |key| field_str(fields, key).map(|on| on == "1");
    DetailsChange {
        speaker: field_str(fields, "draft.speaker")
            .map(|name| (!name.is_empty()).then(|| name.to_owned())),
        status: field_str(fields, "draft.status").map(LineStatus::parse),
        forced: flag("draft.forced"),
        sound: flag("draft.sound"),
    }
}

fn push_extra(out: &mut Vec<u8>, extra: &[Extradata]) {
    push_field(out, "draft.extra", extra.len().to_string().as_bytes());
    for (at, entry) in extra.iter().enumerate() {
        push_field(out, &format!("draft.extra.{at}.key"), &entry.key);
        push_field(out, &format!("draft.extra.{at}.value"), &entry.value);
    }
}

fn read_extra(fields: &BTreeMap<String, Vec<u8>>) -> Option<Vec<Extradata>> {
    let count: usize = field_str(fields, "draft.extra")?.parse().ok()?;
    (0..count)
        .map(|at| {
            Some(Extradata {
                key: fields.get(&format!("draft.extra.{at}.key"))?.clone(),
                value: fields.get(&format!("draft.extra.{at}.value"))?.clone(),
            })
        })
        .collect()
}

fn encode_meta(content: &RecoveryContent) -> Vec<u8> {
    let mut out = Vec::new();
    push_field(&mut out, "format", RECOVERY_FORMAT.as_bytes());
    push_field(&mut out, "extension", content.extension.as_bytes());
    push_field(&mut out, "title", content.title.as_bytes());
    push_field(&mut out, "original", content.original_path.as_bytes());
    push_field(
        &mut out,
        "written",
        content.written_ms.to_string().as_bytes(),
    );
    push_field(&mut out, "size", content.bytes.len().to_string().as_bytes());
    push_field(
        &mut out,
        "hash",
        fnv1a_64(&content.bytes).to_string().as_bytes(),
    );
    if let Some(row) = content.draft_row {
        push_field(&mut out, "draft.row", row.to_string().as_bytes());
        if let Some(ref draft) = content.draft {
            if let Some(ref text) = draft.text {
                push_field(&mut out, "draft.text", text);
            }
            if let Some(ref translation) = draft.translation {
                push_field(&mut out, "draft.translation", translation);
            }
            if draft.translation_carried {
                push_field(&mut out, "draft.translationCarried", b"1");
            }
            if let Some(ref extra) = draft.extra {
                push_extra(&mut out, extra);
            }
            if let Some(start) = draft.start {
                push_field(
                    &mut out,
                    "draft.start",
                    start.microseconds().to_string().as_bytes(),
                );
            }
            if let Some(end) = draft.end {
                push_field(
                    &mut out,
                    "draft.end",
                    end.microseconds().to_string().as_bytes(),
                );
            }
            if let Some(m) = draft.margin_left {
                push_field(&mut out, "draft.marginLeft", m.to_string().as_bytes());
            }
            if let Some(m) = draft.margin_right {
                push_field(&mut out, "draft.marginRight", m.to_string().as_bytes());
            }
            if let Some(m) = draft.margin_vertical {
                push_field(&mut out, "draft.marginVertical", m.to_string().as_bytes());
            }
            if let Some(comment) = draft.comment {
                push_field(&mut out, "draft.comment", if comment { b"1" } else { b"0" });
            }
            if let Some(layer) = draft.layer {
                push_field(&mut out, "draft.layer", layer.to_string().as_bytes());
            }
            if let Some(ref style) = draft.style {
                push_field(&mut out, "draft.style", style);
            }
            if let Some(ref actor) = draft.actor {
                push_field(&mut out, "draft.actor", actor);
            }
            if let Some(ref effect) = draft.effect {
                push_field(&mut out, "draft.effect", effect);
            }
            push_details(&mut out, &draft.details);
            if let Some(frame) = draft.start_frame {
                let text = frame.map_or_else(|| String::from("none"), |v| v.to_string());
                push_field(&mut out, "draft.startFrame", text.as_bytes());
            }
            if let Some(frame) = draft.end_frame {
                let text = frame.map_or_else(|| String::from("none"), |v| v.to_string());
                push_field(&mut out, "draft.endFrame", text.as_bytes());
            }
        }
    }
    if let Some((num, den)) = content.frame_rate {
        push_field(&mut out, "fps.num", num.to_string().as_bytes());
        push_field(&mut out, "fps.den", den.to_string().as_bytes());
    }
    for (at, (path, bytes)) in content.files.iter().enumerate() {
        push_field(&mut out, &format!("file.{at}.path"), path.as_bytes());
        push_field(&mut out, &format!("file.{at}.bytes"), bytes);
    }
    out
}

fn generation_dir(bundle_dir: &Path, generation: u64) -> PathBuf {
    bundle_dir.join(generation.to_string())
}

// MUST KILL: beta.7 wrote "<gen>.meta" / "<gen>.sub" beside the manifest instead of qt-final's "<gen>/meta" / "<gen>/content".
fn read_generation_files(bundle_dir: &Path, generation: u64) -> Option<(Vec<u8>, Vec<u8>)> {
    let dir = generation_dir(bundle_dir, generation);
    if let (Ok(meta), Ok(content)) = (fs::read(dir.join("meta")), fs::read(dir.join("content"))) {
        return Some((meta, content));
    }
    let meta = fs::read(bundle_dir.join(format!("{generation}.meta"))).ok()?;
    let content = fs::read(bundle_dir.join(format!("{generation}.sub"))).ok()?;
    Some((meta, content))
}

fn remove_generation(bundle_dir: &Path, generation: u64) {
    let _ = fs::remove_dir_all(generation_dir(bundle_dir, generation));
    let _ = fs::remove_file(bundle_dir.join(format!("{generation}.sub")));
    let _ = fs::remove_file(bundle_dir.join(format!("{generation}.meta")));
}

fn decode_generation(bundle_dir: &Path, generation: u64) -> Option<RecoveryContent> {
    let (meta_bytes, sub_bytes) = read_generation_files(bundle_dir, generation)?;
    let fields = parse_fields(&meta_bytes);
    if field_str(&fields, "format") != Some(RECOVERY_FORMAT) {
        return None;
    }
    let expected_size: usize = field_str(&fields, "size")?.parse().ok()?;
    let expected_hash: u64 = field_str(&fields, "hash")?.parse().ok()?;
    if sub_bytes.len() != expected_size || fnv1a_64(&sub_bytes) != expected_hash {
        return None;
    }
    let draft_row = field_str(&fields, "draft.row").and_then(|s| s.parse::<usize>().ok());
    let draft = draft_row.map(|_| DraftChange {
        text: fields.get("draft.text").cloned(),
        translation: fields.get("draft.translation").cloned(),
        start: field_i64(&fields, "draft.start").map(DocumentTime::from_microseconds),
        end: field_i64(&fields, "draft.end").map(DocumentTime::from_microseconds),
        margin_left: field_i64(&fields, "draft.marginLeft"),
        margin_right: field_i64(&fields, "draft.marginRight"),
        margin_vertical: field_i64(&fields, "draft.marginVertical"),
        comment: field_str(&fields, "draft.comment").map(|v| v == "1"),
        layer: field_i64(&fields, "draft.layer"),
        style: fields.get("draft.style").cloned(),
        actor: fields.get("draft.actor").cloned(),
        effect: fields.get("draft.effect").cloned(),
        start_frame: field_opt_frame(&fields, "draft.startFrame"),
        end_frame: field_opt_frame(&fields, "draft.endFrame"),
        extra: read_extra(&fields),
        details: read_details(&fields),
        translation_carried: field_str(&fields, "draft.translationCarried") == Some("1"),
        restores_provenance: false,
    });
    let frame_rate = match (field_i64(&fields, "fps.num"), field_i64(&fields, "fps.den")) {
        (Some(num), Some(den)) => Some((num, den)),
        _ => None,
    };
    let files = (0usize..)
        .map_while(|at| {
            let path = field_str(&fields, &format!("file.{at}.path"))?.to_owned();
            Some((path, fields.get(&format!("file.{at}.bytes"))?.clone()))
        })
        .collect();
    Some(RecoveryContent {
        extension: field_str(&fields, "extension").unwrap_or("ass").to_owned(),
        title: field_str(&fields, "title").unwrap_or_default().to_owned(),
        original_path: field_str(&fields, "original")
            .unwrap_or_default()
            .to_owned(),
        written_ms: field_str(&fields, "written")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        bytes: sub_bytes,
        draft_row,
        draft,
        frame_rate,
        files,
    })
}

/// Persistent autosave and crash-recovery store using atomic writes and FNV-1a integrity verification.
#[derive(Debug, Clone)]
pub struct RecoveryStore {
    root: PathBuf,
    session: String,
    capacity: usize,
}

impl RecoveryStore {
    pub fn new(root: PathBuf, session: String, capacity: usize) -> Self {
        Self {
            root,
            session,
            capacity,
        }
    }

    pub fn enabled(&self) -> bool {
        self.capacity > 0
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn write(&self, key: &str, content: &RecoveryContent) -> Result<u64, SaveError> {
        if !self.enabled() {
            return Err(SaveError::Io(String::from("autosave disabled")));
        }
        let bundle = self.root.join(key);
        fs::create_dir_all(&bundle).map_err(|err| SaveError::Io(err.to_string()))?;
        let mut generations = self
            .read_manifest(&bundle)
            .map_or_else(Vec::new, |(_, g)| g);
        let next = generations.last().copied().unwrap_or(0) + 1;

        let dir = generation_dir(&bundle, next);
        fs::create_dir_all(&dir).map_err(|err| SaveError::Io(err.to_string()))?;
        let written = atomic_write(&dir.join("content"), &content.bytes, None)
            .and_then(|_| atomic_write(&dir.join("meta"), &encode_meta(content), None));
        if let Err(err) = written {
            let _ = fs::remove_dir_all(&dir);
            return Err(err);
        }
        if decode_generation(&bundle, next).is_none() {
            let _ = fs::remove_dir_all(&dir);
            return Err(SaveError::Io(String::from("autosave did not read back")));
        }

        generations.push(next);
        let mut dropped = Vec::new();
        while generations.len() > self.capacity {
            dropped.push(generations.remove(0));
        }
        if let Err(err) = self.write_manifest(&bundle, &self.session, &generations) {
            let _ = fs::remove_dir_all(&dir);
            return Err(err);
        }
        for generation in dropped {
            remove_generation(&bundle, generation);
        }
        Ok(next)
    }

    /// Lists every session's recovery bundles newest-first, falling back past corrupt generations.
    pub fn bundles(&self) -> Vec<RecoveryEntry> {
        let mut entries = Vec::new();
        for bundle in self.list() {
            let dir = self.root.join(&bundle.key);
            let mut valid = Vec::new();
            let mut latest = None;
            for generation in bundle.generations {
                if let Some(content) = decode_generation(&dir, generation) {
                    valid.push(generation);
                    latest = Some(content);
                }
            }
            if let Some(latest) = latest {
                entries.push(RecoveryEntry {
                    key: bundle.key,
                    session: bundle.session,
                    generations: valid,
                    latest,
                });
            }
        }
        entries.sort_by(|a, b| {
            b.latest
                .written_ms
                .cmp(&a.latest.written_ms)
                .then_with(|| a.key.cmp(&b.key))
        });
        entries
    }

    /// Lists recovery bundles owned by other ended sessions, newest-first.
    pub fn leftovers(&self, session_ended: impl Fn(&str) -> bool) -> Vec<RecoveryEntry> {
        self.bundles()
            .into_iter()
            .filter(|entry| entry.session != self.session && session_ended(&entry.session))
            .collect()
    }

    pub fn discard(&self, key: &str) {
        self.remove_bundle(key);
    }

    pub fn list(&self) -> Vec<RecoveryBundle> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut bundles = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(key) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Some((session, generations)) = self.read_manifest(&path)
                && !generations.is_empty()
            {
                bundles.push(RecoveryBundle {
                    key,
                    session,
                    generations,
                });
            }
        }
        bundles.sort_by(|a, b| a.key.cmp(&b.key));
        bundles
    }

    pub fn read(&self, key: &str, generation: u64) -> Option<RecoveryContent> {
        decode_generation(&self.root.join(key), generation)
    }

    pub fn remove_bundle(&self, key: &str) {
        let _ = fs::remove_dir_all(self.root.join(key));
    }

    /// Removes generations older than `now - max_age`, and deletes bundles left empty.
    pub fn prune(&self, now: SystemTime, max_age: Duration) {
        let cutoff_ms = now
            .checked_sub(max_age)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        for bundle in self.list() {
            let dir = self.root.join(&bundle.key);
            let mut kept = Vec::new();
            for generation in bundle.generations {
                let keep = decode_generation(&dir, generation)
                    .is_some_and(|content| content.written_ms >= cutoff_ms);
                if keep {
                    kept.push(generation);
                } else {
                    remove_generation(&dir, generation);
                }
            }
            if kept.is_empty() {
                let _ = fs::remove_dir_all(&dir);
            } else {
                let _ = self.write_manifest(&dir, &bundle.session, &kept);
            }
        }
    }

    fn read_manifest(&self, bundle: &Path) -> Option<(String, Vec<u64>)> {
        let data = fs::read(bundle.join("manifest")).ok()?;
        let fields = parse_fields(&data);
        if field_str(&fields, "format") != Some(RECOVERY_FORMAT) {
            return None;
        }
        let session = field_str(&fields, "session").unwrap_or_default().to_owned();
        let generations = field_str(&fields, "generations")
            .unwrap_or_default()
            .split([' ', ','])
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        Some((session, generations))
    }

    fn write_manifest(
        &self,
        bundle: &Path,
        session: &str,
        generations: &[u64],
    ) -> Result<(), SaveError> {
        let joined: Vec<String> = generations.iter().map(u64::to_string).collect();
        let mut out = Vec::new();
        push_field(&mut out, "format", RECOVERY_FORMAT.as_bytes());
        push_field(&mut out, "session", session.as_bytes());
        push_field(&mut out, "generations", joined.join(" ").as_bytes());
        atomic_write(&bundle.join("manifest"), &out, None)?;
        Ok(())
    }
}

/// O(1) snapshot captured on the UI thread for background autosave encoding and writing.
#[derive(Debug, Clone)]
pub struct AutosaveRequest {
    pub key: String,
    pub version: u64,
    pub parts: DocumentParts<SharedLine>,
    pub options: SaveOptions,
    pub title: String,
    pub original_path: String,
    pub draft_row: Option<usize>,
    pub draft: Option<DraftChange>,
    pub active_line: Option<Vec<u8>>,
    pub project_garbage: Vec<ProjectGarbageEdit>,
    /// The panel arrangement to write in the copy, as a save writes it.
    pub layout: Option<Vec<u8>>,
}

impl AutosaveRequest {
    /// Captures a request from `session`, returning `None` if nothing changed since `last_version`.
    pub fn capture(
        session: &DocumentSession,
        key: impl Into<String>,
        title: impl Into<String>,
        original_path: impl Into<String>,
        options: SaveOptions,
        last_version: Option<u64>,
    ) -> Option<Self> {
        if last_version == Some(session.version()) {
            return None;
        }
        let (draft_row, draft) = match session.draft_change() {
            Some((line_id, change)) => (session.document().row(line_id), Some(change.clone())),
            None => (None, None),
        };
        Some(Self {
            key: key.into(),
            version: session.version(),
            parts: session.parts().clone(),
            options,
            title: title.into(),
            original_path: original_path.into(),
            draft_row,
            draft,
            active_line: active_line_to_save(session),
            project_garbage: Vec::new(),
            layout: None,
        })
    }
}

/// Encodes and writes an autosave recovery generation off the UI thread on `pool`, waking GPUI via `wake`.
pub fn start_background_autosave(
    pool: &TaskPool,
    store: Arc<RecoveryStore>,
    request: AutosaveRequest,
    wake: Option<WakeFn>,
) -> mpsc::Receiver<AutosaveResult> {
    let (tx, rx) = mpsc::channel();
    pool.submit(move || {
        let with_extras = with_save_extras(
            &request.parts,
            request.active_line.as_deref(),
            request.layout.as_deref(),
            &request.project_garbage,
        );
        let parts = with_extras.as_ref().map_or(&request.parts, |d| d.parts());
        let native = parts.native.as_ref().map(NativeSource::format);
        let placed_media = edited_keys(&request.project_garbage);
        let place = SavePlace {
            file: Path::new(&request.original_path),
            placed_media: &placed_media,
        };
        let copy =
            native.and_then(|format| Some((format.extension(), format.copy_of(parts, place)?)));
        let (extension, copy) = copy.unwrap_or_else(|| {
            let extension = match parts.format {
                SubtitleFormat::Ass | SubtitleFormat::PlainText => "ass",
                SubtitleFormat::Srt => "srt",
                _ => "txt",
            };
            let bytes = encode_subtitle(parts, request.options);
            let files = Vec::new();
            (extension, NativeCopy { bytes, files })
        });
        let written_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let frame_rate = request
            .parts
            .frame_rate
            .map(|r| (r.numerator, r.denominator));
        let content = RecoveryContent {
            extension: extension.to_owned(),
            title: request.title,
            original_path: request.original_path,
            written_ms,
            bytes: copy.bytes,
            files: copy.files,
            draft_row: request.draft_row,
            draft: request.draft,
            frame_rate,
        };
        let status = match store.write(&request.key, &content) {
            Ok(generation) => AutosaveStatus::Written { generation },
            Err(SaveError::Io(msg)) => AutosaveStatus::Failed(msg),
            Err(SaveError::Refused(refusal)) => AutosaveStatus::Failed(format!("{refusal:?}")),
        };
        let _ = tx.send(AutosaveResult {
            key: request.key,
            status,
        });
        if let Some(wake) = wake {
            wake();
        }
    });
    rx
}
