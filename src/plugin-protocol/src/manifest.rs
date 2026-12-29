use crate::schema::{check_schema, validate_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

pub const MANIFEST_NAME: &str = "hikari-plugin.json";

const PUBLISHED_MANIFEST_SCHEMA: &str =
    include_str!("../../../docs/schemas/hikari-plugin.schema.json");

pub fn manifest_schema() -> &'static str {
    PUBLISHED_MANIFEST_SCHEMA
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustTier {
    #[default]
    Restricted,
    Unrestricted,
}

impl TrustTier {
    pub fn is_full_trust(&self) -> bool {
        matches!(self, Self::Unrestricted)
    }
}

pub type Tier = TrustTier;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinisignPublicKey {
    pub text: String,
    pub key_id: u64,
    pub key: [u8; 32],
}

impl MinisignPublicKey {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 56 {
            return None;
        }
        let decoded = hikari_base64::decode(text.as_bytes())?;
        if decoded.len() != 42 || &decoded[0..2] != b"Ed" {
            return None;
        }
        let key_id = u64::from_le_bytes(decoded[2..10].try_into().ok()?);
        let key: [u8; 32] = decoded[10..42].try_into().ok()?;
        Some(Self {
            text: text.to_owned(),
            key_id,
            key,
        })
    }

    pub fn id_text(&self) -> String {
        format!("{:016X}", self.key_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileGrantRequest {
    pub id: String,
    pub title: String,
    pub writable: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub all_documents: Option<String>,
    pub network_hosts: Vec<String>,
    pub network_reason: String,
    pub files: Vec<FileGrantRequest>,
    pub vcs_read: Option<String>,
    pub vcs_write: Option<String>,
    pub hosts: Option<String>,
    pub background: Option<String>,
    pub programs: Option<String>,
    pub presence: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub when: Vec<String>,
    pub description: String,
    pub palette: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MenuLocation {
    Grid,
    LineEditor,
    #[default]
    MenuBar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuPlacement {
    pub command: String,
    pub location: MenuLocation,
    pub group: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItem {
    pub id: String,
    pub title: String,
    pub text: String,
    pub icon: String,
    pub tooltip: String,
    pub command: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keybinding {
    pub command: String,
    pub key: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelArea {
    Left,
    #[default]
    Right,
    Bottom,
    Top,
    Center,
    Floating,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub area: PanelArea,
    pub qml: String,
    pub entry: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebViewPanelSpec {
    pub plugin_id: String,
    pub panel_id: String,
    pub dock_id: String,
    pub title: String,
    pub icon: Option<String>,
    pub area: PanelArea,
    pub minimum_size: (u32, u32),
    pub entry: String,
    pub plugin_root: PathBuf,
    pub version: String,
    pub trust: TrustTier,
}

impl Panel {
    pub fn web_view_spec(
        &self,
        manifest: &Manifest,
        plugin_root: PathBuf,
    ) -> Option<WebViewPanelSpec> {
        let entry = if !self.entry.is_empty() {
            &self.entry
        } else if !self.qml.is_empty() {
            &self.qml
        } else {
            return None;
        };
        Some(WebViewPanelSpec {
            plugin_id: manifest.id.clone(),
            panel_id: self.id.clone(),
            dock_id: format!("plugin:{}/{}", manifest.id, self.id),
            title: self.title.clone(),
            icon: (!self.icon.is_empty()).then(|| self.icon.clone()),
            area: self.area,
            minimum_size: (220, 100),
            entry: entry.clone(),
            plugin_root,
            version: manifest.version.clone(),
            trust: manifest.tier,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingType {
    Boolean,
    Integer,
    Number,
    #[default]
    String,
    Choice,
    List,
    Secret,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub id: String,
    pub title: String,
    pub definition: Value,
    pub setting_type: SettingType,
}

impl Setting {
    pub fn secret(&self) -> bool {
        self.setting_type == SettingType::Secret
    }

    pub fn fallback(&self) -> Value {
        if self.secret() {
            return Value::Null;
        }
        self.definition
            .get("default")
            .cloned()
            .unwrap_or(Value::Null)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodePort {
    pub name: String,
    pub port_type: String,
    pub fallback: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeContribution {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub file: String,
    pub inputs: Vec<NodePort>,
    pub outputs: Vec<NodePort>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatContribution {
    pub id: String,
    pub title: String,
    pub extensions: Vec<String>,
    pub imports: bool,
    pub exports: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionProvider {
    pub triggers: Vec<String>,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverProvider {
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramDownload {
    pub url: String,
    pub sha256: String,
    pub size: i64,
    pub archive: String,
    pub entry: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramRun {
    pub path: String,
    pub download: Option<ProgramDownload>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Confinement {
    #[default]
    Container,
    LowIntegrity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub id: String,
    pub title: String,
    pub platforms: BTreeMap<String, ProgramRun>,
    pub network: bool,
    pub api: bool,
    pub confinement: Confinement,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpServer {
    pub id: String,
    pub title: String,
    pub description: String,
    pub program: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiTool {
    pub command: String,
    pub description: String,
    pub parameters: Value,
    pub result: Value,
    pub read: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageServerScope {
    #[default]
    Document,
    Line,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageServerTags {
    #[default]
    Blank,
    Keep,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LanguageServer {
    pub id: String,
    pub title: String,
    pub program: String,
    pub scope: LanguageServerScope,
    pub fields: Vec<String>,
    pub tags: LanguageServerTags,
    pub language_id: String,
    pub initialization_options: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screenshot {
    pub path: String,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentFile {
    pub id: String,
    pub title: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dictionary {
    pub language: String,
    pub title: String,
    pub aff: String,
    pub dic: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub id: String,
    pub title: String,
    pub prefix: String,
    pub insert: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColourTheme {
    pub id: String,
    pub title: String,
    pub theme_type: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconTheme {
    pub id: String,
    pub title: String,
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnIcon {
    pub id: String,
    pub path: String,
}

pub const DEFAULT_PANEL_ICON: &str = "plugins";

/// Resolved icon source for a contributed plugin panel (`panel.icon` -> `manifest.icon` -> `"plugins"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelIcon {
    Role(String),
    Own(String),
    PluginIcon(String),
}

/// Stable minimum HikariSub version declared by `"hikari": ">=MAJOR.MINOR.PATCH"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MinHikariVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl std::fmt::Display for MinHikariVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl MinHikariVersion {
    /// Parses a bare stable semantic version (`MAJOR.MINOR.PATCH`, no pre-release or build metadata).
    pub fn parse_stable(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let major = parse_canonical_u64(parts.next()?)?;
        let minor = parse_canonical_u64(parts.next()?)?;
        let patch = parse_canonical_u64(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// Parses a manifest `"hikari"` requirement (`>=MAJOR.MINOR.PATCH`, stable versions only).
    pub fn parse_requirement(spec: &str) -> Option<Self> {
        let rest = spec.strip_prefix(">=")?;
        Self::parse_stable(rest)
    }

    /// Formats back to the manifest requirement form (`>=MAJOR.MINOR.PATCH`).
    pub fn requirement_string(&self) -> String {
        format!(">={self}")
    }

    /// Returns `true` when `app_version` satisfies `>= self` under SemVer 2.0.0 ordering.
    pub fn satisfied_by(&self, app_version: &str) -> bool {
        compare_versions(app_version, &self.to_string()) != std::cmp::Ordering::Less
    }
}

fn parse_canonical_u64(part: &str) -> Option<u64> {
    if part.is_empty() || (part.len() > 1 && part.starts_with('0')) {
        return None;
    }
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// Maps an API level to the oldest stable HikariSub release that ships it.
pub fn minimum_version_for_api(api: i64) -> Option<MinHikariVersion> {
    match api {
        1 => Some(MinHikariVersion {
            major: 0,
            minor: 1,
            patch: 0,
        }),
        _ => None,
    }
}

/// Returns the higher of the API level's baseline HikariSub version and an optional `"hikari"` floor.
pub fn effective_min_hikari(
    api: i64,
    declared: Option<MinHikariVersion>,
) -> Option<MinHikariVersion> {
    match (minimum_version_for_api(api), declared) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub english_name: String,
    pub version: String,
    pub api: i64,
    pub min_hikari: Option<MinHikariVersion>,
    pub main: String,
    pub wasm: String,
    pub main_program: String,
    pub tier: TrustTier,
    pub authors: Vec<String>,
    pub description: String,
    pub license: String,
    pub homepage: String,
    pub summary: String,
    pub icon: String,
    pub screenshots: Vec<Screenshot>,
    pub public_key: Option<MinisignPublicKey>,
    pub permissions: Permissions,
    pub commands: Vec<Command>,
    pub panels: Vec<Panel>,
    pub menus: Vec<MenuPlacement>,
    pub status_items: Vec<StatusItem>,
    pub keybindings: Vec<Keybinding>,
    pub settings: Vec<Setting>,
    pub nodes: Vec<NodeContribution>,
    pub formats: Vec<FormatContribution>,
    pub completion: Option<CompletionProvider>,
    pub hover: Option<HoverProvider>,
    pub styles: Vec<ContentFile>,
    pub karaoke_presets: Vec<ContentFile>,
    pub dictionaries: Vec<Dictionary>,
    pub graphs: Vec<ContentFile>,
    pub layouts: Vec<ContentFile>,
    pub snippets: Vec<Snippet>,
    pub themes: Vec<ColourTheme>,
    pub icon_themes: Vec<IconTheme>,
    pub icons: Vec<OwnIcon>,
    pub programs: Vec<Program>,
    pub mcp_servers: Vec<McpServer>,
    pub ai_tools: Vec<AiTool>,
    pub language_servers: Vec<LanguageServer>,
}

impl Manifest {
    pub fn data_only(&self) -> bool {
        self.main.is_empty() && self.wasm.is_empty() && self.main_program.is_empty()
    }

    /// Whether its code was written for HikariSub 1.x, which ran Lua and programs in place of WebAssembly.
    pub fn has_only_old_code(&self) -> bool {
        self.wasm.is_empty() && !self.data_only()
    }

    pub fn has_qml_panels(&self) -> bool {
        self.panels
            .iter()
            .any(|p| !p.qml.is_empty() || !p.entry.is_empty())
    }

    pub fn program(&self, id: &str) -> Option<&Program> {
        self.programs.iter().find(|p| p.id == id)
    }

    pub fn web_view_panels(&self, plugin_root: &std::path::Path) -> Vec<WebViewPanelSpec> {
        self.panels
            .iter()
            .filter_map(|p| p.web_view_spec(self, plugin_root.to_path_buf()))
            .collect()
    }

    /// Resolves a panel's icon with fallback order: `panel.icon` -> `manifest.icon` -> `"plugins"`.
    pub fn panel_icon(&self, panel: &Panel) -> PanelIcon {
        if let Some(own_id) = panel.icon.strip_prefix("own:")
            && !own_id.is_empty()
        {
            return PanelIcon::Own(own_id.to_owned());
        }
        if !panel.icon.is_empty() {
            return PanelIcon::Role(panel.icon.clone());
        }
        if !self.icon.is_empty() {
            return PanelIcon::PluginIcon(self.icon.clone());
        }
        PanelIcon::Role(DEFAULT_PANEL_ICON.to_owned())
    }

    /// Returns the effective minimum stable HikariSub release required by `api` and `min_hikari`.
    pub fn required_hikari_version(&self) -> Option<MinHikariVersion> {
        effective_min_hikari(self.api, self.min_hikari)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestProblemKind {
    NotJson,
    Schema,
    NeedsNewerApi,
    NeedsNewerHikari,
    DuplicateId,
    DuplicateKey,
    UnknownCommand,
    BadDefault,
    QmlNeedsFullTrust,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestProblem {
    pub kind: ManifestProblemKind,
    pub at: String,
    pub detail: String,
    pub needed_api: i64,
    pub needed_hikari: Option<MinHikariVersion>,
}

impl ManifestProblem {
    fn new(kind: ManifestProblemKind, at: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            kind,
            at: at.into(),
            detail: detail.into(),
            needed_api: 0,
            needed_hikari: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PermissionIncrease {
    pub unrestricted: bool,
    pub all_documents: bool,
    pub vcs_read: bool,
    pub vcs_write: bool,
    pub hosts: bool,
    pub background: bool,
    pub programs: bool,
    pub presence: bool,
    pub network_hosts: Vec<String>,
    pub files: Vec<String>,
    pub program_ids: Vec<String>,
    pub mcp_servers: Vec<String>,
}

impl PermissionIncrease {
    pub fn any(&self) -> bool {
        self.unrestricted
            || self.all_documents
            || self.vcs_read
            || self.vcs_write
            || self.hosts
            || self.background
            || self.programs
            || self.presence
            || !self.network_hosts.is_empty()
            || !self.files.is_empty()
            || !self.program_ids.is_empty()
            || !self.mcp_servers.is_empty()
    }
}

struct LoadedSchema {
    root: Value,
    defs: Value,
}

fn loaded_schema() -> &'static LoadedSchema {
    static SCHEMA: OnceLock<LoadedSchema> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        let mut root: Value =
            serde_json::from_str(PUBLISHED_MANIFEST_SCHEMA).expect("valid embedded schema");
        let defs = root
            .get("$defs")
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(map) = root.as_object_mut() {
            map.retain(|k, _| !k.starts_with('$'));
            if let Some(props) = map.get_mut("properties").and_then(Value::as_object_mut) {
                props.insert(
                    "wasm".into(),
                    serde_json::json!({
                        "type": "string",
                        "maxLength": 200,
                        "pattern": "^([A-Za-z0-9_][A-Za-z0-9_.-]*/)*[A-Za-z0-9_][A-Za-z0-9_.-]*\\.wasm$"
                    }),
                );
                if let Some(panel_props) = props
                    .get_mut("contributes")
                    .and_then(|c| c.get_mut("properties"))
                    .and_then(|p| p.get_mut("panels"))
                    .and_then(|p| p.get_mut("items"))
                    .and_then(|i| i.get_mut("properties"))
                    .and_then(Value::as_object_mut)
                {
                    panel_props.insert(
                        "entry".into(),
                        serde_json::json!({
                            "type": "string",
                            "maxLength": 200,
                            "pattern": "^([A-Za-z0-9_][A-Za-z0-9_.-]*/)*[A-Za-z0-9_][A-Za-z0-9_.-]*\\.html$"
                        }),
                    );
                }
            }
        }
        LoadedSchema { root, defs }
    })
}

fn str_field(obj: &Value, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn str_list(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn provider_fields(item: &Value) -> Vec<String> {
    let fields = str_list(item.get("fields"));
    if fields.is_empty() {
        vec!["text".into()]
    } else {
        fields
    }
}

fn setting_type_of(s: &str) -> SettingType {
    match s {
        "boolean" => SettingType::Boolean,
        "integer" => SettingType::Integer,
        "number" => SettingType::Number,
        "choice" => SettingType::Choice,
        "list" => SettingType::List,
        "secret" => SettingType::Secret,
        _ => SettingType::String,
    }
}

fn list_limit(setting: &Setting) -> usize {
    setting
        .definition
        .get("maxItems")
        .and_then(Value::as_u64)
        .map_or(256, |n| n as usize)
}

fn find_option<'a>(setting: &'a Setting, value: &Value) -> Option<&'a Value> {
    setting
        .definition
        .get("options")?
        .as_array()?
        .iter()
        .find(|opt| opt.get("value") == Some(value))
}

fn restricted_qml(json: &Value) -> Option<String> {
    if !json.is_object() || str_field(json, "tier") == "unrestricted" {
        return None;
    }
    let panels = json
        .get("contributes")
        .and_then(|c| c.get("panels"))
        .and_then(Value::as_array)?;
    for (i, panel) in panels.iter().enumerate() {
        if let Some(obj) = panel.as_object() {
            if obj.contains_key("qml") {
                return Some(format!("/contributes/panels/{i}/qml"));
            }
            if obj.contains_key("entry") {
                return Some(format!("/contributes/panels/{i}/entry"));
            }
        }
    }
    None
}

fn fits_port(value: &Value, port_type: &str) -> bool {
    match port_type {
        "Number" | "Alpha" | "Time" => value.is_number(),
        "Bool" => value.is_boolean(),
        "Point" => value
            .as_array()
            .is_some_and(|a| a.len() == 2 && a[0].is_number() && a[1].is_number()),
        _ => value.is_string(),
    }
}

fn bad_node(node: &NodeContribution, index: usize) -> Option<ManifestProblem> {
    let at = format!("/contributes/nodes/{index}");
    let mut names = HashSet::new();
    for (list, key) in [(&node.inputs, "inputs"), (&node.outputs, "outputs")] {
        for (i, port) in list.iter().enumerate() {
            let here = format!("{at}/{key}/{i}");
            if !names.insert(port.name.as_str()) {
                return Some(ManifestProblem::new(
                    ManifestProblemKind::DuplicateId,
                    format!("{here}/name"),
                    port.name.clone(),
                ));
            }
            if !port.fallback.is_null() && !fits_port(&port.fallback, &port.port_type) {
                return Some(ManifestProblem::new(
                    ManifestProblemKind::BadDefault,
                    format!("{here}/default"),
                    format!("not a {}", port.port_type),
                ));
            }
        }
    }
    None
}

fn bad_stops(insert: &str) -> Option<&'static str> {
    let bytes = insert.as_bytes();
    let mut open_defaults = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'$' | b'}') {
            i += 2;
            continue;
        }
        if bytes[i] == b'}' && open_defaults > 0 {
            open_defaults -= 1;
            i += 1;
            continue;
        }
        if bytes[i] != b'$' || i + 1 >= bytes.len() {
            i += 1;
            continue;
        }
        let braced = bytes[i + 1] == b'{';
        let mut j = i + if braced { 2 } else { 1 };
        if j >= bytes.len() || !bytes[j].is_ascii_digit() {
            if braced {
                return Some("\"${\" needs a stop number from 0 to 9");
            }
            i += 1;
            continue;
        }
        j += 1;
        if j < bytes.len() && bytes[j].is_ascii_digit() {
            return Some("stops run from $0 to $9");
        }
        if !braced {
            i = j;
            continue;
        }
        if j < bytes.len() && bytes[j] == b':' {
            open_defaults += 1;
            i = j + 1;
            continue;
        }
        if j >= bytes.len() || bytes[j] != b'}' {
            return Some("\"${\" has no closing \"}\"");
        }
        i = j + 1;
    }
    if open_defaults > 0 {
        return Some("\"${\" has no closing \"}\"");
    }
    None
}

fn bad_references(m: &Manifest) -> Option<ManifestProblem> {
    let declared = |cmd: &str| cmd.is_empty() || m.commands.iter().any(|c| c.id == cmd);
    let mut placed = HashSet::new();
    for (i, menu) in m.menus.iter().enumerate() {
        let at = format!("/contributes/menus/{i}/command");
        if !declared(&menu.command) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::UnknownCommand,
                at,
                menu.command.clone(),
            ));
        }
        if !placed.insert((menu.location, menu.command.as_str())) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::DuplicateId,
                at,
                menu.command.clone(),
            ));
        }
    }
    for (i, item) in m.status_items.iter().enumerate() {
        if !declared(&item.command) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::UnknownCommand,
                format!("/contributes/statusItems/{i}/command"),
                item.command.clone(),
            ));
        }
    }
    let mut keys = HashSet::new();
    for (i, kb) in m.keybindings.iter().enumerate() {
        let at = format!("/contributes/keybindings/{i}");
        if !declared(&kb.command) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::UnknownCommand,
                format!("{at}/command"),
                kb.command.clone(),
            ));
        }
        if !keys.insert(kb.key.as_str()) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::DuplicateKey,
                format!("{at}/key"),
                kb.key.clone(),
            ));
        }
    }
    None
}

fn repeated<'a, T, F>(items: &'a [T], at: &str, field: &str, key: F) -> Option<ManifestProblem>
where
    F: Fn(&'a T) -> &'a str,
{
    let mut seen = HashSet::new();
    for (i, item) in items.iter().enumerate() {
        let v = key(item);
        if !seen.insert(v) {
            return Some(ManifestProblem::new(
                ManifestProblemKind::DuplicateId,
                format!("{at}/{i}/{field}"),
                v,
            ));
        }
    }
    None
}

fn unknown_own_icon(contributes: Option<&Value>, m: &Manifest) -> Option<ManifestProblem> {
    let contributes = contributes?.as_object()?;
    for list_name in ["commands", "panels", "statusItems"] {
        let Some(items) = contributes.get(list_name).and_then(Value::as_array) else {
            continue;
        };
        for (i, item) in items.iter().enumerate() {
            if let Some(icon) = item.get("icon").and_then(Value::as_str)
                && let Some(own_id) = icon.strip_prefix("own:")
                && !m.icons.iter().any(|ic| ic.id == own_id)
            {
                return Some(ManifestProblem::new(
                    ManifestProblemKind::Schema,
                    format!("/contributes/{list_name}/{i}/icon"),
                    "names no icon in contributes.icons",
                ));
            }
        }
    }
    None
}

fn holds(object: Option<&Map<String, Value>>, key: &str) -> bool {
    object.and_then(|o| o.get(key)).is_some_and(|v| {
        !v.as_array().is_some_and(Vec::is_empty) && !v.as_object().is_some_and(Map::is_empty)
    })
}

fn code_without_main(json: &Value, m: &Manifest) -> Option<ManifestProblem> {
    if !m.data_only() {
        return None;
    }
    let schema = |at: String, detail: &str| {
        Some(ManifestProblem::new(
            ManifestProblemKind::Schema,
            at,
            detail,
        ))
    };
    let contributes = json.get("contributes").and_then(Value::as_object);
    let permissions = json.get("permissions").and_then(Value::as_object);
    let program_package = holds(contributes, "programs");
    let runs_none = if program_package {
        "needs code, and a package of programs runs none"
    } else {
        "needs code, and a data-only package runs none"
    };
    if m.tier.is_full_trust() {
        return schema(
            "/tier".to_owned(),
            "only a plugin with a Lua main can be unrestricted",
        );
    }
    for list in [
        "commands",
        "panels",
        "menus",
        "statusItems",
        "keybindings",
        "providers",
        "aiTools",
        "formats",
    ] {
        if holds(contributes, list) {
            return schema(format!("/contributes/{list}"), runs_none);
        }
    }
    for permission in ["background", "presence"] {
        if holds(permissions, permission) {
            return schema(format!("/permissions/{permission}"), runs_none);
        }
    }
    if program_package {
        if holds(contributes, "settings")
            && !holds(contributes, "languageServers")
            && !holds(contributes, "mcpServers")
        {
            return schema(
                "/contributes/settings".to_owned(),
                "a package of programs has settings only for its language servers and MCP servers",
            );
        }
        return None;
    }
    if holds(json.as_object(), "permissions") {
        return schema(
            "/permissions".to_owned(),
            "a data-only package asks for no permissions",
        );
    }
    if holds(contributes, "settings") {
        return schema(
            "/contributes/settings".to_owned(),
            "a data-only package has no settings",
        );
    }
    None
}

fn bad_default(setting: &Setting, index: usize) -> Option<ManifestProblem> {
    let fallback = setting.definition.get("default")?;
    let at = format!("/contributes/settings/{index}/default");
    if setting.setting_type == SettingType::List
        && fallback
            .as_array()
            .is_some_and(|a| a.len() > list_limit(setting))
    {
        return Some(ManifestProblem::new(
            ManifestProblemKind::BadDefault,
            at,
            "more than maxItems",
        ));
    }
    if setting.definition.get("options").is_some() && find_option(setting, fallback).is_none() {
        return Some(ManifestProblem::new(
            ManifestProblemKind::BadDefault,
            at,
            "not one of the options",
        ));
    }
    if let Some(num) = fallback.as_f64() {
        if setting
            .definition
            .get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|m| num < m)
        {
            return Some(ManifestProblem::new(
                ManifestProblemKind::BadDefault,
                at,
                "below the minimum",
            ));
        }
        if setting
            .definition
            .get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|m| num > m)
        {
            return Some(ManifestProblem::new(
                ManifestProblemKind::BadDefault,
                at,
                "above the maximum",
            ));
        }
    }
    None
}

pub fn read_permissions(permissions: &Value) -> Permissions {
    let mut out = Permissions::default();
    let Some(obj) = permissions.as_object() else {
        return out;
    };
    if let Some(s) = obj.get("documents.all").and_then(Value::as_str) {
        out.all_documents = Some(s.to_owned());
    }
    if let Some(net) = obj.get("network").and_then(Value::as_object) {
        if let Some(hosts) = net.get("hosts").and_then(Value::as_array) {
            for h in hosts {
                if let Some(s) = h.as_str() {
                    out.network_hosts.push(s.to_owned());
                }
            }
        }
        if let Some(r) = net.get("reason").and_then(Value::as_str) {
            out.network_reason = r.to_owned();
        }
    }
    if let Some(s) = obj.get("vcs.read").and_then(Value::as_str) {
        out.vcs_read = Some(s.to_owned());
    }
    if let Some(s) = obj.get("vcs.write").and_then(Value::as_str) {
        out.vcs_write = Some(s.to_owned());
    }
    if let Some(s) = obj.get("hosts").and_then(Value::as_str) {
        out.hosts = Some(s.to_owned());
    }
    if let Some(s) = obj.get("background").and_then(Value::as_str) {
        out.background = Some(s.to_owned());
    }
    if let Some(s) = obj.get("programs").and_then(Value::as_str) {
        out.programs = Some(s.to_owned());
    }
    if let Some(s) = obj.get("presence").and_then(Value::as_str) {
        out.presence = Some(s.to_owned());
    }
    if let Some(files) = obj.get("files").and_then(Value::as_array) {
        for f in files {
            if f.is_object() {
                out.files.push(FileGrantRequest {
                    id: str_field(f, "id"),
                    title: str_field(f, "title"),
                    writable: f.get("writable").and_then(Value::as_bool).unwrap_or(false),
                    reason: str_field(f, "reason"),
                });
            }
        }
    }
    out
}

pub fn parse_manifest(text: &str, host_api: i64) -> Result<Manifest, ManifestProblem> {
    let json: Value = serde_json::from_str(text)
        .map_err(|e| ManifestProblem::new(ManifestProblemKind::NotJson, "", e.to_string()))?;

    if let Some(api_num) = json.get("api").and_then(Value::as_i64)
        && api_num > host_api
    {
        return Err(ManifestProblem {
            kind: ManifestProblemKind::NeedsNewerApi,
            at: "/api".into(),
            detail: format!("needs API {api_num}"),
            needed_api: api_num,
            needed_hikari: None,
        });
    }

    if let Some(at) = restricted_qml(&json) {
        return Err(ManifestProblem::new(
            ManifestProblemKind::QmlNeedsFullTrust,
            at,
            "a custom panel needs full trust",
        ));
    }

    let schema = loaded_schema();
    if let Some(fail) = validate_schema(&schema.root, &json, &schema.defs) {
        return Err(ManifestProblem::new(
            ManifestProblemKind::Schema,
            fail.path,
            fail.detail,
        ));
    }

    let min_hikari = if let Some(spec) = json.get("hikari").and_then(Value::as_str) {
        let Some(parsed) = MinHikariVersion::parse_requirement(spec) else {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                "/hikari",
                "must be >=MAJOR.MINOR.PATCH with a stable version only",
            ));
        };
        Some(parsed)
    } else {
        None
    };

    let mut m = Manifest {
        id: str_field(&json, "id"),
        name: str_field(&json, "name"),
        english_name: str_field(&json, "name"),
        version: str_field(&json, "version"),
        api: json.get("api").and_then(Value::as_i64).unwrap_or(1),
        min_hikari,
        wasm: str_field(&json, "wasm"),
        tier: if str_field(&json, "tier") == "unrestricted" {
            TrustTier::Unrestricted
        } else {
            TrustTier::Restricted
        },
        authors: str_list(json.get("authors")),
        description: str_field(&json, "description"),
        license: str_field(&json, "license"),
        homepage: str_field(&json, "homepage"),
        summary: str_field(&json, "summary"),
        icon: str_field(&json, "icon"),
        ..Default::default()
    };

    if let Some(main) = json.get("main") {
        if let Some(s) = main.as_str() {
            m.main = s.to_owned();
        } else if let Some(prog) = main.get("program").and_then(Value::as_str) {
            m.main_program = prog.to_owned();
        }
    }

    if let Some(shots) = json.get("screenshots").and_then(Value::as_array) {
        for shot in shots {
            m.screenshots.push(Screenshot {
                path: str_field(shot, "path"),
                caption: str_field(shot, "caption"),
            });
        }
    }

    if let Some(key) = json.get("publicKey").and_then(Value::as_str) {
        let Some(parsed) = MinisignPublicKey::parse(key) else {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                "/publicKey",
                "not a minisign public key",
            ));
        };
        m.public_key = Some(parsed);
    }

    if let Some(perms) = json.get("permissions") {
        m.permissions = read_permissions(perms);
    }

    if let Some(contributes) = json.get("contributes") {
        if let Some(arr) = contributes.get("commands").and_then(Value::as_array) {
            for item in arr {
                m.commands.push(Command {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    icon: str_field(item, "icon"),
                    when: str_list(item.get("when")),
                    description: str_field(item, "description"),
                    palette: item.get("palette").and_then(Value::as_bool).unwrap_or(true),
                });
            }
        }
        if let Some(arr) = contributes.get("panels").and_then(Value::as_array) {
            for item in arr {
                let area = match str_field(item, "area").as_str() {
                    "left" => PanelArea::Left,
                    "bottom" => PanelArea::Bottom,
                    "top" => PanelArea::Top,
                    "center" => PanelArea::Center,
                    "floating" => PanelArea::Floating,
                    _ => PanelArea::Right,
                };
                m.panels.push(Panel {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    icon: str_field(item, "icon"),
                    area,
                    qml: str_field(item, "qml"),
                    entry: str_field(item, "entry"),
                });
            }
        }
        if let Some(arr) = contributes.get("menus").and_then(Value::as_array) {
            for item in arr {
                let location = match str_field(item, "location").as_str() {
                    "grid.context" => MenuLocation::Grid,
                    "lineEditor.context" => MenuLocation::LineEditor,
                    _ => MenuLocation::MenuBar,
                };
                m.menus.push(MenuPlacement {
                    command: str_field(item, "command"),
                    location,
                    group: str_field(item, "group"),
                });
            }
        }
        if let Some(arr) = contributes.get("statusItems").and_then(Value::as_array) {
            for item in arr {
                m.status_items.push(StatusItem {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    text: str_field(item, "text"),
                    icon: str_field(item, "icon"),
                    tooltip: str_field(item, "tooltip"),
                    command: str_field(item, "command"),
                });
            }
        }
        if let Some(arr) = contributes.get("keybindings").and_then(Value::as_array) {
            for item in arr {
                m.keybindings.push(Keybinding {
                    command: str_field(item, "command"),
                    key: str_field(item, "key"),
                });
            }
        }
        if let Some(arr) = contributes.get("settings").and_then(Value::as_array) {
            for s in arr {
                m.settings.push(Setting {
                    id: str_field(s, "id"),
                    title: str_field(s, "title"),
                    setting_type: setting_type_of(&str_field(s, "type")),
                    definition: s.clone(),
                });
            }
        }
        if let Some(arr) = contributes.get("nodes").and_then(Value::as_array) {
            for item in arr {
                let parse_ports = |key: &str| {
                    item.get(key)
                        .and_then(Value::as_array)
                        .map(|ports| {
                            ports
                                .iter()
                                .map(|p| NodePort {
                                    name: str_field(p, "name"),
                                    port_type: str_field(p, "type"),
                                    fallback: p.get("default").cloned().unwrap_or(Value::Null),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                };
                m.nodes.push(NodeContribution {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    summary: str_field(item, "summary"),
                    file: str_field(item, "file"),
                    inputs: parse_ports("inputs"),
                    outputs: parse_ports("outputs"),
                });
            }
        }
        if let Some(arr) = contributes.get("formats").and_then(Value::as_array) {
            for (i, item) in arr.iter().enumerate() {
                let imports = item.get("import").and_then(Value::as_bool).unwrap_or(false);
                let exports = item.get("export").and_then(Value::as_bool).unwrap_or(false);
                if !imports && !exports {
                    return Err(ManifestProblem::new(
                        ManifestProblemKind::Schema,
                        format!("/contributes/formats/{i}"),
                        "a format needs import, export, or both",
                    ));
                }
                m.formats.push(FormatContribution {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    extensions: str_list(item.get("extensions")),
                    imports,
                    exports,
                });
            }
        }
        if let Some(providers) = contributes.get("providers") {
            if let Some(comp) = providers.get("completion") {
                m.completion = Some(CompletionProvider {
                    triggers: str_list(comp.get("triggers")),
                    fields: provider_fields(comp),
                });
            }
            if let Some(hov) = providers.get("hover") {
                m.hover = Some(HoverProvider {
                    fields: provider_fields(hov),
                });
            }
        }
        let read_content_files = |key: &str| -> Vec<ContentFile> {
            contributes
                .get(key)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|item| ContentFile {
                            id: str_field(item, "id"),
                            title: str_field(item, "title"),
                            path: str_field(item, "path"),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        m.styles = read_content_files("styles");
        m.karaoke_presets = read_content_files("karaokePresets");
        m.graphs = read_content_files("graphs");
        m.layouts = read_content_files("layouts");
        if let Some(arr) = contributes.get("dictionaries").and_then(Value::as_array) {
            for item in arr {
                m.dictionaries.push(Dictionary {
                    language: str_field(item, "language"),
                    title: str_field(item, "title"),
                    aff: str_field(item, "aff"),
                    dic: str_field(item, "dic"),
                });
            }
        }
        if let Some(arr) = contributes.get("snippets").and_then(Value::as_array) {
            for item in arr {
                m.snippets.push(Snippet {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    prefix: str_field(item, "prefix"),
                    insert: str_field(item, "insert"),
                    description: str_field(item, "description"),
                });
            }
        }
        if let Some(arr) = contributes.get("themes").and_then(Value::as_array) {
            for item in arr {
                m.themes.push(ColourTheme {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    theme_type: str_field(item, "type"),
                    path: str_field(item, "path"),
                });
            }
        }
        if let Some(arr) = contributes.get("iconThemes").and_then(Value::as_array) {
            for item in arr {
                m.icon_themes.push(IconTheme {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    folder: str_field(item, "path"),
                });
            }
        }
        if let Some(arr) = contributes.get("icons").and_then(Value::as_array) {
            for item in arr {
                m.icons.push(OwnIcon {
                    id: str_field(item, "id"),
                    path: str_field(item, "path"),
                });
            }
        }
        if let Some(arr) = contributes.get("programs").and_then(Value::as_array) {
            for item in arr {
                let mut platforms = BTreeMap::new();
                if let Some(p_obj) = item.get("platforms").and_then(Value::as_object) {
                    for (plat, run) in p_obj {
                        let download = run.get("download").map(|d| ProgramDownload {
                            url: str_field(d, "url"),
                            sha256: str_field(d, "sha256"),
                            size: d.get("size").and_then(Value::as_i64).unwrap_or(0),
                            archive: str_field(d, "archive"),
                            entry: str_field(d, "entry"),
                        });
                        let mut env = Vec::new();
                        if let Some(e_obj) = run.get("env").and_then(Value::as_object) {
                            for (ek, ev) in e_obj {
                                if let Some(s) = ev.as_str() {
                                    env.push((ek.clone(), s.to_owned()));
                                }
                            }
                        }
                        platforms.insert(
                            plat.clone(),
                            ProgramRun {
                                path: str_field(run, "path"),
                                download,
                                args: str_list(run.get("args")),
                                env,
                            },
                        );
                    }
                }
                m.programs.push(Program {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    platforms,
                    network: item
                        .get("network")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    api: item.get("api").and_then(Value::as_bool).unwrap_or(false),
                    confinement: if str_field(item, "confinement") == "lowIntegrity" {
                        Confinement::LowIntegrity
                    } else {
                        Confinement::Container
                    },
                });
            }
        }
        if let Some(arr) = contributes.get("mcpServers").and_then(Value::as_array) {
            for item in arr {
                m.mcp_servers.push(McpServer {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    description: str_field(item, "description"),
                    program: str_field(item, "program"),
                });
            }
        }
        if let Some(arr) = contributes.get("aiTools").and_then(Value::as_array) {
            for item in arr {
                m.ai_tools.push(AiTool {
                    command: str_field(item, "command"),
                    description: str_field(item, "description"),
                    parameters: item
                        .get("parameters")
                        .cloned()
                        .unwrap_or_else(|| Value::Object(Map::new())),
                    result: item.get("result").cloned().unwrap_or(Value::Null),
                    read: str_field(item, "mark") == "read",
                });
            }
        }
        if let Some(arr) = contributes.get("languageServers").and_then(Value::as_array) {
            for item in arr {
                let lang = str_field(item, "languageId");
                m.language_servers.push(LanguageServer {
                    id: str_field(item, "id"),
                    title: str_field(item, "title"),
                    program: str_field(item, "program"),
                    scope: if str_field(item, "scope") == "line" {
                        LanguageServerScope::Line
                    } else {
                        LanguageServerScope::Document
                    },
                    fields: provider_fields(item),
                    tags: if str_field(item, "tags") == "keep" {
                        LanguageServerTags::Keep
                    } else {
                        LanguageServerTags::Blank
                    },
                    language_id: if lang.is_empty() {
                        "plaintext".into()
                    } else {
                        lang
                    },
                    initialization_options: item
                        .get("initializationOptions")
                        .cloned()
                        .unwrap_or(Value::Null),
                });
            }
        }
    }

    let checks: [Option<ManifestProblem>; 23] = [
        repeated(&m.permissions.files, "/permissions/files", "id", |x| &x.id),
        repeated(&m.commands, "/contributes/commands", "id", |x| &x.id),
        repeated(&m.panels, "/contributes/panels", "id", |x| &x.id),
        repeated(&m.settings, "/contributes/settings", "id", |x| &x.id),
        repeated(&m.nodes, "/contributes/nodes", "id", |x| &x.id),
        repeated(&m.status_items, "/contributes/statusItems", "id", |x| &x.id),
        bad_references(&m),
        repeated(&m.formats, "/contributes/formats", "id", |x| &x.id),
        repeated(&m.programs, "/contributes/programs", "id", |x| &x.id),
        repeated(&m.styles, "/contributes/styles", "id", |x| &x.id),
        repeated(
            &m.karaoke_presets,
            "/contributes/karaokePresets",
            "id",
            |x| &x.id,
        ),
        repeated(
            &m.dictionaries,
            "/contributes/dictionaries",
            "language",
            |x| &x.language,
        ),
        repeated(&m.graphs, "/contributes/graphs", "id", |x| &x.id),
        repeated(&m.layouts, "/contributes/layouts", "id", |x| &x.id),
        repeated(&m.snippets, "/contributes/snippets", "id", |x| &x.id),
        repeated(&m.mcp_servers, "/contributes/mcpServers", "id", |x| &x.id),
        repeated(&m.ai_tools, "/contributes/aiTools", "command", |x| {
            &x.command
        }),
        repeated(
            &m.language_servers,
            "/contributes/languageServers",
            "id",
            |x| &x.id,
        ),
        repeated(&m.themes, "/contributes/themes", "id", |x| &x.id),
        repeated(&m.icon_themes, "/contributes/iconThemes", "id", |x| &x.id),
        repeated(&m.icons, "/contributes/icons", "id", |x| &x.id),
        unknown_own_icon(json.get("contributes"), &m),
        code_without_main(&json, &m),
    ];
    if let Some(err) = checks.into_iter().flatten().next() {
        return Err(err);
    }

    for (i, f) in m.permissions.files.iter().enumerate() {
        if matches!(f.id.as_str(), "data" | "cache" | "project") {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                format!("/permissions/files/{i}/id"),
                format!("\u{201C}{}\u{201D} is a place every plugin has", f.id),
            ));
        }
    }

    for (i, setting) in m.settings.iter().enumerate() {
        if let Some(p) = bad_default(setting, i) {
            return Err(p);
        }
    }
    for (i, node) in m.nodes.iter().enumerate() {
        if let Some(p) = bad_node(node, i) {
            return Err(p);
        }
    }
    for (i, snippet) in m.snippets.iter().enumerate() {
        if let Some(why) = bad_stops(&snippet.insert) {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                format!("/contributes/snippets/{i}/insert"),
                why,
            ));
        }
    }

    if !m.programs.is_empty() && m.permissions.programs.is_none() {
        return Err(ManifestProblem::new(
            ManifestProblemKind::Schema,
            "/permissions/programs",
            "contributes.programs needs permissions.programs",
        ));
    }
    for (i, prog) in m.programs.iter().enumerate() {
        if prog.platforms.is_empty() {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                format!("/contributes/programs/{i}"),
                "needs at least one platform",
            ));
        }
        let at = format!("/contributes/programs/{i}/platforms/");
        for (plat, run) in &prog.platforms {
            if let Some(dl) = &run.download
                && dl.archive.is_empty() != dl.entry.is_empty()
            {
                return Err(ManifestProblem::new(
                    ManifestProblemKind::Schema,
                    format!("{at}{plat}/download"),
                    "archive and entry come together, or neither",
                ));
            }
            for (arg_i, arg) in run.args.iter().enumerate() {
                for s in &m.settings {
                    if s.secret() && arg.contains(&format!("${{setting:{}}}", s.id)) {
                        return Err(ManifestProblem::new(
                            ManifestProblemKind::Schema,
                            format!("{at}{plat}/args/{arg_i}"),
                            "a secret setting may be named in env only",
                        ));
                    }
                }
            }
        }
    }

    if !m.main_program.is_empty() {
        let Some(prog) = m.program(&m.main_program) else {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                "/main/program",
                "names no program in contributes.programs",
            ));
        };
        if !prog.api {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                "/main/program",
                "the main program needs \"api\": true",
            ));
        }
    }

    for (i, server) in m.mcp_servers.iter().enumerate() {
        let at = format!("/contributes/mcpServers/{i}/program");
        let Some(prog) = m.program(&server.program) else {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                at,
                "names no program in contributes.programs",
            ));
        };
        if prog.api {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                at,
                "an MCP server's program can't have \"api\": true",
            ));
        }
    }

    let empty_defs = Value::Object(Map::new());
    for (i, tool) in m.ai_tools.iter().enumerate() {
        let at = format!("/contributes/aiTools/{i}");
        if !m.commands.iter().any(|c| c.id == tool.command) {
            return Err(ManifestProblem::new(
                ManifestProblemKind::UnknownCommand,
                format!("{at}/command"),
                tool.command.clone(),
            ));
        }
        if let Some(why) = check_schema(&tool.parameters, &empty_defs) {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                format!("{at}/parameters"),
                why,
            ));
        }
        if !tool.result.is_null()
            && let Some(why) = check_schema(&tool.result, &empty_defs)
        {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                format!("{at}/result"),
                why,
            ));
        }
    }

    for (i, server) in m.language_servers.iter().enumerate() {
        let at = format!("/contributes/languageServers/{i}/program");
        let Some(prog) = m.program(&server.program) else {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                at,
                "names no program in contributes.programs",
            ));
        };
        if prog.api {
            return Err(ManifestProblem::new(
                ManifestProblemKind::Schema,
                at,
                "a language server's program can't have \"api\": true",
            ));
        }
    }

    Ok(m)
}

/// Parses a plugin manifest and refuses it if its `"hikari"` minimum version exceeds `app_version`.
pub fn parse_manifest_for_app(
    text: &str,
    host_api: i64,
    app_version: &str,
) -> Result<Manifest, ManifestProblem> {
    let manifest = parse_manifest(text, host_api)?;
    if let Some(min_ver) = manifest.min_hikari
        && !min_ver.satisfied_by(app_version)
    {
        return Err(ManifestProblem {
            kind: ManifestProblemKind::NeedsNewerHikari,
            at: "/hikari".into(),
            detail: format!("needs HikariSub {min_ver}"),
            needed_api: 0,
            needed_hikari: Some(min_ver),
        });
    }
    Ok(manifest)
}

pub fn permission_increase(current: &Manifest, next: &Manifest) -> PermissionIncrease {
    let mut more = PermissionIncrease {
        unrestricted: next.tier.is_full_trust() && !current.tier.is_full_trust(),
        all_documents: next.permissions.all_documents.is_some()
            && current.permissions.all_documents.is_none(),
        vcs_read: next.permissions.vcs_read.is_some() && current.permissions.vcs_read.is_none(),
        vcs_write: next.permissions.vcs_write.is_some() && current.permissions.vcs_write.is_none(),
        hosts: next.permissions.hosts.is_some() && current.permissions.hosts.is_none(),
        background: next.permissions.background.is_some()
            && current.permissions.background.is_none(),
        programs: next.permissions.programs.is_some() && current.permissions.programs.is_none(),
        presence: next.permissions.presence.is_some() && current.permissions.presence.is_none(),
        ..Default::default()
    };
    for prog in &next.programs {
        let prev = current.program(&prog.id);
        if prev.is_none_or(|p| {
            (prog.network && !p.network)
                || (prog.confinement == Confinement::LowIntegrity
                    && p.confinement != Confinement::LowIntegrity)
        }) {
            more.program_ids.push(prog.id.clone());
        }
    }
    for server in &next.mcp_servers {
        if !current.mcp_servers.iter().any(|s| s.id == server.id) {
            more.mcp_servers.push(server.id.clone());
        }
    }
    for host in &next.permissions.network_hosts {
        if !current.permissions.network_hosts.contains(host) {
            more.network_hosts.push(host.clone());
        }
    }
    for req in &next.permissions.files {
        let had = current.permissions.files.iter().find(|f| f.id == req.id);
        if had.is_none_or(|h| req.writable && !h.writable) {
            more.files.push(req.id.clone());
        }
    }
    more
}

struct Semver<'a> {
    core: [u64; 3],
    pre: Vec<&'a str>,
}

fn parse_semver(v: &str) -> Semver<'_> {
    let no_build = v.split('+').next().unwrap_or(v);
    let (core_s, pre_s) = match no_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (no_build, None),
    };
    let mut core = [0u64; 3];
    for (slot, part) in core.iter_mut().zip(core_s.split('.')) {
        *slot = part.parse().unwrap_or(0);
    }
    let pre = pre_s.map_or_else(Vec::new, |p| p.split('.').collect());
    Semver { core, pre }
}

fn cmp_pre_ident(a: &str, b: &str) -> std::cmp::Ordering {
    let a_num = a.parse::<u64>().ok();
    let b_num = b.parse::<u64>().ok();
    match (a_num, b_num) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let x = parse_semver(a);
    let y = parse_semver(b);
    let core_ord = x.core.cmp(&y.core);
    if !core_ord.is_eq() {
        return core_ord;
    }
    match (x.pre.is_empty(), y.pre.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => {
            for (ai, bi) in x.pre.iter().zip(y.pre.iter()) {
                let c = cmp_pre_ident(ai, bi);
                if !c.is_eq() {
                    return c;
                }
            }
            x.pre.len().cmp(&y.pre.len())
        }
    }
}

pub fn setting_refusal(setting: &Setting, value: &Value) -> Option<String> {
    let name = format!("\u{201C}{}\u{201D}", setting.id);
    match setting.setting_type {
        SettingType::Boolean => {
            if !value.is_boolean() {
                return Some(format!("{name} takes true or false"));
            }
        }
        SettingType::Integer => {
            if !(value.is_i64() || value.is_u64()) {
                return Some(format!("{name} takes a whole number"));
            }
        }
        SettingType::Number => {
            if !value.is_number() {
                return Some(format!("{name} takes a number"));
            }
        }
        SettingType::String | SettingType::Choice | SettingType::Secret => {
            if !value.is_string() {
                return Some(format!("{name} takes text"));
            }
        }
        SettingType::List => {
            let Some(arr) = value.as_array().filter(|a| a.iter().all(Value::is_string)) else {
                return Some(format!("{name} takes a list of text"));
            };
            let limit = list_limit(setting);
            if arr.len() > limit {
                return Some(format!("{name} takes at most {limit} items"));
            }
        }
    }
    if let Some(options) = setting.definition.get("options").and_then(Value::as_array)
        && find_option(setting, value).is_none()
    {
        let titles: Vec<&str> = options
            .iter()
            .filter_map(|o| o.get("title").and_then(Value::as_str))
            .collect();
        return Some(format!("{name} must be one of: {}", titles.join(", ")));
    }
    if let Some(num) = value.as_f64() {
        if let Some(min) = setting.definition.get("minimum")
            && min.as_f64().is_some_and(|m| num < m)
        {
            return Some(format!("{name} must be at least {min}"));
        }
        if let Some(max) = setting.definition.get("maximum")
            && max.as_f64().is_some_and(|m| num > m)
        {
            return Some(format!("{name} must be at most {max}"));
        }
    }
    None
}

pub fn setting_values(manifest: &Manifest, stored: &Value) -> Value {
    let mut out = Map::new();
    let stored_obj = stored.as_object();
    for setting in &manifest.settings {
        let candidate = if setting.secret() {
            None
        } else {
            stored_obj.and_then(|o| o.get(&setting.id))
        };
        let resolved = match candidate {
            Some(v) if setting_refusal(setting, v).is_none() => v.clone(),
            _ => setting.fallback(),
        };
        out.insert(setting.id.clone(), resolved);
    }
    Value::Object(out)
}
