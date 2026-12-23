#![forbid(unsafe_code)]

mod ass;
mod export;
mod flat;
pub mod srv3;
pub mod srv3_options;
mod ttml;

pub use export::{
    ExportFormat, ExportLineNote, ExportLoss, ExportOptions, ExportResult, TextLayout, TtmlProfile,
    export_document,
};
pub use srv3::{ass_from_srv3, is_srv3_extension, srv3_from_ass, srv3_import_hook};
pub use srv3_options::{
    SRV3_BEVEL, SRV3_GLOW, SRV3_HARD_SHADOW, SRV3_SOFT_SHADOW, Srv3StyleOptions,
    is_srv3_built_in_style, set_srv3_style_options, srv3_default_options, srv3_style_options,
};
