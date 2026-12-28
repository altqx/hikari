#![forbid(unsafe_code)]

mod attachments;
mod bake;
mod binding;
mod blocks;
mod change_follow;
mod changes;
mod convert;
mod draft;
mod edit;
mod effects;
mod file_data;
mod file_problems;
mod follow;
mod fs_includes;
mod generated;
mod includes;
mod info;
mod karaoke;
mod line_details;
mod line_kinds;
mod media;
mod moved;
mod new_file;
mod notes;
mod project;
mod reconcile;
mod rows;
mod save_as;
mod shown_script;
mod slow;
mod split_groups;
mod styles;
mod take_back;
mod template_sets;
mod templates;
mod tool_info;
mod under_pointer;
mod video_check;

pub use attachments::{AddedFile, MissingFile, NameOnDisk};
pub use bake::{
    Baked, GeneratedEditError, LineMakers, bake, bake_all, remove_effects, reroll, reroll_all,
    update_rules,
};
pub use binding::{
    HssBinding, HssSave, HssSaveRefusal, IncludeProblem, IncludeSource, MovedPaths,
    UnsupportedEdit, open_hss, open_hss_file,
};
pub use blocks::OpenBlock;
pub use change_follow::{LeftOut, note_left_out};
pub use changes::{
    EditableLine, change_generated_line, editable_line, remove_changes, remove_generated_line,
    syllable_of_line,
};
pub use convert::{
    Conversion, ConvertError, HeadlessConversion, HeadlessConvertError, HeadlessConvertOptions,
    NotCarried, convert_ass_bytes_headless, convert_ass_bytes_headless_with_disk,
    convert_ass_document_headless, convert_ass_document_headless_with_disk, convert_to_hss,
};
pub use edit::{HssEditError, edit_hss};
pub use effects::{
    EffectRefusal, apply_effect, check_effect, effect_of, generator_of, insert_block,
    is_effect_line, release_effects, release_sources, set_effect,
};
pub use file_data::{
    EpisodeInfo, IncludeContents, IncludeEntry, include_contents, include_from, set_episode_info,
    set_included_files,
};
pub use file_problems::{FilePlace, FileProblem, FileProblemCause, FileProblems, NearestLine};
pub use follow::{copied_effects, give_copy, paste_effects};
pub use fs_includes::FsIncludeResolver;
pub use generated::{
    BlockFailure, BlockLines, GeneratedView, MadeLines, SourceState, compiled_line_counts,
    with_generated_lines,
};
pub use hikari_subtitle::{LineDetails, LockReason};
pub use includes::ChangedIncludes;
pub use karaoke::{KaraokeEditError, edit_karaoke, karaoke_to_blocks};
pub use line_kinds::{LineKind, LineKinds};
pub use media::LocalPath;
pub use new_file::{is_new_hss, new_hss};
pub use notes::{
    FileNote, FileNoteText, NoteEditError, NoteFor, add_file_note, can_turn_into_note,
    edit_file_note, remove_file_note, turn_into_note,
};
pub use project::{KaraokePart, shown_style_name};
pub use rows::{
    GeneratedLines, GeneratedRun, Generator, GridRowKind, HssRowKind, RowFacts, RowRef, RunPlace,
    infer_ass_rows,
};
pub use save_as::{HSS_EXTENSION, SaveAsOffer, SaveAsRefusal, hss_save_as_path, save_as_offer};
pub use shown_script::ShownScript;
pub use slow::{QuickerChange, QuickerWay, SlowSource, SourcesAlone, replace_block};
pub use split_groups::{SplitGroup, is_split_group, move_together, split_groups};
pub use styles::set_style_direction;
pub use take_back::BeforeBlocks;
pub use template_sets::{
    StyleTemplates, TemplateSet, give_only_templates, give_templates, styles_with_templates,
    templates_of_style,
};
pub use templates::templates_to_blocks;
pub use under_pointer::{GeneratedLineAt, ShownGeneratedLines};
pub use video_check::{VideoDifference, note_first_video, set_video_check, video_difference};
