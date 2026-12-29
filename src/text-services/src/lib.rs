#![forbid(unsafe_code)]

mod collation;
mod text;

pub use collation::collate;
pub use text::TextServices;
