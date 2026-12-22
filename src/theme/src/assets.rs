use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use gpui::{AssetSource, Result, SharedString};

use crate::parse::builtin_json;
use crate::tokens::BuiltinTheme;

include!(concat!(env!("OUT_DIR"), "/bundled_icons.rs"));

/// Metadata for one icon role from `assets/icons/manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconMetadata {
    pub role: String,
    pub label: String,
    pub accent: bool,
    pub mirror: bool,
    /// The bundled drawing for large sizes, such as `32/styles`, when the role has one.
    pub size32: Option<String>,
}

/// Icons shown at 1.5 times the 16 px grid or more use their 32 px drawing.
const LARGE_ICON_MIN_PX: f32 = 24.0;

/// Parsed icon catalog loaded from `assets/icons/manifest.json`.
pub struct IconManifest {
    roles: Vec<String>,
    entries: HashMap<String, IconMetadata>,
}

static ICON_MANIFEST: LazyLock<IconManifest> = LazyLock::new(|| {
    let parsed: serde_json::Value =
        serde_json::from_slice(BUNDLED_ICON_MANIFEST).expect("valid bundled icons/manifest.json");
    let mut roles = Vec::new();
    let mut entries = HashMap::new();
    if let Some(icons) = parsed.get("icons").and_then(|v| v.as_array()) {
        roles.reserve(icons.len());
        entries.reserve(icons.len());
        for icon in icons {
            let Some(obj) = icon.as_object() else {
                continue;
            };
            let Some(role) = obj.get("role").and_then(|v| v.as_str()) else {
                continue;
            };
            let label = obj
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let accent = obj.get("accent").and_then(|v| v.as_bool()).unwrap_or(false);
            let mirror = obj.get("mirror").and_then(|v| v.as_bool()).unwrap_or(false);
            let size32 = obj
                .get("size32")
                .and_then(|v| v.as_str())
                .and_then(|file| file.strip_suffix(".svg"))
                .map(str::to_string);
            roles.push(role.to_string());
            entries.insert(
                role.to_string(),
                IconMetadata {
                    role: role.to_string(),
                    label,
                    accent,
                    mirror,
                    size32,
                },
            );
        }
    }
    IconManifest { roles, entries }
});

impl IconManifest {
    pub fn global() -> &'static Self {
        &ICON_MANIFEST
    }

    pub fn roles(&self) -> &[String] {
        &self.roles
    }

    pub fn get(&self, role: &str) -> Option<&IconMetadata> {
        self.entries.get(role)
    }

    pub fn exists(&self, role: &str) -> bool {
        self.entries.contains_key(role)
    }

    pub fn mirrors(&self, role: &str) -> bool {
        self.entries.get(role).is_some_and(|meta| meta.mirror)
    }

    /// The bundled drawing of `role` for an icon `logical_px` wide, before display scaling.
    pub fn drawing<'a>(&'a self, role: &'a str, logical_px: f32) -> &'a str {
        self.entries
            .get(role)
            .filter(|_| logical_px >= LARGE_ICON_MIN_PX)
            .and_then(|meta| meta.size32.as_deref())
            .unwrap_or(role)
    }

    pub fn label(&self, role: &str) -> Option<&str> {
        self.entries.get(role).map(|meta| meta.label.as_str())
    }
}

/// Raw SVG bytes for a built-in HikariSub icon role, looked up with zero allocation.
pub fn bundled_icon_svg(role: &str) -> Option<&'static [u8]> {
    BUNDLED_ICONS
        .binary_search_by_key(&role, |(name, _)| *name)
        .ok()
        .map(|idx| BUNDLED_ICONS[idx].1)
}

/// GPUI [`AssetSource`] serving HikariSub's bundled icons, built-in themes, and
/// `gpui-component`'s default Lucide icon set.
#[derive(Debug, Clone, Copy, Default)]
pub struct HikariAssets;

impl AssetSource for HikariAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.is_empty() {
            return Ok(None);
        }
        if path == "hikari/icons/manifest.json" {
            return Ok(Some(Cow::Borrowed(BUNDLED_ICON_MANIFEST)));
        }
        if let Some(role) = path
            .strip_prefix("hikari/icons/")
            .and_then(|rest| rest.strip_suffix(".svg"))
        {
            return Ok(bundled_icon_svg(role).map(Cow::Borrowed));
        }
        if let Some(id) = path
            .strip_prefix("themes/")
            .and_then(|rest| rest.strip_suffix(".json"))
        {
            return Ok(BuiltinTheme::from_id(id).map(|b| Cow::Borrowed(builtin_json(b).as_bytes())));
        }
        if let Ok(Some(bytes)) = gpui_kit_assets::Assets.load(path) {
            return Ok(Some(bytes));
        }
        if let Some(role) = path
            .strip_prefix("icons/")
            .and_then(|rest| rest.strip_suffix(".svg"))
            && let Some(bytes) = bundled_icon_svg(role)
        {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut results = BTreeSet::new();

        if "hikari/icons/manifest.json".starts_with(path) {
            results.insert("hikari/icons/manifest.json".to_string());
        }
        for &(role, _) in BUNDLED_ICONS {
            let full = format!("hikari/icons/{role}.svg");
            if full.starts_with(path) {
                results.insert(full);
            }
        }
        for builtin in BuiltinTheme::ALL {
            let full = format!("themes/{}.json", builtin.id());
            if full.starts_with(path) {
                results.insert(full);
            }
        }
        if let Ok(kit_items) = gpui_kit_assets::Assets.list(path) {
            for item in kit_items {
                results.insert(item.to_string());
            }
        }

        Ok(results.into_iter().map(SharedString::from).collect())
    }
}
