use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_hss::is_absolute_path;
use image::{ImageReader, Limits};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::graph::{NODE_GRAPH_FORMAT, NodeGraph, graph_from_json, node_field};

pub const MAX_IMAGE_FILE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_IMAGE_DIMENSION: u32 = 8192;
pub const MAX_IMAGE_PIXELS: u64 = 16_777_216;
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageLoadError {
    Empty,
    AbsolutePath(String),
    OutsideProject(String),
    InvalidPath(String),
    NotFound(String),
    TooLarge { limit: usize },
    DimensionsExceeded { width: u32, height: u32 },
    Decode(String),
    Io(String),
}

impl fmt::Display for ImageLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "has no image file"),
            Self::AbsolutePath(p) => write!(f, "image path \"{p}\" must be relative"),
            Self::OutsideProject(p) => write!(f, "image \"{p}\" is outside the project folder"),
            Self::InvalidPath(p) => write!(f, "image path \"{p}\" is not a valid file"),
            Self::NotFound(p) => write!(f, "image \"{p}\" was not found"),
            Self::TooLarge { limit } => {
                write!(f, "image exceeds the {} MB limit", limit / (1024 * 1024))
            }
            Self::DimensionsExceeded { width, height } => {
                write!(f, "image ({width}×{height}) exceeds the maximum dimensions")
            }
            Self::Decode(why) => write!(f, "image could not be decoded: {why}"),
            Self::Io(why) => write!(f, "image could not be read: {why}"),
        }
    }
}

impl std::error::Error for ImageLoadError {}

/// Decoded RGBA8 image pixels paired with the SHA-256 of the source file bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub sha256: String,
}

impl DecodedImage {
    pub(crate) fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            rgba: Arc::from([]),
            sha256: String::new(),
        }
    }
}

/// Loader for `textures.image` relative paths, confined to the document or project folder.
pub trait ImageSourcePort: Send + Sync {
    fn load_image(&self, rel_path: &str) -> Result<Vec<u8>, ImageLoadError>;
}

/// Filesystem [`ImageSourcePort`] confined to the project root, or the document's folder when outside one.
#[derive(Debug, Clone)]
pub struct FsImageSource {
    folder: PathBuf,
    project: Option<PathBuf>,
}

impl FsImageSource {
    pub fn new(folder: &Path, project: Option<&Path>) -> Self {
        Self {
            folder: folder.to_path_buf(),
            project: project.map(Path::to_path_buf),
        }
    }

    fn root(&self) -> std::io::Result<PathBuf> {
        let folder = if self.folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &self.folder
        };
        let folder = fs::canonicalize(folder)?;
        let project = self
            .project
            .as_ref()
            .and_then(|project| fs::canonicalize(project).ok())
            .filter(|project| folder.starts_with(project));
        Ok(project.unwrap_or(folder))
    }
}

impl ImageSourcePort for FsImageSource {
    fn load_image(&self, rel_path: &str) -> Result<Vec<u8>, ImageLoadError> {
        validate_relative_image_path(rel_path)?;
        let failed = |error: std::io::Error| match error.kind() {
            ErrorKind::NotFound => ImageLoadError::NotFound(rel_path.to_owned()),
            kind => ImageLoadError::Io(kind.to_string()),
        };
        let root = self.root().map_err(failed)?;
        let candidate = self.folder.join(rel_path.replace('\\', "/"));
        let canonical = fs::canonicalize(&candidate).map_err(failed)?;
        if !canonical.starts_with(&root) {
            return Err(ImageLoadError::OutsideProject(rel_path.to_owned()));
        }
        let meta = fs::metadata(&canonical).map_err(failed)?;
        if !meta.is_file() {
            return Err(ImageLoadError::InvalidPath(rel_path.to_owned()));
        }
        if meta.len() > MAX_IMAGE_FILE_BYTES as u64 {
            return Err(ImageLoadError::TooLarge {
                limit: MAX_IMAGE_FILE_BYTES,
            });
        }
        let mut bytes = Vec::new();
        File::open(&canonical)
            .map_err(failed)?
            .take(MAX_IMAGE_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        if bytes.len() > MAX_IMAGE_FILE_BYTES {
            return Err(ImageLoadError::TooLarge {
                limit: MAX_IMAGE_FILE_BYTES,
            });
        }
        Ok(bytes)
    }
}

/// Validates that `rel_path` is a non-empty relative path without NUL bytes.
pub fn validate_relative_image_path(rel_path: &str) -> Result<(), ImageLoadError> {
    if rel_path.is_empty() {
        return Err(ImageLoadError::Empty);
    }
    if rel_path.contains('\0') {
        return Err(ImageLoadError::InvalidPath(rel_path.to_owned()));
    }
    if is_absolute_path(rel_path) {
        return Err(ImageLoadError::AbsolutePath(rel_path.to_owned()));
    }
    Ok(())
}

/// Splits a `textures.image` `file` field into its relative path and optional 64-hex SHA-256.
pub fn parse_image_file_field(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.trim();
    if let Some((path, hash)) = trimmed.rsplit_once(' ')
        && !path.is_empty()
        && is_sha256_hex(hash)
    {
        return (path, Some(hash));
    }
    (trimmed, None)
}

/// Formats a `textures.image` `file` field for `.hss`: `<relative-path> <sha256>`.
pub fn format_image_file_hss(rel_path: &str, sha256: &str) -> String {
    let normalized = rel_path.trim().replace('\\', "/");
    format!("{normalized} {sha256}")
}

/// Strips any trailing SHA-256 from a `textures.image` `file` field, leaving the relative path.
pub fn strip_image_file_hash(raw: &str) -> &str {
    parse_image_file_field(raw).0
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn hash_image_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn header_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    limits
}

fn decode_limits() -> Limits {
    let mut limits = header_limits();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits
}

/// Decodes image bytes with size, dimension, and pixel-count bounds.
pub fn decode_image_bytes(bytes: &[u8]) -> Result<DecodedImage, ImageLoadError> {
    if bytes.len() > MAX_IMAGE_FILE_BYTES {
        return Err(ImageLoadError::TooLarge {
            limit: MAX_IMAGE_FILE_BYTES,
        });
    }
    let sha256 = hash_image_bytes(bytes);
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImageLoadError::Decode(e.to_string()))?;
    reader.limits(header_limits());
    let (width, height) = reader
        .into_dimensions()
        .map_err(|e| ImageLoadError::Decode(e.to_string()))?;
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(ImageLoadError::DimensionsExceeded { width, height });
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImageLoadError::Decode(e.to_string()))?;
    reader.limits(decode_limits());
    let decoded = reader
        .decode()
        .map_err(|e| ImageLoadError::Decode(e.to_string()))?
        .to_rgba8();
    Ok(DecodedImage {
        width: decoded.width(),
        height: decoded.height(),
        rgba: Arc::from(decoded.into_raw()),
        sha256,
    })
}

/// Distinct relative image paths read by non-bypassed `textures.image` nodes in `graph`.
pub fn graph_image_paths(graph: &NodeGraph) -> Vec<String> {
    let mut paths = BTreeSet::new();
    collect_image_paths(graph, &mut paths);
    paths.into_iter().collect()
}

fn collect_image_paths(graph: &NodeGraph, out: &mut BTreeSet<String>) {
    for node in &graph.nodes {
        if node.bypass {
            continue;
        }
        if node.node_type == "textures.image" {
            let raw = node_field(node, "file");
            if let Some(s) = raw.as_str() {
                let rel = strip_image_file_hash(s);
                if !rel.is_empty() {
                    out.insert(rel.to_owned());
                }
            }
        } else if node.node_type == "groups.group"
            && let Some(inner) = inner_graph(&node_field(node, "graph"))
        {
            collect_image_paths(&inner, out);
        }
    }
}

/// Attaches content SHA-256 digests to `textures.image` `file` fields when readable through `images`.
pub fn populate_graph_image_hashes(graph: &mut NodeGraph, images: &dyn ImageSourcePort) {
    transform_graph_image_fields(graph, &|raw| {
        let (rel, _) = parse_image_file_field(raw);
        if rel.is_empty() {
            return raw.to_owned();
        }
        match images.load_image(rel) {
            Ok(bytes) => format_image_file_hss(rel, &hash_image_bytes(&bytes)),
            Err(_) => raw.to_owned(),
        }
    });
}

/// Removes trailing SHA-256 digests from `textures.image` `file` fields for `.ass` storage.
pub fn strip_graph_image_hashes(graph: &mut NodeGraph) {
    transform_graph_image_fields(graph, &|raw| strip_image_file_hash(raw).to_owned());
}

fn transform_graph_image_fields(graph: &mut NodeGraph, f: &dyn Fn(&str) -> String) {
    for node in &mut graph.nodes {
        if node.node_type == "textures.image" {
            if let Some(obj) = node.fields.as_object_mut()
                && let Some(Value::String(raw)) = obj.get("file")
            {
                let next = f(raw);
                obj.insert("file".to_owned(), Value::String(next));
            }
        } else if node.node_type == "groups.group"
            && let Some(obj) = node.fields.as_object_mut()
            && let Some(Value::Object(inner_obj)) = obj.get_mut("graph")
        {
            let mut whole = Map::new();
            whole.insert("format".to_owned(), json!(NODE_GRAPH_FORMAT));
            for (k, v) in inner_obj.iter() {
                whole.insert(k.clone(), v.clone());
            }
            if let Ok(mut inner) = graph_from_json(&Value::Object(whole)) {
                transform_graph_image_fields(&mut inner, f);
                if let Value::Object(mut updated) = crate::graph::graph_json(&inner) {
                    updated.remove("format");
                    *inner_obj = updated;
                }
            }
        }
    }
}

fn inner_graph(value: &Value) -> Option<NodeGraph> {
    let obj = value.as_object()?;
    let mut whole = Map::new();
    whole.insert("format".to_owned(), json!(NODE_GRAPH_FORMAT));
    for (k, v) in obj {
        whole.insert(k.clone(), v.clone());
    }
    graph_from_json(&Value::Object(whole)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_strips_hss_image_field() {
        let digest = hash_image_bytes(b"hello");
        let hss = format_image_file_hss("art\\logo 2.png", &digest);
        assert_eq!(hss, format!("art/logo 2.png {digest}"));
        assert_eq!(
            parse_image_file_field(&hss),
            ("art/logo 2.png", Some(digest.as_str()))
        );
        assert_eq!(strip_image_file_hash(&hss), "art/logo 2.png");
        assert_eq!(
            parse_image_file_field("art/logo 2.png"),
            ("art/logo 2.png", None)
        );
        assert_eq!(
            parse_image_file_field("art/logo.png notahash"),
            ("art/logo.png notahash", None)
        );
    }

    #[test]
    fn rejects_invalid_and_absolute_paths() {
        assert_eq!(validate_relative_image_path(""), Err(ImageLoadError::Empty));
        assert!(matches!(
            validate_relative_image_path("/etc/passwd"),
            Err(ImageLoadError::AbsolutePath(_))
        ));
        assert!(matches!(
            validate_relative_image_path("C:\\logo.png"),
            Err(ImageLoadError::AbsolutePath(_))
        ));
        assert!(matches!(
            validate_relative_image_path("a\0b.png"),
            Err(ImageLoadError::InvalidPath(_))
        ));
        assert!(validate_relative_image_path("art/logo.png").is_ok());
    }
}
