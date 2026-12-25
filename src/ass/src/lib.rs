#![forbid(unsafe_code)]

pub mod clipboard_rows;
mod conversion;
mod extradata;
mod generator;
mod karaoke_checks;
pub mod legacy;
mod line_formats;
pub mod lyrics_import;
mod reader;
mod srt;
mod subtitle_load;
mod text;
pub mod text_import;
mod writer;

pub use clipboard_rows::{
    PasteConversion, clipboard_columns, clipboard_rows, line_from_raw, parse_clipboard_rows,
};
pub use conversion::{
    ConversionOptions, ConversionReport, ConversionResult, convert_document,
    convert_document_with_collate,
};
pub use extradata::{
    ExtradataDecodeError, ExtradataPlan, KARA_FROM_KEY, KARA_SOURCE_KEY, MAX_EXTRADATA_VALUE_BYTES,
    extradata_line, extradata_prefix, extradata_prefix_text, extradata_value, parse_extradata_line,
    plan_extradata, try_parse_extradata_line, with_extradata, without_extradata,
};
pub use generator::with_generator_comment;
pub use karaoke_checks::{
    KaraokeCheck, KaraokeProblem, KaraokeProblemKind, LISTED_PROBLEMS, LISTED_SYLLABLES,
    check_karaoke, check_karaoke_default,
};
pub use line_formats::{
    apply_frame_rate, encode_line_format, load_line_formats, tmp_time_text, try_load_line_formats,
};
pub use reader::{
    Loaded, MAX_SUBTITLE_INPUT_BYTES, SubtitleLoadError, UNCONFIRMED_EFFECT, load_ass,
    load_ass_cancellable, try_load_ass,
};
pub use srt::{encode_srt, load_srt, srt_time_milliseconds, srt_time_text, try_load_srt};
pub use subtitle_load::{encode_subtitle, load_subtitle};
pub use text_import::{
    MAX_TEXT_IMPORT_SIZE, TextImportLine, TextImportOptions, TextImportProblem, import_text,
};
pub use writer::{SaveOptions, ass_line_text, ass_time_text, encode_ass};
