use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

use quick_xml::Reader;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mux::error::unreadable;
use crate::mux::runner::{files_named_by, read_in_chunks};
use crate::mux::tool::extract;
use crate::mux::{MkvToolNixTools, MuxError, MuxPlan};

const TAG: &str = "HIKARISUB_MUX_INPUT";

/// Cached SHA-256 entry keyed by `(size, mtime_ns)` so `Mux changed` skips hashing unchanged videos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedFileHash {
    pub size: u64,
    pub mtime_ns: u128,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoHashCache {
    pub entries: BTreeMap<String, CachedFileHash>,
}

impl VideoHashCache {
    pub fn hash_file(
        &mut self,
        path: &Path,
        cancel: Option<&AtomicBool>,
    ) -> Result<String, MuxError> {
        let meta = fs::metadata(path).map_err(unreadable(path))?;
        let size = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let key = path.to_string_lossy().into_owned();
        if let Some(cached) = self.entries.get(&key)
            && cached.size == size
            && cached.mtime_ns == mtime_ns
        {
            return Ok(cached.sha256_hex.clone());
        }
        let mut hasher = Sha256::new();
        read_in_chunks(path, cancel, |bytes| hasher.update(bytes))?;
        let sha256_hex = encode_hex(&hasher.finalize());
        self.entries.insert(
            key,
            CachedFileHash {
                size,
                mtime_ns,
                sha256_hex: sha256_hex.clone(),
            },
        );
        Ok(sha256_hex)
    }
}

/// SHA-256 over the recipe and the content of every file it uses (Q928).
///
/// Files count by what is in them, not by where they are: a subtitle is compiled to a new
/// temporary file each time, and a project can move.
pub fn compute_mux_input_hash(
    plan: &MuxPlan,
    cache: &mut VideoHashCache,
    cancel: Option<&AtomicBool>,
) -> Result<String, MuxError> {
    let mut recipe = plan.clone();
    recipe.output_path = PathBuf::new();
    recipe.input_hash = None;
    let no_text = |text: &mut Option<String>| *text = text.take().filter(|text| !text.is_empty());
    no_text(&mut recipe.title);
    recipe
        .tracks
        .iter_mut()
        .for_each(|track| no_text(&mut track.name));
    let used: Vec<PathBuf> = plan
        .track_files()
        .into_iter()
        .map(Path::to_path_buf)
        .collect();
    recipe
        .tracks
        .retain(|track| used.contains(&track.source_file));
    recipe.attachments.retain(|attachment| attachment.keep);

    let options = recipe
        .tracks
        .iter()
        .flat_map(|track| &track.additional_options)
        .chain(&recipe.additional_options);
    let mut hasher = Sha256::new();
    for file in options.flat_map(|option| files_named_by(option)) {
        if file.is_file() {
            hasher.update(cache.hash_file(file, cancel)?);
        }
    }

    let mut use_content = |file: &mut PathBuf| -> Result<(), MuxError> {
        *file = PathBuf::from(cache.hash_file(file, cancel)?);
        Ok(())
    };
    for track in &mut recipe.tracks {
        use_content(&mut track.source_file)?;
        for file in [&mut track.timestamps_file, &mut track.tags_file] {
            file.as_mut().map(&mut use_content).transpose()?;
        }
    }
    for file in &mut recipe.appended {
        use_content(file)?;
    }
    for attachment in &mut recipe.source_attachments {
        attachment.source_file = PathBuf::new();
    }
    for attachment in &mut recipe.attachments {
        use_content(&mut attachment.path)?;
    }
    for file in [
        &mut recipe.chapters_file,
        &mut recipe.global_tags_file,
        &mut recipe.segment_info_file,
    ] {
        file.as_mut().map(&mut use_content).transpose()?;
    }

    let recipe = serde_json::to_vec(&recipe).map_err(|e| MuxError::BadRecipe {
        reason: e.to_string(),
    })?;
    hasher.update(recipe);
    Ok(encode_hex(&hasher.finalize()))
}

/// The global tags that keep `hash` in the muxed file. mkvmerge adds them to the source's own.
pub(super) fn tags_xml(hash: &str) -> String {
    format!(
        "<Tags><Tag><Targets/><Simple><Name>{TAG}</Name><String>{hash}</String></Simple></Tag></Tags>"
    )
}

/// Every input hash a muxed file has. One muxed from an earlier output also has that output's.
pub fn read_input_hashes(
    tools: &MkvToolNixTools,
    matroska: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<String>, MuxError> {
    let xml = extract(tools, matroska, "tags", cancel)?;
    Ok(input_hashes_in(&xml))
}

fn input_hashes_in(xml: &[u8]) -> Vec<String> {
    let mut reader = Reader::from_reader(xml);
    let mut hashes = Vec::new();
    let mut text = String::new();
    let mut is_ours = false;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(_)) => text.clear(),
            Ok(Event::Text(part)) => text.push_str(&part.decode().unwrap_or_default()),
            Ok(Event::End(end)) => match end.name().as_ref() {
                b"Name" => is_ours = text.trim() == TAG,
                b"String" if is_ours => hashes.push(text.trim().to_owned()),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => return hashes,
            Ok(_) => {}
        }
        buf.clear();
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
