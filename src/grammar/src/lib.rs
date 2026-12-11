#![forbid(unsafe_code)]

mod harper;
mod projection;
mod rules;
mod rules_table;
mod session;
mod text;

pub use harper::{CheckedHandler, FailedHandler, GrammarFinding, HarperClient};
pub use projection::{
    MapRefusal, PROTECTED_MARKER, Projection, ProjectionSpan, SpanKind, byte_to_utf16,
    display_offset, mapped_replace, project, raw_offset, utf16_to_byte,
};
pub use rules::{Rule, group_ids, group_of_rule, linter_switches, rules};
pub use session::replace_grammar;
pub use text::{
    CheckedText, Replaced, checked_text, context_after, context_before, plain_message, raw_range,
    replace,
};
