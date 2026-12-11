#![forbid(unsafe_code)]

//! L0 plugin protocol crate shared by `hikari-plugin-host`, `hikari-api`, `hikari-plugin-runtime`,
//! `hikari-plugins-panel`, and `hikari-webview-core`.

pub mod asset;
pub mod conditions;
pub mod grants;
pub mod install_link;
pub mod manifest;
pub mod project_plugins;
pub mod registry;
pub mod rpc;
pub mod schema;
pub mod surface;
pub mod text;
pub mod wire;

pub use asset::{
    AssetError, PLUGIN_CSP, ResolvedAsset, is_same_origin_navigation, mime_for_path,
    plugin_origin_url, resolve_plugin_asset,
};
pub use conditions::{ConditionFacts, failing_condition};
pub use grants::{
    FileGrant, FolderEntries, FolderEntry, FolderGrant, GrantScope, GrantSet, GrantStore,
    excluded_path, folder_entries, glob_matches, path_inside,
};
pub use install_link::{install_link_id, is_plugin_id};
pub use manifest::{
    AiTool, ColourTheme, Command, CompletionProvider, Confinement, ContentFile, DEFAULT_PANEL_ICON,
    Dictionary, FileGrantRequest, FormatContribution, HoverProvider, IconTheme, Keybinding,
    LanguageServer, LanguageServerScope, LanguageServerTags, MANIFEST_NAME, Manifest,
    ManifestProblem, ManifestProblemKind, McpServer, MenuLocation, MenuPlacement, MinHikariVersion,
    MinisignPublicKey, NodeContribution, NodePort, OwnIcon, Panel, PanelArea, PanelIcon,
    PermissionIncrease, Permissions, Program, ProgramDownload, ProgramRun, Screenshot, Setting,
    SettingType, Snippet, StatusItem, Tier, TrustTier, WebViewPanelSpec, compare_versions,
    effective_min_hikari, manifest_schema, minimum_version_for_api, parse_manifest,
    parse_manifest_for_app, permission_increase, read_permissions, setting_refusal, setting_values,
};
pub use project_plugins::{
    ProjectPlugins, missing_plugins, plugin_on, plugin_runs_anywhere, project_settings, projectable,
};
pub use registry::{
    DEV_PREFIX, FolderGrantRecord, InstalledPlugin, REGISTRY_FORMAT, Registry, Revoked, Source,
    dev_key, load_registry, save_registry,
};
pub use rpc::{
    PluginApiBridge, PluginLifecycleEvent, PluginPanelMessage, PluginRpcError, RpcRequest,
    RpcResponse, check_rpc_grant,
};
pub use schema::{SchemaFailure, check_schema, validate_schema};
pub use surface::{
    FlatMenuItem, FlatWidgetKind, FlatWidgetNode, FlatWidgetTree, MAX_DEPTH, MAX_DRAW_OPS,
    MAX_NODES, MAX_ROWS, WidgetTreeError, dialog_problem, input_values, is_ass_colour,
    panel_tree_problem, validate_flat_widget_tree,
};
pub use text::{
    Catalog, MAX_CATALOG_BYTES, catalog_files, catalog_in_dir, catalog_in_files, localize,
    localize_in, localized, merge_catalog, missing_text, text_key,
};
pub use wire::{
    HostReply, HostRequest, PROTOCOL_VERSION, ServiceCall, ServiceReply, encode_cancel_frame,
    encode_reply_frame, encode_request_frame,
};

pub const WIT_SOURCE: &str = include_str!("../wit/hikari-plugin.wit");
