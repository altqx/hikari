#![forbid(unsafe_code)]

pub mod catalog_bar_view;
mod catalog_notices;
pub mod catalog_window;
pub mod catalog_window_view;
pub mod catalogs;
pub mod collector;
mod collector_log;
pub mod collector_view;
mod folder_watch;
pub mod from_subtitles_view;
pub mod picker;
mod project_fonts;
mod tiered_catalogs;
mod video_fonts;
mod widgets;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Global, Subscription};
use hikari_fonts::{
    FontAttachment, FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
    FontServicePort, NameMatch, ReimportCheck, RequestReport, ResolvedFace, SelectionStage,
    SystemFace,
};
use hikari_seams::FontResolver;
use hikari_shell::font_checks::{FontFamiliesWanted, FontFamilyChecks, FontFamilyChecksHandle};
use hikari_shell::font_scan::FontScanHandle;
use hikari_shell::{
    CommandRegistry, EditboxSelection, I18nHandle, MediaSessionHandle, Need, ServiceRegistryGlobal,
    SettingsHandle, WorkspaceHandle, editbox_selection,
};
use hikari_subtitle::{AttachmentKind, Document, DocumentParts, Record, SharedLine};

pub use catalog_bar_view::FontCatalogBarView;
pub use catalog_window::{CatalogWindowNotice, FontCatalogWindowState, FontsFromSubtitlesState};
pub use catalog_window_view::{
    FONT_CATALOGS_DIALOG_ID, FontCatalogWindowView, open_font_catalogs, start_new_font_catalog,
};
pub use catalogs::{
    CatalogAutosaveState, CatalogLoadClash, CatalogLoadCounts, CatalogLoadPreview, FolderFonts,
    FontCatalogsEntity, FontCatalogsEvent, FontCatalogsSettings, FontsFromSubtitlesOutcome,
};
pub use collector::{
    CollectorConflict, CollectorRowState, CollectorRowView, CollectorStage, CollectorStop,
    FontCollectorEntity, FontCollectorEvent, GLOBAL_OPEN_FONT_COLLECTOR, OtherVideoRenderer,
};
pub use collector_view::{FONT_COLLECTOR_DIALOG_ID, FontCollectorView, open_font_collector};
pub use from_subtitles_view::{
    FONTS_FROM_SUBTITLES_DIALOG_ID, FontsFromSubtitlesView, open_fonts_from_subtitles,
};
pub use picker::{
    FONT_PICKER_DIALOG_ID, FontPickerEvent, FontPickerSampleSource, FontPickerState,
    FontPickerView, open_font_picker,
};
pub use tiered_catalogs::{CatalogClash, CatalogKey, CatalogRow};

pub const EDITBOX_CHANGE_FONT: &str = "EDITBOX_CHANGE_FONT";

const MAX_DECODED_ATTACHMENTS: usize = 256;
const MAX_DECODED_ATTACHMENT_BYTES: usize = 64 * 1024 * 1024;

/// Process-wide [`FontServicePort`] provided by L4 (`hikari-app`) or test harnesses.
pub struct FontServiceGlobal(pub Arc<dyn FontServicePort>);

impl Global for FontServiceGlobal {}

/// App-wide handle to the live [`FontCatalogsEntity`].
pub struct FontCatalogsHandle(pub Entity<FontCatalogsEntity>);

impl Global for FontCatalogsHandle {}

/// App-wide handle to the live [`FontCollectorEntity`].
pub struct FontCollectorHandle(pub Entity<FontCollectorEntity>);

impl Global for FontCollectorHandle {}

/// App-wide handle to the Choose font [`FontPickerState`].
pub struct FontPickerHandle(pub Entity<FontPickerState>);

impl Global for FontPickerHandle {}

/// App-wide handle to the Manage font catalogues [`FontCatalogWindowState`].
pub struct FontCatalogWindowHandle(pub Entity<FontCatalogWindowState>);

impl Global for FontCatalogWindowHandle {}

/// App-wide handle to the Add fonts from subtitles [`FontsFromSubtitlesState`].
pub struct FontsFromSubtitlesHandle(pub Entity<FontsFromSubtitlesState>);

impl Global for FontsFromSubtitlesHandle {}

/// Holds live settings/workspace subscriptions owned by `hikari-fonts-ui`.
pub struct FontsUiSubscriptions(#[allow(dead_code)] Vec<Subscription>);

impl Global for FontsUiSubscriptions {}

/// Lightweight L3 fallback [`FontServicePort`] delegating face enumeration to `hikari_seams::FontResolver`.
pub struct FallbackFontService {
    resolver: Arc<dyn FontResolver>,
}

impl FallbackFontService {
    pub fn new(resolver: Arc<dyn FontResolver>) -> Self {
        Self { resolver }
    }
}

impl FontServicePort for FallbackFontService {
    fn resolve(
        &self,
        _environment: &FontServiceEnvironment,
        requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        let faces = self.resolver.list_faces();
        let mut resolved_faces = Vec::new();
        let mut reports = Vec::with_capacity(requests.len());
        for req in requests {
            let want = req.family.to_lowercase();
            let found = faces.iter().find(|f| f.family.to_lowercase() == want);
            match found {
                Some(face) => {
                    let idx = resolved_faces.len();
                    resolved_faces.push(ResolvedFace {
                        stage: SelectionStage::Requested,
                        requested_family: req.family.clone(),
                        bold: if req.bold { 700 } else { 400 },
                        italic: i32::from(req.italic),
                        face_index: i64::from(face.face_index),
                        family_names: vec![face.family.clone()],
                        name_match: NameMatch::Family,
                        path: face
                            .path
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        emboldened: req.bold && face.weight < 600,
                        italicized: req.italic && !face.italic,
                        ..ResolvedFace::default()
                    });
                    reports.push(RequestReport {
                        request: req.clone(),
                        faces: vec![idx],
                        requested_family_found: true,
                        substituted: false,
                        fallback_used: false,
                        missing_glyphs: Vec::new(),
                    });
                }
                None => {
                    reports.push(RequestReport {
                        request: req.clone(),
                        ..RequestReport::default()
                    });
                }
            }
        }
        Ok(FontReport {
            faces: resolved_faces,
            requests: reports,
            ..FontReport::default()
        })
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        self.resolver
            .list_faces()
            .into_iter()
            .map(|face| SystemFace {
                families: vec![face.family.clone()],
                listed_family: face.family,
                style: face.style,
                path: face
                    .path
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                index: face.face_index as i32,
                weight: i32::from(face.weight),
                italic: face.italic,
                ..SystemFace::default()
            })
            .collect()
    }

    fn picker_faces(&self, environment: &FontServiceEnvironment) -> Vec<SystemFace> {
        let mut out = if environment.system_fonts {
            self.system_faces()
        } else {
            Vec::new()
        };
        for ext in &environment.external_fonts {
            out.extend(hikari_fonts::external_faces(ext));
        }
        for att in &environment.attachments {
            out.extend(hikari_fonts::external_faces(att));
        }
        out
    }

    fn faces_cover(
        &self,
        faces: &[SystemFace],
        environment: &FontServiceEnvironment,
        characters: &[char],
    ) -> Vec<bool> {
        faces
            .iter()
            .map(|face| {
                if !face.external_file.is_empty()
                    && let Some(ext) = environment
                        .external_fonts
                        .iter()
                        .chain(environment.attachments.iter())
                        .find(|f| f.name == face.external_file)
                {
                    return hikari_fonts::face_covers_all(
                        &ext.bytes,
                        face.index.max(0) as u32,
                        characters,
                    );
                }
                true
            })
            .collect()
    }

    fn collect(
        &self,
        _script: &[u8],
        _environment: &FontServiceEnvironment,
        _cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        _collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        Err(FontError::RendererUnavailable)
    }
}

/// Decodes embedded ASS `[Fonts]` attachments from parsed document sections.
pub fn decode_document_font_attachments(parts: &DocumentParts<SharedLine>) -> Vec<FontAttachment> {
    let mut out = Vec::new();
    let mut in_fonts = false;
    let mut current_name: Option<String> = None;
    let mut encoded = Vec::<u8>::new();

    let flush = |name: &mut Option<String>, buf: &mut Vec<u8>, dest: &mut Vec<FontAttachment>| {
        if let Some(font_name) = name.take()
            && dest.len() < MAX_DECODED_ATTACHMENTS
        {
            let decoded = decode_ass_uuencode(buf, MAX_DECODED_ATTACHMENT_BYTES);
            dest.push(FontAttachment {
                name: font_name,
                bytes: Arc::from(decoded),
            });
        }
        buf.clear();
    };

    for section in &parts.sections {
        if let Some(kind) = AttachmentKind::of_section(section.kind) {
            if kind == AttachmentKind::Font {
                in_fonts = true;
            } else {
                flush(&mut current_name, &mut encoded, &mut out);
                in_fonts = false;
            }
        } else if !section.continues_attachment() {
            flush(&mut current_name, &mut encoded, &mut out);
            in_fonts = false;
        }
        if !in_fonts {
            continue;
        }

        if section.continues_attachment() && current_name.is_some() {
            append_uu_line(&section.header, &mut encoded);
        }

        for record in section.records.iter() {
            let line = match record {
                Record::Opaque(op) => {
                    if let Some(ins) = op.inserted.as_deref() {
                        ins
                    } else {
                        parts
                            .source
                            .get(op.span.offset..op.span.offset + op.span.length)
                            .unwrap_or(&[])
                    }
                }
                _ => continue,
            };
            let trimmed = trim_ascii_whitespace(line);
            if let Some(rest) = strip_ascii_prefix_ignore_case(trimmed, b"fontname:") {
                flush(&mut current_name, &mut encoded, &mut out);
                let name = String::from_utf8_lossy(trim_ascii_whitespace(rest)).into_owned();
                if !name.is_empty() {
                    current_name = Some(name);
                }
            } else if current_name.is_some() && !trimmed.is_empty() {
                append_uu_line(trimmed, &mut encoded);
            }
        }
    }
    flush(&mut current_name, &mut encoded, &mut out);
    out
}

/// Decodes ASS `[Fonts]` attachments while also returning the exact names of all `[Fonts]` entries.
pub fn document_font_attachment_names(parts: &DocumentParts<SharedLine>) -> Vec<String> {
    decode_document_font_attachments(parts)
        .into_iter()
        .map(|a| a.name)
        .collect()
}

fn trim_ascii_whitespace(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

fn strip_ascii_prefix_ignore_case<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if bytes.len() < prefix.len() {
        return None;
    }
    if bytes[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&bytes[prefix.len()..])
    } else {
        None
    }
}

fn append_uu_line(line: &[u8], out: &mut Vec<u8>) {
    let max_encoded = (MAX_DECODED_ATTACHMENT_BYTES / 3) * 4 + 4;
    for &b in line {
        if out.len() >= max_encoded {
            break;
        }
        if (33..=96).contains(&b) {
            out.push(b);
        }
    }
}

fn decode_ass_uuencode(encoded: &[u8], max_bytes: usize) -> Vec<u8> {
    let estimated = ((encoded.len() / 4) * 3 + 3).min(max_bytes);
    let mut out = Vec::with_capacity(estimated);
    let (chunks, rem) = encoded.as_chunks::<4>();
    for chunk in chunks {
        if out.len() + 3 > max_bytes {
            break;
        }
        let a = chunk[0].wrapping_sub(33);
        let b = chunk[1].wrapping_sub(33);
        let c = chunk[2].wrapping_sub(33);
        let d = chunk[3].wrapping_sub(33);
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        out.push((c << 6) | d);
    }
    if rem.len() >= 2 && out.len() < max_bytes {
        let a = rem[0].wrapping_sub(33);
        let b = rem[1].wrapping_sub(33);
        out.push((a << 2) | (b >> 4));
        if rem.len() == 3 && out.len() < max_bytes {
            let c = rem[2].wrapping_sub(33);
            out.push((b << 4) | (c >> 2));
        }
    }
    out
}

/// Checks whether a parsed document uses the ASS format (which supports `[Fonts]` attachments).
pub fn is_ass_document(parts: &DocumentParts<SharedLine>) -> bool {
    parts.format == hikari_subtitle::SubtitleFormat::Ass
}

/// Returns the default ASS font values from the `[V4+ Styles]` entry matching `style_name`.
pub fn style_font_values(
    doc: &Document<SharedLine>,
    style_name: &str,
) -> hikari_editor_core::FontValues {
    for style in hikari_editor_core::decode_styles(doc) {
        if style.name == style_name {
            return hikari_editor_core::FontValues {
                name: hikari_editor_core::to_utf16(&style.fontname),
                size: hikari_editor_core::to_utf16(&style.fontsize),
                bold: style.bold,
                italic: style.italic,
                underline: style.underline,
                strike_out: style.strike_out,
            };
        }
    }
    hikari_editor_core::default_font_values()
}

fn editbox_selection_from_args(args: &serde_json::Value) -> Option<EditboxSelection> {
    let offset = |key: &str| {
        args.get(key)?
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
    };
    Some(EditboxSelection {
        start_utf16: offset("start")?,
        end_utf16: offset("end")?,
        tags_hidden: args
            .get("tagsHidden")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    })
}

fn answer_family_checks(catalogs: &Entity<FontCatalogsEntity>, cx: &mut App) -> Vec<Subscription> {
    let checks = cx.new(|_| FontFamilyChecks::default());
    cx.set_global(FontFamilyChecksHandle(checks.clone()));
    let asked = catalogs.clone();
    let wanted = cx.subscribe(&checks, move |checks, _: &FontFamiliesWanted, cx| {
        let families = checks.update(cx, |checks, _| checks.take_wanted());
        if !families.is_empty() {
            asked.update(cx, |catalogs, cx| catalogs.check_families(families, cx));
        }
    });
    let answers = cx.subscribe(catalogs, move |_, event: &FontCatalogsEvent, cx| {
        checks.update(cx, |checks, cx| match event {
            FontCatalogsEvent::FontsChanged(_) => checks.recheck(cx),
            FontCatalogsEvent::FamiliesChecked { results, .. } => checks.answer(
                results.iter().map(|(family, check)| {
                    let substitute = (!check.installed).then(|| check.shown_in.clone());
                    (family.clone(), substitute)
                }),
                cx,
            ),
            _ => {}
        });
    });
    vec![wanted, answers]
}

fn show_font_scan(catalogs: &Entity<FontCatalogsEntity>, cx: &mut App) -> Subscription {
    let shown = cx.new(|cx| catalogs.read(cx).scan());
    cx.set_global(FontScanHandle(shown.clone()));
    cx.observe(catalogs, move |catalogs, cx| {
        let scan = catalogs.read(cx).scan();
        if *shown.read(cx) != scan {
            shown.update(cx, |shown, cx| {
                *shown = scan;
                cx.notify();
            });
        }
    })
}

/// Installs [`FontServiceGlobal`], [`FontCatalogsHandle`], [`FontCollectorHandle`], and commands.
pub fn register_fonts_ui(
    cx: &mut App,
    service: Option<Arc<dyn FontServicePort>>,
    catalog_dir: Option<PathBuf>,
) {
    let resolved_service: Arc<dyn FontServicePort> = match service {
        Some(svc) => svc,
        None => {
            let resolver = cx
                .try_global::<ServiceRegistryGlobal>()
                .map(|g| Arc::clone(g.0.font_resolver()))
                .unwrap_or_else(|| Arc::new(hikari_seams::NoopFontResolver));
            Arc::new(FallbackFontService::new(resolver))
        }
    };
    cx.set_global(FontServiceGlobal(Arc::clone(&resolved_service)));

    let settings = cx.try_global::<SettingsHandle>().map(|g| g.0.clone());
    let i18n = cx.try_global::<I18nHandle>().map(|g| g.0.clone());
    let workspace = cx.try_global::<WorkspaceHandle>().map(|g| g.0.clone());
    let media = cx.try_global::<MediaSessionHandle>().map(|g| g.0.clone());

    let dir = catalog_dir.unwrap_or_else(|| {
        settings
            .as_ref()
            .and_then(|s| {
                s.read(cx)
                    .file_store()
                    .map(|fs| fs.files().folder().join("catalogs"))
            })
            .unwrap_or_else(|| std::env::temp_dir().join("hikari-font-catalogs"))
    });

    let catalogs = cx.new(|cx| {
        FontCatalogsEntity::new(
            dir,
            Arc::clone(&resolved_service),
            settings.clone(),
            i18n.clone(),
            workspace.clone(),
            cx,
        )
    });
    cx.set_global(FontCatalogsHandle(catalogs.clone()));
    catalog_bar_view::register_catalog_bar_provider(cx);

    let collector = cx.new(|cx| {
        FontCollectorEntity::new(
            resolved_service,
            catalogs.clone(),
            settings.clone(),
            i18n.clone(),
            workspace.clone(),
            media.clone(),
            cx,
        )
    });
    cx.observe(&collector, |_, cx| collector_view::refresh_run_card(cx))
        .detach();
    cx.set_global(FontCollectorHandle(collector.clone()));

    let picker =
        cx.new(|cx| FontPickerState::new(catalogs.clone(), workspace.clone(), i18n.clone(), cx));
    cx.set_global(FontPickerHandle(picker));
    let catalog_window =
        cx.new(|cx| FontCatalogWindowState::new(catalogs.clone(), i18n.clone(), cx));
    cx.set_global(FontCatalogWindowHandle(catalog_window));
    let from_subtitles = cx.new(|_| FontsFromSubtitlesState::new(catalogs.clone(), i18n.clone()));
    cx.set_global(FontsFromSubtitlesHandle(from_subtitles));
    let mut subscriptions = answer_family_checks(&catalogs, cx);
    subscriptions.push(show_font_scan(&catalogs, cx));
    cx.set_global(FontsUiSubscriptions(subscriptions));

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(GLOBAL_OPEN_FONT_COLLECTOR, move |_, _, cx| {
                open_font_collector(cx);
                Ok(Default::default())
            });
            registry.set_needs(GLOBAL_OPEN_FONT_COLLECTOR, &[Need::AssDocument]);
            registry.register_handler(EDITBOX_CHANGE_FONT, move |args, _, cx| {
                let selection = editbox_selection_from_args(args).or_else(|| editbox_selection(cx));
                Ok(serde_json::json!({ "opened": open_font_picker(selection, cx) }))
            });
        });
    }
}
