use std::fmt;

/// Errors returned by docking, floating-window, and layout-persistence operations.
#[derive(Debug)]
pub enum DockError {
    AlreadyFloating(String),
    LayoutLocked,
    FloatingPanelsOpen(usize),
    PanelNotFound(String),
    NotFloatable(String),
    SidebarDisallowed(String),
    WindowUnavailable(String),
    InvalidLayout(String),
    Serialization(String),
    Engine(String),
}

impl fmt::Display for DockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyFloating(name) => write!(f, "panel '{name}' is already floating"),
            Self::LayoutLocked => write!(f, "layout is locked"),
            Self::FloatingPanelsOpen(count) => {
                write!(
                    f,
                    "cannot lock layout while {count} floating panel(s) are open"
                )
            }
            Self::PanelNotFound(name) => write!(f, "panel '{name}' is not registered"),
            Self::NotFloatable(name) => write!(f, "panel '{name}' cannot float"),
            Self::SidebarDisallowed(name) => {
                write!(f, "panel '{name}' is not allowed in a side bar")
            }
            Self::WindowUnavailable(detail) => write!(f, "window unavailable: {detail}"),
            Self::InvalidLayout(reason) => write!(f, "invalid layout: {reason}"),
            Self::Serialization(detail) => write!(f, "layout serialization error: {detail}"),
            Self::Engine(detail) => write!(f, "dock engine error: {detail}"),
        }
    }
}

impl std::error::Error for DockError {}
