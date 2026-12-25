use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hikari_subtitle::{Colour, StyleValues};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::client::{AccountClient, ConditionalGet, Precondition};
use crate::error::{AccountError, normalize_etag};

/// Maximum number of Cloud styles allowed per HikariSub account.
pub const CLOUD_STYLE_LIMIT: u32 = 100;
/// Wire schema version for Cloud style payloads and local cache snapshots.
pub const CLOUD_STYLE_SCHEMA_VERSION: u32 = 1;
/// Maximum number of referenced font family names stored per Cloud style.
pub const MAX_CLOUD_STYLE_FONTS: usize = 16;
/// Maximum byte and character length of a single font family name.
pub const MAX_FONT_NAME_LEN: usize = 128;
/// Maximum serialized JSON payload size for a single Cloud style (16 KiB).
pub const MAX_CLOUD_STYLE_PAYLOAD_BYTES: usize = 16 * 1024;

const ACCOUNT_CACHE_SUBDIR: &str = "account";
const CLOUD_STYLES_CACHE_FILE: &str = "cloud-styles.json";

const FONT_FILE_EXTENSIONS: [&str; 7] = [".ttf", ".otf", ".ttc", ".woff", ".woff2", ".pfb", ".pfa"];

/// RGBA colour representation matching `docs/accounts.md` §4.2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColourPayload {
    pub r: i64,
    pub g: i64,
    pub b: i64,
    pub a: i64,
}

impl From<Colour> for ColourPayload {
    fn from(value: Colour) -> Self {
        Self {
            r: value.r,
            g: value.g,
            b: value.b,
            a: value.a,
        }
    }
}

impl From<ColourPayload> for Colour {
    fn from(value: ColourPayload) -> Self {
        Self {
            r: value.r,
            g: value.g,
            b: value.b,
            a: value.a,
        }
    }
}

/// Full 23-field ASS v4+ style JSON payload matching `hikari_subtitle::StyleValues`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssStylePayload {
    pub name: String,
    pub fontname: String,
    pub fontsize: String,
    pub primary: ColourPayload,
    pub secondary: ColourPayload,
    pub outline: ColourPayload,
    pub back: ColourPayload,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike_out: bool,
    pub scale_x: String,
    pub scale_y: String,
    pub spacing: String,
    pub angle: String,
    pub border_style: i32,
    pub outline_width: String,
    pub shadow: String,
    pub alignment: String,
    pub margin_left: String,
    pub margin_right: String,
    pub margin_vertical: String,
    pub encoding: String,
}

impl From<&StyleValues> for AssStylePayload {
    fn from(style: &StyleValues) -> Self {
        let s = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        Self {
            name: s(&style.name),
            fontname: s(&style.fontname),
            fontsize: s(&style.fontsize),
            primary: style.primary.into(),
            secondary: style.secondary.into(),
            outline: style.outline.into(),
            back: style.back.into(),
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strike_out: style.strike_out,
            scale_x: s(&style.scale_x),
            scale_y: s(&style.scale_y),
            spacing: s(&style.spacing),
            angle: s(&style.angle),
            border_style: style.border_style,
            outline_width: s(&style.outline_width),
            shadow: s(&style.shadow),
            alignment: s(&style.alignment),
            margin_left: s(&style.margin_left),
            margin_right: s(&style.margin_right),
            margin_vertical: s(&style.margin_vertical),
            encoding: s(&style.encoding),
        }
    }
}

fn sanitize_ass_field(value: String) -> Vec<u8> {
    if !value.bytes().any(|b| matches!(b, b',' | b'\r' | b'\n' | 0)) {
        return value.into_bytes();
    }
    value
        .bytes()
        .filter(|&b| !matches!(b, b',' | b'\r' | b'\n' | 0))
        .collect()
}

const fn normalize_border_style(border_style: i32) -> i32 {
    match border_style {
        1 | 3 | 4 => border_style,
        _ => 1,
    }
}

impl From<AssStylePayload> for StyleValues {
    fn from(payload: AssStylePayload) -> Self {
        Self {
            name: sanitize_ass_field(payload.name),
            fontname: sanitize_ass_field(payload.fontname),
            fontsize: sanitize_ass_field(payload.fontsize),
            primary: payload.primary.into(),
            secondary: payload.secondary.into(),
            outline: payload.outline.into(),
            back: payload.back.into(),
            bold: payload.bold,
            italic: payload.italic,
            underline: payload.underline,
            strike_out: payload.strike_out,
            scale_x: sanitize_ass_field(payload.scale_x),
            scale_y: sanitize_ass_field(payload.scale_y),
            spacing: sanitize_ass_field(payload.spacing),
            angle: sanitize_ass_field(payload.angle),
            border_style: normalize_border_style(payload.border_style),
            outline_width: sanitize_ass_field(payload.outline_width),
            shadow: sanitize_ass_field(payload.shadow),
            alignment: sanitize_ass_field(payload.alignment),
            margin_left: sanitize_ass_field(payload.margin_left),
            margin_right: sanitize_ass_field(payload.margin_right),
            margin_vertical: sanitize_ass_field(payload.margin_vertical),
            encoding: sanitize_ass_field(payload.encoding),
            complete: true,
            ssa_tertiary_colour: None,
            ssa_alpha_level: None,
        }
    }
}

/// A single Cloud-saved ASS style with referenced font family names and ETag concurrency metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudStyle {
    pub id: String,
    pub name: String,
    pub style: StyleValues,
    pub font_names: Vec<String>,
    pub etag: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CloudStyleWire {
    #[serde(default)]
    id: String,
    #[serde(default)]
    etag: String,
    #[serde(default)]
    updated_at: u64,
    style: AssStylePayload,
    #[serde(default)]
    fonts: Vec<String>,
}

impl CloudStyleWire {
    fn into_cloud_style(
        self,
        fallback_id: Option<&str>,
        fallback_etag: Option<&str>,
    ) -> CloudStyle {
        let style: StyleValues = self.style.into();
        let name = String::from_utf8_lossy(&style.name).into_owned();
        let font_names = extract_font_names(&style, &self.fonts);
        let id = if self.id.is_empty() {
            fallback_id.unwrap_or_default().to_owned()
        } else {
            self.id
        };
        let etag = if self.etag.is_empty() {
            fallback_etag.map(normalize_etag).unwrap_or_default()
        } else {
            normalize_etag(&self.etag)
        };
        CloudStyle {
            id,
            name,
            style,
            font_names,
            etag,
            updated_at: self.updated_at,
        }
    }
}

impl Serialize for CloudStyle {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = CloudStyleWire {
            id: self.id.clone(),
            etag: self.etag.clone(),
            updated_at: self.updated_at,
            style: AssStylePayload::from(&self.style),
            fonts: extract_font_names(&self.style, &self.font_names),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CloudStyle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = CloudStyleWire::deserialize(deserializer)?;
        Ok(wire.into_cloud_style(None, None))
    }
}

/// Locally cached snapshot of the account's Cloud styles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudStylesSnapshot {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default = "default_cloud_style_limit")]
    pub limit: u32,
    #[serde(default)]
    pub styles: Vec<CloudStyle>,
}

impl Default for CloudStylesSnapshot {
    fn default() -> Self {
        Self {
            schema_version: CLOUD_STYLE_SCHEMA_VERSION,
            account_id: None,
            etag: None,
            limit: CLOUD_STYLE_LIMIT,
            styles: Vec::new(),
        }
    }
}

/// Result of a conditional `GET /v1/styles` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudStylesFetch {
    NotModified,
    Updated(CloudStylesSnapshot),
}

/// Result of a conditional `GET /v1/styles/:style_id` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudStyleFetch {
    NotModified,
    Ok(Box<CloudStyle>),
}

#[derive(Debug, Deserialize)]
struct ListCloudStylesResponse {
    #[serde(default)]
    #[allow(dead_code)]
    count: u32,
    #[serde(default = "default_cloud_style_limit")]
    limit: u32,
    #[serde(default)]
    styles: Vec<CloudStyleWire>,
}

#[derive(Debug, Serialize)]
struct PutCloudStyleRequest {
    schema_version: u32,
    style: AssStylePayload,
    fonts: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PutCloudStyleResponse {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    updated_at: u64,
}

const fn default_schema_version() -> u32 {
    CLOUD_STYLE_SCHEMA_VERSION
}

const fn default_cloud_style_limit() -> u32 {
    CLOUD_STYLE_LIMIT
}

/// Validates whether `name` is an acceptable font family name (never a file path, data URI, or binary blob).
pub fn is_valid_font_family_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_FONT_NAME_LEN || name.chars().count() > MAX_FONT_NAME_LEN
    {
        return false;
    }
    if name.chars().any(char::is_control) || name.contains('/') || name.contains('\\') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("data:") {
        return false;
    }
    !FONT_FILE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Extracts sanitized, deduplicated font family names from an ASS style and optional extra names.
/// Font file paths, data URIs, and binary bytes are always excluded.
pub fn extract_font_names(style: &StyleValues, additional: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |raw: &str| {
        if out.len() >= MAX_CLOUD_STYLE_FONTS {
            return;
        }
        let cleaned = raw.trim().trim_start_matches('@').trim();
        if !is_valid_font_family_name(cleaned) {
            return;
        }
        let key = cleaned.to_lowercase();
        if seen.insert(key) {
            out.push(cleaned.to_owned());
        }
    };
    let primary = String::from_utf8_lossy(&style.fontname);
    push(&primary);
    for extra in additional {
        push(extra);
    }
    out
}

/// Returns font family names from `fonts` excluding `style`'s primary `fontname`.
pub fn extra_font_names(style: &StyleValues, fonts: &[String]) -> Vec<String> {
    let primary = String::from_utf8_lossy(&style.fontname);
    let primary = primary.trim().trim_start_matches('@').trim();
    fonts
        .iter()
        .filter(|f| !f.eq_ignore_ascii_case(primary))
        .cloned()
        .collect()
}

/// Generates a random RFC 4122 UUIDv4 string suitable as a Cloud style ID.
pub fn generate_style_id() -> Result<String, AccountError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| AccountError::InvalidConfig(format!("OS CSPRNG unavailable: {e}")))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    ))
}

/// Checks whether `id` is a syntactically valid UUIDv4 string.
pub fn is_valid_uuid_v4(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        match i {
            8 | 13 | 18 | 23 => {
                if b != b'-' {
                    return false;
                }
            }
            14 => {
                if b != b'4' {
                    return false;
                }
            }
            19 => {
                if !matches!(b, b'8' | b'9' | b'a' | b'b' | b'A' | b'B') {
                    return false;
                }
            }
            _ => {
                if !b.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

/// Client and local disk cache for HikariSub Cloud styles (`/v1/styles`).
#[derive(Debug, Clone)]
pub struct CloudStyleStore {
    client: Arc<AccountClient>,
    cache_dir: Option<PathBuf>,
    cache_lock: Arc<Mutex<()>>,
}

impl CloudStyleStore {
    pub fn new(client: Arc<AccountClient>, cache_dir: Option<PathBuf>) -> Self {
        Self {
            client,
            cache_dir,
            cache_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn client(&self) -> &Arc<AccountClient> {
        &self.client
    }

    pub fn cache_dir(&self) -> Option<&Path> {
        self.cache_dir.as_deref()
    }

    pub fn cache_path(&self) -> Option<PathBuf> {
        self.cache_dir
            .as_ref()
            .map(|dir| dir.join(ACCOUNT_CACHE_SUBDIR).join(CLOUD_STYLES_CACHE_FILE))
    }

    fn lock_cache(&self) -> MutexGuard<'_, ()> {
        self.cache_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn load_cache_unlocked(&self) -> Option<CloudStylesSnapshot> {
        let path = self.cache_path()?;
        let bytes = fs::read(path).ok()?;
        let snapshot: CloudStylesSnapshot = serde_json::from_slice(&bytes).ok()?;
        (snapshot.schema_version == CLOUD_STYLE_SCHEMA_VERSION).then_some(snapshot)
    }

    fn load_cache_for_unlocked(&self, account_id: &str) -> Option<CloudStylesSnapshot> {
        let snapshot = self.load_cache_unlocked()?;
        if snapshot.account_id.as_deref() != Some(account_id) {
            self.clear_cache_unlocked();
            return None;
        }
        Some(snapshot)
    }

    fn save_cache_unlocked(&self, snapshot: &CloudStylesSnapshot) -> std::io::Result<()> {
        let Some(target) = self.cache_path() else {
            return Ok(());
        };
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let encoded = serde_json::to_vec(snapshot)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = target.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
        fs::write(&tmp, encoded)?;
        if let Err(err) = fs::rename(&tmp, &target) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }

    fn clear_cache_unlocked(&self) {
        if let Some(path) = self.cache_path() {
            let _ = fs::remove_file(path);
        }
    }

    /// Loads the cached Cloud styles snapshot from disk, if present and valid.
    pub fn load_cache(&self) -> Option<CloudStylesSnapshot> {
        let _guard = self.lock_cache();
        self.load_cache_unlocked()
    }

    /// Loads the cached Cloud styles snapshot only if it belongs to `account_id`, clearing any stale or unowned cache.
    pub fn load_cache_for(&self, account_id: &str) -> Option<CloudStylesSnapshot> {
        let _guard = self.lock_cache();
        self.load_cache_for_unlocked(account_id)
    }

    fn current_account_id(&self) -> Option<String> {
        self.client
            .store()
            .load_session()
            .ok()
            .flatten()
            .map(|s| s.account.id.clone())
    }

    fn capture_session(&self) -> Option<(String, u64)> {
        let epoch = self.client.session_epoch();
        let account_id = self.current_account_id()?;
        if self.client.session_epoch() != epoch {
            return None;
        }
        Some((account_id, epoch))
    }

    fn session_matches(&self, expected_account_id: &str, expected_epoch: u64) -> bool {
        self.client.session_epoch() == expected_epoch
            && self.current_account_id().as_deref() == Some(expected_account_id)
    }

    /// Atomically persists a Cloud styles snapshot to the local cache directory.
    pub fn save_cache(&self, snapshot: &CloudStylesSnapshot) -> std::io::Result<()> {
        let _guard = self.lock_cache();
        self.save_cache_unlocked(snapshot)
    }

    /// Removes the cached Cloud styles file from disk (called on sign-out).
    pub fn clear_cache(&self) {
        let _guard = self.lock_cache();
        self.clear_cache_unlocked();
    }

    /// Removes the cached Cloud styles file if it belongs to `account_id` or has no valid owner.
    pub fn clear_cache_for(&self, account_id: &str) {
        let _guard = self.lock_cache();
        if let Some(snapshot) = self.load_cache_unlocked()
            && snapshot
                .account_id
                .as_deref()
                .is_some_and(|id| id != account_id)
        {
            return;
        }
        self.clear_cache_unlocked();
    }

    /// Fetches all Cloud styles (`GET /v1/styles`) with optional `If-None-Match` ETag validation.
    pub fn list(&self, if_none_match: Option<&str>) -> Result<CloudStylesFetch, AccountError> {
        let expected = self.capture_session();
        match self.client.get_with_etag("/v1/styles", if_none_match)? {
            ConditionalGet::NotModified => Ok(CloudStylesFetch::NotModified),
            ConditionalGet::Ok(resource) => {
                let parsed: ListCloudStylesResponse = serde_json::from_slice(&resource.body)
                    .map_err(|e| {
                        AccountError::InvalidResponse(format!("invalid /v1/styles JSON: {e}"))
                    })?;
                let limit = if parsed.limit == 0 {
                    CLOUD_STYLE_LIMIT
                } else {
                    parsed.limit
                };
                let styles = parsed
                    .styles
                    .into_iter()
                    .map(|wire| wire.into_cloud_style(None, None))
                    .collect();
                let snapshot = CloudStylesSnapshot {
                    schema_version: CLOUD_STYLE_SCHEMA_VERSION,
                    account_id: expected.as_ref().map(|(id, _)| id.clone()),
                    etag: resource.etag,
                    limit,
                    styles,
                };
                if let Some((account_id, epoch)) = expected {
                    let _guard = self.lock_cache();
                    if self.session_matches(&account_id, epoch) {
                        let _ = self.save_cache_unlocked(&snapshot);
                    }
                }
                Ok(CloudStylesFetch::Updated(snapshot))
            }
        }
    }

    /// Fetches a single Cloud style (`GET /v1/styles/:style_id`) with optional `If-None-Match`.
    pub fn get(
        &self,
        style_id: &str,
        if_none_match: Option<&str>,
    ) -> Result<CloudStyleFetch, AccountError> {
        validate_style_id(style_id)?;
        let path = format!("/v1/styles/{style_id}");
        match self.client.get_with_etag(&path, if_none_match)? {
            ConditionalGet::NotModified => Ok(CloudStyleFetch::NotModified),
            ConditionalGet::Ok(resource) => {
                let wire: CloudStyleWire = serde_json::from_slice(&resource.body).map_err(|e| {
                    AccountError::InvalidResponse(format!("invalid /v1/styles/:id JSON: {e}"))
                })?;
                Ok(CloudStyleFetch::Ok(Box::new(wire.into_cloud_style(
                    Some(style_id),
                    resource.etag.as_deref(),
                ))))
            }
        }
    }

    /// Creates a new Cloud style under a freshly generated UUIDv4 (`PUT /v1/styles/:id` with `If-None-Match: *`).
    pub fn create(
        &self,
        style: StyleValues,
        additional_fonts: &[String],
    ) -> Result<CloudStyle, AccountError> {
        let id = generate_style_id()?;
        self.create_with_id(&id, style, additional_fonts)
    }

    /// Creates a new Cloud style using a caller-provided UUIDv4 (`PUT /v1/styles/:id` with `If-None-Match: *`).
    pub fn create_with_id(
        &self,
        style_id: &str,
        style: StyleValues,
        additional_fonts: &[String],
    ) -> Result<CloudStyle, AccountError> {
        self.put_style(
            style_id,
            Precondition::IfNoneMatchAny,
            style,
            additional_fonts,
        )
    }

    /// Updates an existing Cloud style (`PUT /v1/styles/:id` with `If-Match: "<etag>"`).
    pub fn update(
        &self,
        style_id: &str,
        expected_etag: &str,
        style: StyleValues,
        additional_fonts: &[String],
    ) -> Result<CloudStyle, AccountError> {
        if expected_etag.trim().is_empty() {
            return Err(AccountError::PreconditionRequired(
                "expected ETag is required to update a Cloud style".to_owned(),
            ));
        }
        self.put_style(
            style_id,
            Precondition::IfMatch(expected_etag),
            style,
            additional_fonts,
        )
    }

    /// Deletes a Cloud style (`DELETE /v1/styles/:id` with `If-Match: "<etag>"`).
    pub fn delete(&self, style_id: &str, expected_etag: &str) -> Result<(), AccountError> {
        validate_style_id(style_id)?;
        if expected_etag.trim().is_empty() {
            return Err(AccountError::PreconditionRequired(
                "expected ETag is required to delete a Cloud style".to_owned(),
            ));
        }
        let expected = self.capture_session();
        let path = format!("/v1/styles/{style_id}");
        self.client.delete_resource(&path, Some(expected_etag))?;
        if let Some((account_id, epoch)) = expected {
            self.remove_from_cache_for(&account_id, epoch, style_id);
        }
        Ok(())
    }

    fn put_style(
        &self,
        style_id: &str,
        precondition: Precondition<'_>,
        style: StyleValues,
        additional_fonts: &[String],
    ) -> Result<CloudStyle, AccountError> {
        validate_style_id(style_id)?;
        let expected = self.capture_session();
        let font_names = extract_font_names(&style, additional_fonts);
        let payload = PutCloudStyleRequest {
            schema_version: CLOUD_STYLE_SCHEMA_VERSION,
            style: AssStylePayload::from(&style),
            fonts: font_names.clone(),
        };
        let body = serde_json::to_vec(&payload)
            .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        if body.len() > MAX_CLOUD_STYLE_PAYLOAD_BYTES {
            return Err(AccountError::PayloadTooLarge(
                "cloud style payload exceeds 16 KiB limit".to_owned(),
            ));
        }
        let path = format!("/v1/styles/{style_id}");
        let resource = self.client.put_with_if_match(&path, precondition, &body)?;
        let resp: PutCloudStyleResponse = if resource.body.is_empty() {
            PutCloudStyleResponse {
                id: Some(style_id.to_owned()),
                etag: resource.etag.clone(),
                updated_at: 0,
            }
        } else {
            serde_json::from_slice(&resource.body).map_err(|e| {
                AccountError::InvalidResponse(format!("invalid PUT /v1/styles/:id JSON: {e}"))
            })?
        };
        let id = resp
            .id
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| style_id.to_owned());
        let etag = resource
            .etag
            .or(resp.etag)
            .map(|e| normalize_etag(&e))
            .unwrap_or_default();
        let name = String::from_utf8_lossy(&style.name).into_owned();
        let saved = CloudStyle {
            id,
            name,
            style,
            font_names,
            etag,
            updated_at: resp.updated_at,
        };
        if let Some((account_id, epoch)) = expected {
            self.upsert_cache_for(&account_id, epoch, &saved);
        }
        Ok(saved)
    }

    fn upsert_cache_for(&self, account_id: &str, epoch: u64, style: &CloudStyle) {
        let _guard = self.lock_cache();
        if !self.session_matches(account_id, epoch) {
            return;
        }
        let mut snapshot = self.load_cache_for_unlocked(account_id).unwrap_or_default();
        snapshot.account_id = Some(account_id.to_owned());
        snapshot.etag = None;
        if let Some(existing) = snapshot.styles.iter_mut().find(|s| s.id == style.id) {
            *existing = style.clone();
        } else {
            snapshot.styles.push(style.clone());
        }
        let _ = self.save_cache_unlocked(&snapshot);
    }

    fn remove_from_cache_for(&self, account_id: &str, epoch: u64, style_id: &str) {
        let _guard = self.lock_cache();
        if !self.session_matches(account_id, epoch) {
            return;
        }
        let Some(mut snapshot) = self.load_cache_for_unlocked(account_id) else {
            return;
        };
        snapshot.etag = None;
        snapshot.styles.retain(|s| s.id != style_id);
        let _ = self.save_cache_unlocked(&snapshot);
    }
}

fn validate_style_id(style_id: &str) -> Result<(), AccountError> {
    if is_valid_uuid_v4(style_id) {
        Ok(())
    } else {
        Err(AccountError::BadRequest {
            code: "invalid_request".to_owned(),
            message: format!("invalid cloud style id: {style_id}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use hikari_seams::{CredentialStore, ServiceError};
    use hikari_subtitle::decode_style;
    use serde_json::{Value, json};

    use super::*;
    use crate::{AccountClientConfig, AccountProfile, LocalAccountStore, SessionTokens};

    #[derive(Default)]
    struct MemoryKeyring {
        entries: Mutex<HashMap<(String, String), String>>,
    }

    impl CredentialStore for MemoryKeyring {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .get(&(service.to_owned(), account.to_owned()))
                .cloned())
        }

        fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
            self.entries
                .lock()
                .unwrap()
                .insert((service.to_owned(), account.to_owned()), secret.to_owned());
            Ok(())
        }

        fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .remove(&(service.to_owned(), account.to_owned()))
                .is_some())
        }
    }

    struct CapturedRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    struct MockServer {
        base_url: String,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn spawn(
            expected_requests: usize,
            handler: impl Fn(CapturedRequest) -> (u16, Vec<(&'static str, String)>, Vec<u8>)
            + Send
            + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = thread::spawn(move || {
                for _ in 0..expected_requests {
                    let (mut stream, _) = listener.accept().unwrap();
                    let req = read_http_request(&mut stream);
                    let (status, resp_headers, body) = handler(req);
                    let mut out = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in resp_headers {
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    out.push_str("\r\n");
                    stream.write_all(out.as_bytes()).unwrap();
                    stream.write_all(&body).unwrap();
                    stream.flush().unwrap();
                }
            });
            Self {
                base_url: format!("http://{addr}"),
                handle: Some(handle),
            }
        }

        fn finish(mut self) {
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
        }
    }

    fn read_http_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let head_end = loop {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let mut parsed_headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut parsed_headers);
        assert!(matches!(
            req.parse(&buf[..head_end]).unwrap(),
            httparse::Status::Complete(_)
        ));
        let method = req.method.unwrap().to_owned();
        let path = req.path.unwrap().to_owned();
        let mut headers = HashMap::new();
        for h in req.headers.iter() {
            headers.insert(
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).into_owned(),
            );
        }
        let content_len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buf[head_end..].to_vec();
        while body.len() < content_len {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);
        CapturedRequest {
            method,
            path,
            headers,
            body,
        }
    }

    fn authed_client(base_url: &str) -> Arc<AccountClient> {
        let store = Arc::new(LocalAccountStore::new(Arc::new(MemoryKeyring::default())));
        let profile = AccountProfile {
            id: "acc-cloud".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: Some("Octocat".to_owned()),
            avatar_url: None,
            created_at: 1766678400,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_cloud_token".to_owned(),
                "hkr_cloud_refresh".to_owned(),
                3600,
                profile,
            ))
            .unwrap();
        Arc::new(
            AccountClient::new(AccountClientConfig::with_base_url(base_url, "0.1.0"), store)
                .unwrap(),
        )
    }

    fn sample_style() -> StyleValues {
        decode_style(
            b"Style: OP Sign,@Noto Sans JP,48,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1",
            false,
        )
    }

    #[test]
    fn cloud_styles_crud_etag_412_limit_422_cache_and_zero_font_bytes() {
        let style_id = "550e8400-e29b-41d4-a716-446655440000";
        let cap_id = "660e8400-e29b-41d4-a716-446655440000";
        let style = sample_style();
        let style_json = serde_json::to_value(AssStylePayload::from(&style)).unwrap();
        let style_json_for_server = style_json.clone();

        let step = Arc::new(Mutex::new(0usize));
        let step_ref = Arc::clone(&step);
        let server = MockServer::spawn(8, move |req| {
            let mut n = step_ref.lock().unwrap();
            *n += 1;
            assert_eq!(
                req.headers.get("authorization").map(String::as_str),
                Some("Bearer hka_cloud_token")
            );
            match (*n, req.method.as_str(), req.path.as_str()) {
                (1, "PUT", p) if p == format!("/v1/styles/{style_id}") => {
                    assert_eq!(
                        req.headers.get("if-none-match").map(String::as_str),
                        Some("*")
                    );
                    let raw_text = String::from_utf8(req.body.clone()).unwrap();
                    assert!(!raw_text.contains("data:font/"));
                    assert!(!raw_text.contains(".ttf"));
                    assert!(!raw_text.contains("OTTO"));
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["schema_version"], 1);
                    assert_eq!(body["style"]["name"], "OP Sign");
                    assert_eq!(body["style"]["fontname"], "@Noto Sans JP");
                    assert_eq!(body["style"]["bold"], true);
                    assert_eq!(body["style"]["back"]["a"], 128);
                    assert_eq!(body["fonts"], json!(["Noto Sans JP", "Source Han Sans JP"]));
                    (
                        201,
                        vec![("ETag", "\"etag-create-1\"".to_owned())],
                        serde_json::to_vec(&json!({
                            "id": style_id,
                            "etag": "etag-create-1",
                            "updated_at": 1766678401
                        }))
                        .unwrap(),
                    )
                }
                (2, "GET", "/v1/styles") => {
                    assert!(!req.headers.contains_key("if-none-match"));
                    (
                        200,
                        vec![("ETag", "\"collection-etag-1\"".to_owned())],
                        serde_json::to_vec(&json!({
                            "count": 1,
                            "limit": 100,
                            "styles": [{
                                "id": style_id,
                                "etag": "etag-create-1",
                                "updated_at": 1766678401,
                                "style": style_json_for_server,
                                "fonts": ["Noto Sans JP", "Source Han Sans JP"]
                            }]
                        }))
                        .unwrap(),
                    )
                }
                (3, "GET", "/v1/styles") => {
                    assert_eq!(
                        req.headers.get("if-none-match").map(String::as_str),
                        Some("\"collection-etag-1\"")
                    );
                    (304, vec![], Vec::new())
                }
                (4, "GET", p) if p == format!("/v1/styles/{style_id}") => (
                    200,
                    vec![("ETag", "\"etag-create-1\"".to_owned())],
                    serde_json::to_vec(&json!({
                        "id": style_id,
                        "etag": "etag-create-1",
                        "updated_at": 1766678401,
                        "style": style_json_for_server,
                        "fonts": ["Noto Sans JP", "Source Han Sans JP"]
                    }))
                    .unwrap(),
                ),
                (5, "PUT", p) if p == format!("/v1/styles/{style_id}") => {
                    assert_eq!(
                        req.headers.get("if-match").map(String::as_str),
                        Some("\"stale-etag\"")
                    );
                    (
                        412,
                        vec![("ETag", "\"etag-create-1\"".to_owned())],
                        serde_json::to_vec(&json!({
                            "error": {
                                "code": "precondition_failed",
                                "message": "Style changed on another machine.",
                                "current_etag": "etag-create-1"
                            }
                        }))
                        .unwrap(),
                    )
                }
                (6, "PUT", p) if p == format!("/v1/styles/{style_id}") => {
                    assert_eq!(
                        req.headers.get("if-match").map(String::as_str),
                        Some("\"etag-create-1\"")
                    );
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["style"]["fontsize"], "52");
                    (
                        200,
                        vec![("ETag", "\"etag-update-2\"".to_owned())],
                        serde_json::to_vec(&json!({
                            "id": style_id,
                            "etag": "etag-update-2",
                            "updated_at": 1766678500
                        }))
                        .unwrap(),
                    )
                }
                (7, "PUT", p) if p == format!("/v1/styles/{cap_id}") => {
                    assert_eq!(
                        req.headers.get("if-none-match").map(String::as_str),
                        Some("*")
                    );
                    (
                        422,
                        vec![],
                        serde_json::to_vec(&json!({
                            "error": {
                                "code": "cloud_style_limit_reached",
                                "message": "Cloud style limit reached (100 of 100)."
                            }
                        }))
                        .unwrap(),
                    )
                }
                (8, "DELETE", p) if p == format!("/v1/styles/{style_id}") => {
                    assert_eq!(
                        req.headers.get("if-match").map(String::as_str),
                        Some("\"etag-update-2\"")
                    );
                    (204, vec![], Vec::new())
                }
                other => panic!("unexpected request: {other:?}"),
            }
        });

        let cache_root =
            std::env::temp_dir().join(format!("hikari-cloud-styles-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&cache_root);
        let store = CloudStyleStore::new(authed_client(&server.base_url), Some(cache_root.clone()));

        let created = store
            .create_with_id(
                style_id,
                style.clone(),
                &[
                    "Source Han Sans JP".to_owned(),
                    "noto sans jp".to_owned(),
                    "/usr/share/fonts/NotoSans.ttf".to_owned(),
                    "data:font/ttf;base64,OTTOAAAA".to_owned(),
                    "evil\0font".to_owned(),
                ],
            )
            .unwrap();
        assert_eq!(created.id, style_id);
        assert_eq!(created.etag, "etag-create-1");
        assert_eq!(
            created.font_names,
            vec!["Noto Sans JP", "Source Han Sans JP"]
        );
        assert_eq!(created.style, style);

        let CloudStylesFetch::Updated(listed) = store.list(None).unwrap() else {
            panic!("expected Updated snapshot");
        };
        assert_eq!(listed.etag.as_deref(), Some("collection-etag-1"));
        assert_eq!(listed.limit, 100);
        assert_eq!(listed.styles.len(), 1);
        assert_eq!(listed.styles[0].style, style);

        let cached = store.load_cache_for("acc-cloud").expect("cached snapshot");
        assert_eq!(cached, listed);
        assert_eq!(cached.account_id.as_deref(), Some("acc-cloud"));

        assert_eq!(
            store.list(Some("collection-etag-1")).unwrap(),
            CloudStylesFetch::NotModified
        );

        let CloudStyleFetch::Ok(fetched) = store.get(style_id, None).unwrap() else {
            panic!("expected Ok CloudStyle");
        };
        assert_eq!(fetched.id, style_id);
        assert_eq!(fetched.etag, "etag-create-1");

        let mut edited = style.clone();
        edited.fontsize = b"52".to_vec();
        assert_eq!(
            store
                .update(style_id, "stale-etag", edited.clone(), &[])
                .unwrap_err(),
            AccountError::PreconditionFailed {
                current_etag: Some("etag-create-1".to_owned()),
                message: "Style changed on another machine.".to_owned(),
            }
        );

        let updated = store
            .update(style_id, "etag-create-1", edited.clone(), &[])
            .unwrap();
        assert_eq!(updated.etag, "etag-update-2");
        assert_eq!(updated.updated_at, 1766678500);
        let cached_after_update = store.load_cache().unwrap();
        assert_eq!(cached_after_update.styles[0].style.fontsize, b"52");
        assert_eq!(cached_after_update.styles[0].etag, "etag-update-2");

        assert_eq!(
            store
                .create_with_id(cap_id, style.clone(), &[])
                .unwrap_err(),
            AccountError::CloudStyleLimitReached
        );

        store.delete(style_id, "etag-update-2").unwrap();
        assert!(store.load_cache().unwrap().styles.is_empty());
        assert!(store.load_cache_for("acc-other").is_none());
        assert!(!store.cache_path().unwrap().exists());

        store.clear_cache();
        assert!(store.load_cache().is_none());
        assert!(!store.cache_path().unwrap().exists());

        server.finish();
        let _ = fs::remove_dir_all(&cache_root);
    }

    #[test]
    fn style_id_validation_and_font_extraction_invariants() {
        let generated = generate_style_id().unwrap();
        assert!(is_valid_uuid_v4(&generated));
        assert!(!is_valid_uuid_v4("../escape"));
        assert!(!is_valid_uuid_v4("550e8400-e29b-11d4-a716-446655440000"));
        assert!(!is_valid_uuid_v4("not-a-uuid"));

        let style = sample_style();
        let extras: Vec<String> = (0..25).map(|i| format!("Family {i}")).collect();
        let extracted = extract_font_names(&style, &extras);
        assert_eq!(extracted.len(), MAX_CLOUD_STYLE_FONTS);
        assert_eq!(extracted[0], "Noto Sans JP");
        assert_eq!(
            extra_font_names(
                &style,
                &["Noto Sans JP".to_owned(), "Source Han Sans JP".to_owned()]
            ),
            vec!["Source Han Sans JP"]
        );

        assert!(is_valid_font_family_name("Noto Sans CJK JP"));
        assert!(!is_valid_font_family_name(""));
        assert!(!is_valid_font_family_name("Arial.ttf"));
        assert!(!is_valid_font_family_name("Font.OTF"));
        assert!(!is_valid_font_family_name("dir/Font"));
        assert!(!is_valid_font_family_name(
            "data:application/octet-stream;base64,AA=="
        ));
        assert!(!is_valid_font_family_name(
            &"a".repeat(MAX_FONT_NAME_LEN + 1)
        ));

        let mut hostile = AssStylePayload::from(&style);
        hostile.name = "Bad,Name\r\nStyle: Injected".to_owned();
        hostile.fontname = "Noto,Sans\nJP\0".to_owned();
        hostile.border_style = 99;
        let sanitized: StyleValues = hostile.into();
        assert_eq!(sanitized.name, b"BadNameStyle: Injected");
        assert_eq!(sanitized.fontname, b"NotoSansJP");
        assert_eq!(sanitized.border_style, 1);

        let mut valid_border = AssStylePayload::from(&style);
        valid_border.border_style = 3;
        assert_eq!(StyleValues::from(valid_border).border_style, 3);
    }

    #[test]
    fn sign_out_and_account_switch_during_in_flight_cloud_styles_never_resurrect_cache() {
        use std::sync::Barrier;

        let style_id = "770e8400-e29b-41d4-a716-446655440000";
        let style = sample_style();
        let style_json = serde_json::to_value(AssStylePayload::from(&style)).unwrap();

        let list_entered = Arc::new(Barrier::new(2));
        let list_release = Arc::new(Barrier::new(2));
        let put_entered = Arc::new(Barrier::new(2));
        let put_release = Arc::new(Barrier::new(2));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let list_entered_srv = Arc::clone(&list_entered);
        let list_release_srv = Arc::clone(&list_release);
        let put_entered_srv = Arc::clone(&put_entered);
        let put_release_srv = Arc::clone(&put_release);
        let style_json_srv = style_json.clone();

        let server_handle = thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let list_entered_c = Arc::clone(&list_entered_srv);
                let list_release_c = Arc::clone(&list_release_srv);
                let put_entered_c = Arc::clone(&put_entered_srv);
                let put_release_c = Arc::clone(&put_release_srv);
                let style_json_c = style_json_srv.clone();
                workers.push(thread::spawn(move || {
                    let req = read_http_request(&mut stream);
                    let (status, headers, body) = match (req.method.as_str(), req.path.as_str()) {
                        ("GET", "/v1/styles") => {
                            list_entered_c.wait();
                            list_release_c.wait();
                            (
                                200,
                                vec![("ETag", "\"etag-a-1\"".to_owned())],
                                serde_json::to_vec(&json!({
                                    "count": 1,
                                    "limit": 100,
                                    "styles": [{
                                        "id": style_id,
                                        "etag": "etag-style-a",
                                        "updated_at": 1766678401,
                                        "style": style_json_c,
                                        "fonts": ["Noto Sans JP"]
                                    }]
                                }))
                                .unwrap(),
                            )
                        }
                        ("POST", "/v1/auth/sign-out") => (204, vec![], Vec::new()),
                        ("PUT", p) if p == format!("/v1/styles/{style_id}") => {
                            put_entered_c.wait();
                            put_release_c.wait();
                            (
                                201,
                                vec![("ETag", "\"etag-put-a\"".to_owned())],
                                serde_json::to_vec(&json!({
                                    "id": style_id,
                                    "etag": "etag-put-a",
                                    "updated_at": 1766678402
                                }))
                                .unwrap(),
                            )
                        }
                        other => panic!("unexpected request: {other:?}"),
                    };
                    let mut out = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in headers {
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    out.push_str("\r\n");
                    stream.write_all(out.as_bytes()).unwrap();
                    stream.write_all(&body).unwrap();
                    stream.flush().unwrap();
                }));
            }
            for w in workers {
                w.join().unwrap();
            }
        });

        let cache_root = std::env::temp_dir().join(format!(
            "hikari-cloud-styles-isolation-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&cache_root);

        let local_store = Arc::new(LocalAccountStore::new(Arc::new(MemoryKeyring::default())));
        let make_session = |id: &str, token: &str| {
            SessionTokens::new(
                token.to_owned(),
                format!("hkr_{id}"),
                3600,
                AccountProfile {
                    id: id.to_owned(),
                    github_login: id.to_owned(),
                    display_name: None,
                    avatar_url: None,
                    created_at: 1766678400,
                },
            )
        };
        local_store
            .save_session(&make_session("acc-a", "hka_acc_a"))
            .unwrap();
        let client = Arc::new(
            AccountClient::new(
                AccountClientConfig::with_base_url(&base_url, "0.1.0"),
                Arc::clone(&local_store),
            )
            .unwrap(),
        );
        let store = Arc::new(CloudStyleStore::new(
            Arc::clone(&client),
            Some(cache_root.clone()),
        ));

        let store_for_list = Arc::clone(&store);
        let list_thread = thread::spawn(move || store_for_list.list(None).unwrap());
        list_entered.wait();
        client.sign_out().unwrap();
        store.clear_cache();
        list_release.wait();
        let CloudStylesFetch::Updated(fetched) = list_thread.join().unwrap() else {
            panic!("expected Updated");
        };
        assert_eq!(fetched.styles.len(), 1);
        assert!(store.load_cache().is_none());
        assert!(!store.cache_path().unwrap().exists());

        local_store
            .save_session(&make_session("acc-a", "hka_acc_a_2"))
            .unwrap();
        let store_for_put = Arc::clone(&store);
        let style_for_put = style.clone();
        let put_thread =
            thread::spawn(move || store_for_put.create_with_id(style_id, style_for_put, &[]));
        put_entered.wait();
        local_store
            .save_session(&make_session("acc-b", "hka_acc_b"))
            .unwrap();
        store.clear_cache_for("acc-a");
        put_release.wait();
        put_thread.join().unwrap().unwrap();
        assert!(store.load_cache_for("acc-b").is_none());
        assert!(!store.cache_path().unwrap().exists());

        let legacy_snapshot = CloudStylesSnapshot {
            schema_version: CLOUD_STYLE_SCHEMA_VERSION,
            account_id: None,
            etag: Some("legacy-etag".to_owned()),
            limit: CLOUD_STYLE_LIMIT,
            styles: fetched.styles,
        };
        store.save_cache(&legacy_snapshot).unwrap();
        assert!(store.cache_path().unwrap().exists());
        assert!(store.load_cache_for("acc-b").is_none());
        assert!(!store.cache_path().unwrap().exists());

        server_handle.join().unwrap();
        let _ = fs::remove_dir_all(&cache_root);
    }
}
