#![forbid(unsafe_code)]

mod collation;
mod furigana;
mod text;

pub use collation::collate;
pub use furigana::{
    FuriganaRun, hiragana, is_kanji, keep_typed_readings, split_reading, suggest_readings,
};
pub use text::{
    CaseKind, Direction, TextServices, balanced_break, change_case, move_break, remove_breaks,
};
