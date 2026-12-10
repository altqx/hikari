#![forbid(unsafe_code)]

mod extradata;
mod generator;
pub mod legacy;
mod reader;
mod text;
mod writer;

pub use extradata::{
    ExtradataPlan, KARA_FROM_KEY, KARA_SOURCE_KEY, extradata_line, extradata_prefix,
    extradata_prefix_text, extradata_value, parse_extradata_line, plan_extradata,
};
pub use generator::with_generator_comment;
pub use reader::{Loaded, UNCONFIRMED_EFFECT, load_ass, load_ass_cancellable};
pub use writer::{SaveOptions, ass_line_text, ass_time_text, encode_ass};
