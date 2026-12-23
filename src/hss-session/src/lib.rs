#![forbid(unsafe_code)]

mod attachments;
mod bake;
mod binding;
mod blocks;
mod convert;
mod draft;
mod edit;
mod effects;
mod fs_includes;
mod generated;
mod includes;
mod info;
mod line_details;
mod line_kinds;
mod media;
mod moved;
mod new_file;
mod project;
mod reconcile;
mod rows;
mod save_as;
mod shown_script;
mod slow;
mod styles;
mod tool_info;

pub use attachments::{AddedFile, MissingFile, NameOnDisk};
pub use bake::{
    Baked, GeneratedEditError, bake, bake_all, remove_effects, reroll, reroll_all, update_rules,
};
pub use binding::{
    HssBinding, HssSave, HssSaveRefusal, IncludeProblem, IncludeSource, MovedPaths,
    UnsupportedEdit, open_hss, open_hss_file,
};
pub use blocks::OpenBlock;
pub use convert::{Conversion, ConvertError, NotCarried, convert_to_hss};
pub use edit::{HssEditError, edit_hss};
pub use effects::{
    EffectRefusal, apply_effect, check_effect, effect_of, generator_of, insert_block,
    release_sources, set_effect,
};
pub use fs_includes::FsIncludeResolver;
pub use generated::{BlockFailure, GeneratedView, SourceState, with_generated_lines};
pub use hikari_subtitle::LockReason;
pub use includes::ChangedIncludes;
pub use line_details::LineDetails;
pub use line_kinds::{LineKind, LineKinds};
pub use media::LocalPath;
pub use new_file::{is_new_hss, new_hss};
pub use project::KaraokePart;
pub use rows::{
    GeneratedLines, GeneratedRun, Generator, GridRowKind, HssRowKind, RowFacts, RowRef,
    infer_ass_rows,
};
pub use save_as::{HSS_EXTENSION, SaveAsOffer, SaveAsRefusal, hss_save_as_path, save_as_offer};
pub use shown_script::ShownScript;
pub use slow::{QuickerChange, QuickerWay, SlowSource, SourcesAlone, replace_block};
