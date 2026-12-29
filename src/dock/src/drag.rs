/// Actions exposed in a multi-group floating window's own title-bar menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatingWindowMenuAction {
    Dock,
    Close,
}
