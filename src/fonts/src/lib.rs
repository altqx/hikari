#![forbid(unsafe_code)]

pub mod catalogs;
pub mod collector;
pub mod faces;
pub mod filter;
pub mod fixture;
pub mod inspect;
pub mod matroska;
pub mod output;
mod own_fonts;
pub mod picker;
pub mod place;
pub mod service;
pub mod session;
pub mod sfnt;
pub mod subset;
pub mod suggest;
mod text_outline;

pub use catalogs::{
    Catalog, CatalogOrder, FontCatalogs, LoadAction, LoadChoice, RenameClash, compare_no_case,
    decode_catalog_bytes, font_catalogs_autosave_file, read_font_catalog_file, same_no_case,
    write_font_catalog_file,
};
pub use collector::{
    Block, BlockHeader, CollectedFile, CollectorAction, CollectorDocument, CollectorOutput,
    CollectorResult, CollectorReview, FileReader, FontCollector, FontDiffItem, FontDiffKind, Note,
    NoteKind, ReimportStatus, RendererFile, Scan, Tag, UsedFace, UsedFaceStatus, Variant,
    parse_tags, scan, variant_key,
};
pub use faces::{
    CachedTextMeasurePort, FontFacePreview, FontFaces, FontPreviewSource, SfntGlyphOutlinePort,
    reload_subtitle_fonts, subtitle_fonts_generation,
};
pub use filter::FontFamilyFilter;
pub use fixture::{FixturePlacement, owns_placed_fixture, place_fixture_file, remove_fixture_file};
pub use inspect::{
    CoverageCheck, FaceTraits, FontCategory, SCRIPT_PROBES, VariableAxis, canonical_script_name,
    check_chars_coverage, detect_char_script, infer_traits_from_name, inspect_face_traits,
    is_font_extension, script_sample_chars, supported_scripts,
};
pub use matroska::{
    MatroskaAttachmentInput, MatroskaFont, MatroskaFontTab, MatroskaFontTabStatus,
    MatroskaFontsSaved, fonts_from_mkv_enabled, fonts_of_video, is_font_mimetype, is_mkv_extension,
    matroska_fonts, matroska_fonts_from_attachments, read_matroska_font_tabs, save_matroska_fonts,
    usable_matroska_fonts,
};
pub use output::{
    FolderCollectorOutput, INCOMPLETE_LABEL, ZipCollectorOutput, existing_files, is_taken,
};
pub use own_fonts::OwnFonts;
pub use picker::{
    ExternalFontsLoad, FamilyCheck, FontFamilies, FontListPlatform, PickerResolution,
    PickerResolutionKind, catalog_choices, catalog_list_partial_index, catalog_view, family_check,
    filter_characters, font_list_name_index, font_list_partial_index, listed_family,
    load_external_fonts, picker_resolution,
};
pub use place::{CollectorPlace, PlaceProblem, archive_path};
pub use service::{
    CollectedFont, FaceListProgress, FontAttachment, FontCollection, FontError, FontReport,
    FontRequest, FontServiceEnvironment, FontServicePort, MAX_FONT_FILE_BYTES, NameMatch,
    ReimportCheck, RequestReport, ResolvedFace, SelectionStage, SystemFace, fallback_faces,
    read_font_file,
};
pub use session::{SessionFonts, memory_fonts, sha256_bytes, sha256_hex};
pub use sfnt::{
    FontParseError, external_faces, face_covers_all, font_names, has_glyph, has_symbol_cmap,
    measure_face_extents, read_face_names, try_external_faces,
};
pub use suggest::{
    FontMatchKind, FontSuggestion, canonical_equivalents, normalize_family_key, stem_family_tokens,
    suggest_installed_equivalents,
};
pub use text_outline::{FaceBytes, outline_face_text};
