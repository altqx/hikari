use gpui::{App, Entity, Pixels, Point, SharedString, Window};
use hikari_settings::Tier;

use crate::adapters::I18nEntity;
use crate::menu_bar::{LiteralMenuItem, MenuItem};
use crate::overlays::ContextMenuSpec;

const COPY: &str = "tier-transfer-copy";
const MOVE: &str = "tier-transfer-move";

/// What the user chose to do with an item of one tier, always towards the other tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TierTransfer {
    Copy,
    Move,
}

impl TierTransfer {
    /// The choice a row of [`tier_transfer_items`] stands for, in a menu with rows of its own.
    pub fn of_command(command: &str) -> Option<Self> {
        match command {
            COPY => Some(Self::Copy),
            MOVE => Some(Self::Move),
            _ => None,
        }
    }
}

/// qt-final's "Copy to project" and "Move to project" rows for an item of `from`, or "… to yours"
/// for one of the project. `movable` is false for an item that must stay, such as "Default".
pub fn tier_transfer_items(from: Tier, movable: bool, i18n: &I18nEntity) -> Vec<MenuItem> {
    let (copy, relocate) = match from {
        Tier::Mine => ("workspace-copy-to-project", "workspace-move-to-project"),
        Tier::Project => ("workspace-copy-to-yours", "workspace-move-to-yours"),
    };
    let label = |key: &str| SharedString::from(i18n.get(key).into_owned());
    vec![
        LiteralMenuItem::new(COPY, label(copy))
            .icon("copy-to-tier")
            .enabled(true)
            .into(),
        LiteralMenuItem::new(MOVE, label(relocate))
            .icon("move-to-tier")
            .enabled(movable)
            .into(),
    ]
}

/// A menu of only [`tier_transfer_items`], opened with [`crate::show_context_menu`]. Show it only
/// while a project is open.
pub fn tier_transfer_menu(
    from: Tier,
    movable: bool,
    at: Point<Pixels>,
    i18n: &Entity<I18nEntity>,
    cx: &App,
    on_choose: impl Fn(TierTransfer, &mut Window, &mut App) + 'static,
) -> ContextMenuSpec {
    ContextMenuSpec::new(at, tier_transfer_items(from, movable, i18n.read(cx))).on_activate(
        move |command, _, window, cx| match TierTransfer::of_command(command) {
            Some(choice) => {
                on_choose(choice, window, cx);
                true
            }
            None => false,
        },
    )
}
