use hikari_hss::ReadOnlyReason;
pub use hikari_hss::{Problem, ProblemKind};
use hikari_hss_session::HssSaveRefusal;

/// Why nothing was compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileFailure {
    NotHss,
    Unreadable(std::io::ErrorKind),
    /// The Document has an edit that its file can't hold.
    NotSaveable(HssSaveRefusal),
    Refused {
        problems: Vec<Problem>,
        reasons: Vec<ReadOnlyReason>,
    },
    /// The exporter's own reason.
    ExportRefused(String),
}
