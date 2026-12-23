use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use hikari_plugin_protocol::manifest::{
    Manifest, MinHikariVersion, TrustTier, compare_versions, effective_min_hikari,
};
use hikari_plugin_protocol::registry::Revoked;
use hikari_plugin_protocol::schema::validate_schema;
use hikari_plugin_protocol::text::catalog_files;
use serde_json::{Map, Value};

use crate::package::this_platform;
use hikari_minisign::{PublicKey, parse_public_key, refusal_text, sha256_hex, verify};

pub const MARKETPLACE_KEY: &str = "RWRj5HLU1C1i70gsNZclt1QV9nnY1f2sCHn+OGCw3Jok59Ox8sXliEoH";
pub const OFFICIAL_KEY: &str = "RWQwy4ukzuuZw1Rmfuf/pEwiEwWJhmXWHE8xGwRY6bWV/DRGBz3PbmYK";

pub const MAX_INDEX_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_INDEX_TEXTS_BYTES: usize = 8 * 1024 * 1024;

const INDEX_COMMENT_PREFIX: &str = "file:index.json serial:";
const MARKETPLACE_INDEX_SCHEMA: &str =
    include_str!("../../../docs/schemas/marketplace-index.schema.json");

struct LoadedSchema {
    root: Value,
    defs: Value,
}

fn index_schema() -> &'static LoadedSchema {
    static LOADED: OnceLock<LoadedSchema> = OnceLock::new();
    LOADED.get_or_init(|| {
        let mut root: Value =
            serde_json::from_str(MARKETPLACE_INDEX_SCHEMA).expect("valid marketplace schema JSON");
        let mut defs = Value::Object(Map::new());
        if let Some(obj) = root.as_object_mut() {
            if let Some(d) = obj.remove("$defs") {
                defs = d;
            }
            obj.retain(|k, _| !k.starts_with('$'));
        }
        LoadedSchema { root, defs }
    })
}

pub fn marketplace_index_schema() -> &'static str {
    MARKETPLACE_INDEX_SCHEMA
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficialAuthor {
    pub handle: String,
    pub key: PublicKey,
}

impl OfficialAuthor {
    pub fn hikarisub() -> Self {
        Self {
            handle: "hikarisub".to_owned(),
            key: parse_public_key(OFFICIAL_KEY).expect("valid pinned official key"),
        }
    }

    pub fn owns(&self, id: &str, signer: Option<PublicKey>) -> bool {
        id.len() > self.handle.len()
            && id.starts_with(&self.handle)
            && id.as_bytes()[self.handle.len()] == b'.'
            && signer == Some(self.key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revocation {
    pub reason: String,
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedScreenshot {
    pub url: String,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListedVersion {
    pub version: String,
    pub api: i64,
    pub min_hikari: Option<MinHikariVersion>,
    pub unrestricted: bool,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub license: String,
    pub homepage: String,
    pub authors: Vec<String>,
    pub permissions: Value,
    pub url: String,
    pub sha256: String,
    pub size: i64,
    pub for_this_computer: bool,
    pub published: String,
    pub changelog: String,
    pub icon: String,
    pub screenshots: Vec<ListedScreenshot>,
    pub readme: String,
    pub revoked: Option<Revocation>,
}

impl Default for ListedVersion {
    fn default() -> Self {
        Self {
            version: String::new(),
            api: 1,
            min_hikari: None,
            unrestricted: false,
            name: String::new(),
            summary: String::new(),
            description: String::new(),
            license: String::new(),
            homepage: String::new(),
            authors: Vec::new(),
            permissions: Value::Object(Map::new()),
            url: String::new(),
            sha256: String::new(),
            size: 0,
            for_this_computer: true,
            published: String::new(),
            changelog: String::new(),
            icon: String::new(),
            screenshots: Vec::new(),
            readme: String::new(),
            revoked: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub id: String,
    pub author: String,
    pub author_name: String,
    pub repo: String,
    pub public_key: PublicKey,
    pub categories: Vec<String>,
    pub revoked: Option<Revocation>,
    pub versions: Vec<ListedVersion>,
}

impl ListedVersion {
    /// Returns the effective minimum stable HikariSub release for the marketplace Needs row.
    pub fn required_hikari_version(
        &self,
        api_versions: &BTreeMap<i64, String>,
    ) -> Option<MinHikariVersion> {
        let from_api = api_versions
            .get(&self.api)
            .and_then(|s| MinHikariVersion::parse_stable(s));
        match (from_api, effective_min_hikari(self.api, self.min_hikari)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, other) => other,
        }
    }

    /// Returns the required stable HikariSub version when `app_version` is too old for this listing.
    pub fn needs_newer_hikari(&self, app_version: &str) -> Option<MinHikariVersion> {
        let min_ver = self.min_hikari?;
        (!min_ver.satisfied_by(app_version)).then_some(min_ver)
    }
}

impl Listing {
    pub fn newest(&self, api_version: i64) -> Option<&ListedVersion> {
        if self.revoked.is_some() {
            return None;
        }
        self.versions
            .iter()
            .find(|v| v.revoked.is_none() && v.api <= api_version && v.for_this_computer)
    }

    /// Returns the newest compatible non-revoked version for both `api_version` and `app_version`.
    pub fn newest_for_app(&self, api_version: i64, app_version: &str) -> Option<&ListedVersion> {
        if self.revoked.is_some() {
            return None;
        }
        self.versions.iter().find(|v| {
            v.revoked.is_none()
                && v.api <= api_version
                && v.for_this_computer
                && v.needs_newer_hikari(app_version).is_none()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketIndex {
    pub serial: i64,
    pub generated: String,
    pub api_versions: BTreeMap<i64, String>,
    pub featured: Vec<String>,
    pub plugins: Vec<Listing>,
}

impl MarketIndex {
    pub fn find(&self, id: &str) -> Option<&Listing> {
        self.plugins.iter().find(|p| p.id == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexRefusalKind {
    Signature,
    OtherFile,
    Older,
    Malformed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRefusal {
    pub kind: IndexRefusalKind,
    pub detail: String,
}

impl IndexRefusal {
    fn new(kind: IndexRefusalKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketTexts {
    pub plugins: Value,
}

fn in_quotes(s: &str) -> String {
    format!("\u{201C}{s}\u{201D}")
}

fn str_field(obj: &Map<String, Value>, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn str_list(obj: &Map<String, Value>, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_revocation(obj: &Map<String, Value>) -> Option<Revocation> {
    let rev = obj.get("revoked")?.as_object()?;
    Some(Revocation {
        reason: str_field(rev, "reason"),
        date: str_field(rev, "date"),
    })
}

fn parse_version(v: &Map<String, Value>) -> ListedVersion {
    let packages = v.get("packages").and_then(Value::as_object);
    let package = match packages {
        Some(pkgs) => pkgs.get(this_platform()).and_then(Value::as_object),
        None => Some(v),
    };
    let (url, sha256, size, for_this_computer) = match package {
        Some(pkg) => (
            str_field(pkg, "url"),
            str_field(pkg, "sha256"),
            pkg.get("size").and_then(Value::as_i64).unwrap_or(0),
            true,
        ),
        None => (String::new(), String::new(), 0, false),
    };
    let screenshots = v
        .get("screenshots")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .map(|s| ListedScreenshot {
                    url: str_field(s, "url"),
                    caption: str_field(s, "caption"),
                })
                .collect()
        })
        .unwrap_or_default();

    ListedVersion {
        version: str_field(v, "version"),
        api: v.get("api").and_then(Value::as_i64).unwrap_or(1),
        min_hikari: v
            .get("hikari")
            .and_then(Value::as_str)
            .and_then(MinHikariVersion::parse_requirement),
        unrestricted: str_field(v, "tier") == "unrestricted",
        name: str_field(v, "name"),
        summary: str_field(v, "summary"),
        description: str_field(v, "description"),
        license: str_field(v, "license"),
        homepage: str_field(v, "homepage"),
        authors: str_list(v, "authors"),
        permissions: v
            .get("permissions")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new())),
        url,
        sha256,
        size,
        for_this_computer,
        published: str_field(v, "published"),
        changelog: str_field(v, "changelog"),
        icon: str_field(v, "icon"),
        screenshots,
        readme: str_field(v, "readme"),
        revoked: parse_revocation(v),
    }
}

/// Verifies a signed marketplace `index.json`, checks its serial and schema, and parses all listings.
pub fn read_index(
    bytes: &[u8],
    signature: &str,
    trusted: &[PublicKey],
    highest_seen: i64,
) -> Result<MarketIndex, IndexRefusal> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Err(IndexRefusal::new(
            IndexRefusalKind::Malformed,
            "index.json is larger than 32 MiB",
        ));
    }
    let verified = verify(bytes, signature, trusted)
        .map_err(|r| IndexRefusal::new(IndexRefusalKind::Signature, refusal_text(r)))?;
    if !verified.trusted_comment.starts_with(INDEX_COMMENT_PREFIX) {
        return Err(IndexRefusal::new(
            IndexRefusalKind::OtherFile,
            format!(
                "the signature is for {}",
                in_quotes(&verified.trusted_comment)
            ),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| IndexRefusal::new(IndexRefusalKind::Malformed, "index.json is not JSON"))?;
    let json: Value = serde_json::from_str(text)
        .map_err(|_| IndexRefusal::new(IndexRefusalKind::Malformed, "index.json is not JSON"))?;
    let schema = index_schema();
    if let Some(failure) = validate_schema(&schema.root, &json, &schema.defs) {
        return Err(IndexRefusal::new(
            IndexRefusalKind::Malformed,
            format!(
                "index.json fails its schema at {}: {}",
                failure.path, failure.detail
            ),
        ));
    }
    let obj = json.as_object().expect("schema validated object");
    let serial = obj.get("serial").and_then(Value::as_i64).unwrap_or(0);
    let generated = str_field(obj, "generated");
    let expected_comment = format!("{INDEX_COMMENT_PREFIX}{serial} generated:{generated}");
    if verified.trusted_comment != expected_comment {
        return Err(IndexRefusal::new(
            IndexRefusalKind::OtherFile,
            format!(
                "the signature is for {}",
                in_quotes(&verified.trusted_comment)
            ),
        ));
    }
    if serial < highest_seen {
        return Err(IndexRefusal::new(
            IndexRefusalKind::Older,
            format!("index serial {serial} is older than serial {highest_seen}"),
        ));
    }

    let mut api_versions = BTreeMap::new();
    if let Some(apis) = obj.get("apiVersions").and_then(Value::as_object) {
        for (k, v) in apis {
            if let (Ok(n), Some(s)) = (k.parse::<i64>(), v.as_str()) {
                api_versions.insert(n, s.to_owned());
            }
        }
    }
    let featured = str_list(obj, "featured");
    let mut plugins = Vec::new();
    if let Some(arr) = obj.get("plugins").and_then(Value::as_array) {
        for p in arr {
            let Some(pobj) = p.as_object() else {
                continue;
            };
            let id = str_field(pobj, "id");
            let Some(public_key) = parse_public_key(&str_field(pobj, "publicKey")) else {
                return Err(IndexRefusal::new(
                    IndexRefusalKind::Malformed,
                    format!("{} has no valid publicKey", in_quotes(&id)),
                ));
            };
            let versions = pobj
                .get("versions")
                .and_then(Value::as_array)
                .map(|vs| {
                    vs.iter()
                        .filter_map(Value::as_object)
                        .map(parse_version)
                        .collect()
                })
                .unwrap_or_default();
            plugins.push(Listing {
                id,
                author: str_field(pobj, "author"),
                author_name: str_field(pobj, "authorName"),
                repo: str_field(pobj, "repo"),
                public_key,
                categories: str_list(pobj, "categories"),
                revoked: parse_revocation(pobj),
                versions,
            });
        }
    }

    Ok(MarketIndex {
        serial,
        generated,
        api_versions,
        featured,
        plugins,
    })
}

/// Verifies and parses `index-i18n.json` for a given `serial`.
pub fn read_index_texts(
    bytes: &[u8],
    signature: &str,
    trusted: &[PublicKey],
    serial: i64,
) -> Option<MarketTexts> {
    if bytes.len() > MAX_INDEX_TEXTS_BYTES {
        return None;
    }
    let verified = verify(bytes, signature, trusted).ok()?;
    let text = std::str::from_utf8(bytes).ok()?;
    let json: Value = serde_json::from_str(text).ok()?;
    let obj = json.as_object()?;
    if obj.get("format").and_then(Value::as_i64) != Some(1) {
        return None;
    }
    if obj.get("serial").and_then(Value::as_i64) != Some(serial) {
        return None;
    }
    let generated = obj.get("generated").and_then(Value::as_str)?;
    let plugins = obj.get("plugins")?;
    if !plugins.is_object() {
        return None;
    }
    let expected = format!("file:index-i18n.json serial:{serial} generated:{generated}");
    if verified.trusted_comment != expected {
        return None;
    }
    Some(MarketTexts {
        plugins: plugins.clone(),
    })
}

fn pointer_parts(pointer: &str) -> Vec<&str> {
    let Some(rest) = pointer.strip_prefix('/') else {
        return Vec::new();
    };
    rest.split('/').collect()
}

fn parse_position(part: &str) -> Option<usize> {
    if part.is_empty()
        || part.len() > 4
        || (part.len() > 1 && part.starts_with('0'))
        || !part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    part.parse().ok()
}

fn replace_text(holder: &mut Map<String, Value>, key: &str, text: &str) {
    if holder.get(key).is_some_and(Value::is_string) {
        holder.insert(key.to_owned(), Value::String(text.to_owned()));
    }
}

fn overlay_permission(permissions: &mut Map<String, Value>, parts: &[&str], text: &str) {
    const REASONS: &[&str] = &[
        "documents.all",
        "vcs.read",
        "vcs.write",
        "hosts",
        "background",
        "programs",
        "presence",
    ];
    if parts.len() == 1 && REASONS.contains(&parts[0]) {
        replace_text(permissions, parts[0], text);
    } else if parts.len() == 2 && parts[0] == "network" && parts[1] == "reason" {
        if let Some(net) = permissions
            .get_mut("network")
            .and_then(Value::as_object_mut)
        {
            replace_text(net, "reason", text);
        }
    } else if parts.len() == 3
        && parts[0] == "files"
        && matches!(parts[2], "title" | "reason")
        && let Some(at) = parse_position(parts[1])
        && let Some(files) = permissions.get_mut("files").and_then(Value::as_array_mut)
        && let Some(entry) = files.get_mut(at).and_then(Value::as_object_mut)
    {
        replace_text(entry, parts[2], text);
    }
}

fn overlay(listed: &mut ListedVersion, pointer: &str, text: &str) {
    let parts = pointer_parts(pointer);
    if parts.len() == 1 && parts[0] == "name" {
        listed.name = text.to_owned();
    } else if parts.len() == 1 && parts[0] == "summary" {
        listed.summary = text.to_owned();
    } else if parts.len() == 1 && parts[0] == "description" {
        listed.description = text.to_owned();
    } else if parts.len() == 3 && parts[0] == "screenshots" && parts[2] == "caption" {
        if let Some(at) = parse_position(parts[1])
            && let Some(shot) = listed.screenshots.get_mut(at)
        {
            shot.caption = text.to_owned();
        }
    } else if parts.len() >= 2
        && parts[0] == "permissions"
        && let Some(perms) = listed.permissions.as_object_mut()
    {
        overlay_permission(perms, &parts[1..], text);
    }
}

pub fn in_language(
    mut listed: ListedVersion,
    id: &str,
    texts: &MarketTexts,
    locale: &str,
) -> ListedVersion {
    let Some(version_obj) = texts
        .plugins
        .get(id)
        .and_then(|p| p.get(&listed.version))
        .and_then(Value::as_object)
    else {
        return listed;
    };
    for file in catalog_files(locale) {
        let Some(stem) = file
            .strip_prefix("i18n/")
            .and_then(|s| s.strip_suffix(".json"))
        else {
            continue;
        };
        if stem == "en" {
            continue;
        }
        let Some(strings) = version_obj.get(stem).and_then(Value::as_object) else {
            continue;
        };
        for (pointer, val) in strings {
            if let Some(s) = val.as_str() {
                overlay(&mut listed, pointer, s);
            }
        }
    }
    listed
}

pub fn listed_package_problem(listed: &ListedVersion, bytes: &[u8]) -> Option<String> {
    if bytes.len() as i64 != listed.size {
        return Some(format!(
            "the download is {} bytes, not the {} the marketplace lists",
            bytes.len(),
            listed.size
        ));
    }
    if sha256_hex(bytes) != listed.sha256 {
        return Some(
            "the download\u{2019}s SHA-256 isn\u{2019}t the one the marketplace lists".to_owned(),
        );
    }
    None
}

pub fn listed_manifest_problem(
    listing: &Listing,
    listed: &ListedVersion,
    manifest: &Manifest,
    pinned: Option<PublicKey>,
) -> Option<String> {
    if manifest.id != listing.id {
        return Some(format!(
            "the package is {}, not {}",
            in_quotes(&manifest.id),
            in_quotes(&listing.id)
        ));
    }
    if compare_versions(&manifest.version, &listed.version) != std::cmp::Ordering::Equal {
        return Some(format!(
            "the package is version {}, not {}",
            manifest.version, listed.version
        ));
    }
    if (manifest.tier == TrustTier::Unrestricted) != listed.unrestricted
        || manifest.api != listed.api
        || manifest.min_hikari != listed.min_hikari
    {
        return Some(
            "the package asks for another tier, API, or HikariSub version than the marketplace lists"
                .to_owned(),
        );
    }
    let manifest_key = manifest.public_key.as_ref().map(crate::protocol_public_key);
    if manifest_key != Some(listing.public_key) {
        return Some(format!(
            "the package\u{2019}s publicKey isn\u{2019}t the key the marketplace lists for {}",
            in_quotes(&listing.id)
        ));
    }
    if let Some(pinned_key) = pinned
        && pinned_key != listing.public_key
    {
        return Some(format!(
            "the marketplace lists key {}, but the installed copy was signed by key {}",
            listing.public_key.id_text(),
            pinned_key.id_text()
        ));
    }
    None
}

pub fn revocation(listing: &Listing, version: &str, api_version: i64) -> Option<Revoked> {
    if let Some(rev) = &listing.revoked {
        return Some(Revoked {
            reason: rev.reason.clone(),
            last_good: String::new(),
        });
    }
    let installed = listing.versions.iter().find(|v| v.version == version)?;
    let rev = installed.revoked.as_ref()?;
    let last_good = listing
        .newest(api_version)
        .map(|v| v.version.clone())
        .unwrap_or_default();
    Some(Revoked {
        reason: rev.reason.clone(),
        last_good,
    })
}

pub fn load_highest_serial(file: &Path) -> i64 {
    let Ok(contents) = fs::read_to_string(file) else {
        return 0;
    };
    let Ok(val) = serde_json::from_str::<Value>(&contents) else {
        return 0;
    };
    val.get("serial")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or(0)
}

pub fn save_highest_serial(file: &Path, serial: i64) -> bool {
    if let Some(parent) = file.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let mut partial = file.as_os_str().to_os_string();
    partial.push(".partial");
    let partial_path = Path::new(&partial);
    let body = serde_json::to_string_pretty(&serde_json::json!({ "serial": serial }))
        .map(|s| format!("{s}\n"));
    let Ok(body) = body else {
        return false;
    };
    if fs::write(partial_path, body).is_err() {
        return false;
    }
    fs::rename(partial_path, file).is_ok()
}

pub fn install_link_id(link: &str) -> Option<String> {
    hikari_plugin_protocol::install_link::install_link_id(link)
}
