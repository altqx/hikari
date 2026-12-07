#![forbid(unsafe_code)]

mod extradata;
pub mod legacy;
mod reader;
mod text;

pub use extradata::{KARA_FROM_KEY, KARA_SOURCE_KEY, extradata_prefix, extradata_value, parse_extradata_line};
pub use reader::{Loaded, UNCONFIRMED_EFFECT, load_ass};
