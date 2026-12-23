use gpui::{Global, SharedString};

pub const DOCK_HEADER_HEIGHT: f32 = hikari_theme::ThemeMetrics::HEADER_HEIGHT;
pub const DOCK_MENU_BUTTON_SIZE: f32 = 20.0;
pub const DOCK_MENU_INSET: f32 = 4.0;
pub const DOCK_CUTOFF_TAB_WIDTH: f32 = 32.0;
pub const DOCK_TAB_FADE_MAX_WIDTH: f32 = 20.0;
pub const DOCK_TOOLBAR_SLOT_PADDING: f32 = 8.0;
pub const DOCK_TOOLBAR_ROOM_MARGIN: f32 = 12.0;
pub const DOCK_TAB_ICON_SIZE: f32 = 16.0;
pub const DOCK_TAB_ICON_GAP: f32 = 4.0;

/// Header width a panel's toolbar may use, set while the header calls its `title_suffix`.
/// `title_suffix` must not read the `DockWorkspace`, which may be drawing at that moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockToolbarRoom(pub f32);

impl Global for DockToolbarRoom {}

/// Whether a dock group header renders as a single-panel title bar or a tab strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeaderMode {
    Title,
    Tab,
}

/// Optional inline toolbar attached to a panel's dock header.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarSpec {
    pub id: SharedString,
    pub implicit_width: f32,
    pub folded_width: Option<f32>,
}

impl ToolbarSpec {
    pub fn new(id: impl Into<SharedString>, implicit_width: f32) -> Self {
        Self {
            id: id.into(),
            implicit_width: implicit_width.max(0.0),
            folded_width: None,
        }
    }

    pub fn with_folded_width(mut self, folded_width: f32) -> Self {
        self.folded_width = (folded_width > 0.0).then_some(folded_width);
        self
    }

    pub fn least_width(&self) -> f32 {
        self.folded_width
            .filter(|&w| w > 0.0)
            .unwrap_or(self.implicit_width)
    }
}

/// Per-panel header configuration controlling single-panel tab mode and inline toolbar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelHeaderDescriptor {
    pub prefer_tab_header: bool,
    pub toolbar: Option<ToolbarSpec>,
}

impl PanelHeaderDescriptor {
    pub fn title_only() -> Self {
        Self::default()
    }

    pub fn with_toolbar(toolbar: ToolbarSpec) -> Self {
        Self {
            prefer_tab_header: true,
            toolbar: Some(toolbar),
        }
    }
}

/// Input measurement for one tab inside a dock group header.
#[derive(Clone, Debug, PartialEq)]
pub struct TabMeasurement {
    pub panel_name: String,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub label_width: f32,
}

impl TabMeasurement {
    pub fn new(
        panel_name: impl Into<String>,
        title: impl Into<SharedString>,
        label_width: f32,
    ) -> Self {
        Self {
            panel_name: panel_name.into(),
            title: title.into(),
            icon: None,
            label_width: label_width.max(0.0),
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn trailing_space(selected: bool) -> f32 {
        if selected {
            DOCK_MENU_INSET + DOCK_MENU_BUTTON_SIZE + DOCK_MENU_INSET
        } else {
            10.0
        }
    }

    pub fn icon_space(&self) -> f32 {
        if self.icon.is_some() {
            DOCK_TAB_ICON_SIZE + DOCK_TAB_ICON_GAP
        } else {
            0.0
        }
    }

    pub fn natural_width(&self, selected: bool) -> f32 {
        (10.0 + self.icon_space() + self.label_width + Self::trailing_space(selected)).ceil()
    }

    pub fn least_width(&self, selected: bool) -> f32 {
        self.natural_width(selected).min(DOCK_CUTOFF_TAB_WIDTH)
    }
}

/// Computed layout geometry for one tab in a [`GroupHeaderLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct ComputedTab {
    pub panel_name: String,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub selected: bool,
    pub x: f32,
    pub width: f32,
    pub natural_width: f32,
    pub least_width: f32,
    pub cut_off: bool,
    pub fade_width: f32,
}

/// Resolved geometry for a single dock group's header row, tabs, `⋯` menu button, and toolbar slot.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupHeaderLayout {
    pub mode: HeaderMode,
    pub header_height: f32,
    pub body_y: f32,
    pub menu_button_x: f32,
    pub menu_button_width: f32,
    pub menu_button_height: f32,
    pub toolbar_room: f32,
    pub toolbar_visible: bool,
    pub toolbar_width: f32,
    pub toolbar_id: Option<SharedString>,
    pub tabs: Vec<ComputedTab>,
    pub selected_index: usize,
}

impl GroupHeaderLayout {
    /// Lines the tabs up from the right edge, for right-to-left. A tab looks the same inside.
    pub fn mirror_tabs(&mut self, header_width: f32) {
        if self.mode != HeaderMode::Tab {
            return;
        }
        let in_tab = self
            .tabs
            .get(self.selected_index)
            .map_or(0.0, |tab| self.menu_button_x - tab.x);
        for tab in &mut self.tabs {
            tab.x = header_width - tab.x - tab.width;
        }
        if let Some(tab) = self.tabs.get(self.selected_index) {
            self.menu_button_x = tab.x + in_tab;
        }
    }
}

/// Computes the single-row dock group header layout matching HikariSub's tab/toolbar budget rules.
pub fn compute_group_header_layout(
    tabs: &[TabMeasurement],
    active_index: usize,
    active_descriptor: &PanelHeaderDescriptor,
    header_width: f32,
) -> GroupHeaderLayout {
    let header_width = header_width.max(0.0);
    let selected_index = if tabs.is_empty() {
        0
    } else {
        active_index.min(tabs.len() - 1)
    };
    let mode = if tabs.len() == 1
        && !active_descriptor.prefer_tab_header
        && active_descriptor.toolbar.is_none()
    {
        HeaderMode::Title
    } else {
        HeaderMode::Tab
    };

    let selected_natural = tabs
        .get(selected_index)
        .map(|tab| tab.natural_width(true))
        .unwrap_or(0.0);
    let others_least: f32 = tabs
        .iter()
        .enumerate()
        .filter(|&(ix, _)| ix != selected_index)
        .map(|(_, tab)| tab.least_width(false))
        .sum();
    let natural_tabs_width: f32 = tabs
        .iter()
        .enumerate()
        .map(|(ix, tab)| tab.natural_width(ix == selected_index))
        .sum();

    let toolbar_room =
        (header_width - selected_natural - others_least - DOCK_TOOLBAR_ROOM_MARGIN).max(0.0);
    let (toolbar_visible, toolbar_width, toolbar_id) = match (mode, &active_descriptor.toolbar) {
        (HeaderMode::Tab, Some(toolbar)) if toolbar.least_width() <= toolbar_room => (
            true,
            toolbar.implicit_width.min(toolbar_room),
            Some(toolbar.id.clone()),
        ),
        _ => (false, 0.0, None),
    };
    let slot_width = if toolbar_width > 0.0 {
        toolbar_width + DOCK_TOOLBAR_SLOT_PADDING
    } else {
        0.0
    };
    let crowded = mode == HeaderMode::Tab && natural_tabs_width > header_width - slot_width;
    let others_natural = natural_tabs_width - selected_natural;
    let remaining_for_others = (header_width - slot_width - selected_natural).max(0.0);

    let mut computed_tabs = Vec::with_capacity(tabs.len());
    let mut cursor_x = 0.0;
    for (ix, tab) in tabs.iter().enumerate() {
        let selected = ix == selected_index;
        let natural = tab.natural_width(selected);
        let least = tab.least_width(selected);
        let cut_off = !selected && crowded;
        let width = if !cut_off {
            natural
        } else if remaining_for_others < others_least {
            (least * remaining_for_others / others_least.max(1.0)).floor()
        } else {
            let spare = remaining_for_others - others_least;
            least + ((natural - least) * spare / (others_natural - others_least).max(1.0)).floor()
        };
        let fade_width = if cut_off {
            (width - 1.0).clamp(0.0, DOCK_TAB_FADE_MAX_WIDTH)
        } else {
            0.0
        };
        computed_tabs.push(ComputedTab {
            panel_name: tab.panel_name.clone(),
            title: tab.title.clone(),
            icon: tab.icon.clone(),
            selected,
            x: cursor_x,
            width,
            natural_width: natural,
            least_width: least,
            cut_off,
            fade_width,
        });
        cursor_x += width;
    }

    let menu_button_x = match mode {
        HeaderMode::Title => header_width - DOCK_MENU_INSET - DOCK_MENU_BUTTON_SIZE,
        HeaderMode::Tab => computed_tabs
            .get(selected_index)
            .map(|tab| tab.x + tab.width - DOCK_MENU_INSET - DOCK_MENU_BUTTON_SIZE)
            .unwrap_or(0.0),
    };

    GroupHeaderLayout {
        mode,
        header_height: DOCK_HEADER_HEIGHT,
        body_y: DOCK_HEADER_HEIGHT,
        menu_button_x,
        menu_button_width: DOCK_MENU_BUTTON_SIZE,
        menu_button_height: DOCK_MENU_BUTTON_SIZE,
        toolbar_room,
        toolbar_visible,
        toolbar_width,
        toolbar_id,
        tabs: computed_tabs,
        selected_index,
    }
}

/// How a panel's options menu was requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuTrigger {
    MenuButtonClick,
    HeaderRightClick,
    MenuButtonKey,
    ContextMenuKey,
    KeyboardContextMenu,
    SideBarIconContextMenu,
    FloatingWindowMenu,
}

/// Focusable target inside a dock group header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeaderFocusTarget {
    Tab(usize),
    MenuButton,
}

/// Horizontal arrow navigation inside a dock group header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeaderFocusDirection {
    Left,
    Right,
}

/// Resulting focus target and selected tab index after a header Left/Right arrow press.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HeaderFocusResult {
    pub focus: HeaderFocusTarget,
    pub active_tab: usize,
}

/// Advances keyboard focus between tabs and the selected tab's `⋯` menu button. In a right-to-left
/// header the next tab is on the left.
pub fn step_header_focus(
    mode: HeaderMode,
    tab_count: usize,
    active_tab: usize,
    current: HeaderFocusTarget,
    direction: HeaderFocusDirection,
    rtl: bool,
) -> HeaderFocusResult {
    if tab_count == 0 || mode == HeaderMode::Title {
        return HeaderFocusResult {
            focus: HeaderFocusTarget::MenuButton,
            active_tab: 0,
        };
    }
    let active_tab = active_tab.min(tab_count - 1);
    let stay = |focus| HeaderFocusResult { focus, active_tab };
    let select = |ix| HeaderFocusResult {
        focus: HeaderFocusTarget::Tab(ix),
        active_tab: ix,
    };
    let beside = |ix: usize| {
        let forward = (direction == HeaderFocusDirection::Right) != rtl;
        let next = if forward {
            Some(ix + 1)
        } else {
            ix.checked_sub(1)
        };
        next.filter(|ix| *ix < tab_count)
    };
    match (current, direction) {
        (HeaderFocusTarget::Tab(ix), HeaderFocusDirection::Right) if ix == active_tab => {
            stay(HeaderFocusTarget::MenuButton)
        }
        (HeaderFocusTarget::MenuButton, HeaderFocusDirection::Left) => {
            stay(HeaderFocusTarget::Tab(active_tab))
        }
        (HeaderFocusTarget::Tab(ix), _) => beside(ix).map_or(stay(current), select),
        (HeaderFocusTarget::MenuButton, _) => beside(active_tab).map_or(stay(current), select),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_header_propagates_panel_icon_and_reserves_icon_width() {
        let plain = TabMeasurement::new("plugin.a", "Keyframes", 80.0);
        let with_icon =
            TabMeasurement::new("plugin.a", "Keyframes", 80.0).with_icon("file-keyframes");
        assert_eq!(
            with_icon.natural_width(true) - plain.natural_width(true),
            DOCK_TAB_ICON_SIZE + DOCK_TAB_ICON_GAP
        );
        let layout = compute_group_header_layout(
            &[
                with_icon,
                TabMeasurement::new("plugin.b", "Chains", 60.0).with_icon("rerun-macro"),
            ],
            0,
            &PanelHeaderDescriptor::title_only(),
            400.0,
        );
        assert_eq!(layout.mode, HeaderMode::Tab);
        assert_eq!(layout.tabs[0].icon.as_deref(), Some("file-keyframes"));
        assert_eq!(layout.tabs[1].icon.as_deref(), Some("rerun-macro"));
        assert!(layout.tabs[0].width > plain.natural_width(true));
    }

    #[test]
    fn right_to_left_tabs_start_at_the_right_and_leave_the_toolbar_free() {
        let tabs = [
            TabMeasurement::new("video", "Video", 40.0),
            TabMeasurement::new("grid", "Grid", 30.0),
            TabMeasurement::new("log", "Log", 20.0),
        ];
        let descriptor = PanelHeaderDescriptor::with_toolbar(ToolbarSpec::new("tools", 60.0));
        let ltr = compute_group_header_layout(&tabs, 1, &descriptor, 400.0);
        let mut rtl = ltr.clone();
        rtl.mirror_tabs(400.0);
        assert!(rtl.toolbar_visible);
        let end = |ix: usize| rtl.tabs[ix].x + rtl.tabs[ix].width;
        assert_eq!(
            (end(0), end(1), end(2)),
            (400.0, rtl.tabs[0].x, rtl.tabs[1].x)
        );
        assert!(rtl.tabs[2].x > DOCK_MENU_INSET + rtl.toolbar_width);
        assert_eq!(
            rtl.menu_button_x - rtl.tabs[1].x,
            ltr.menu_button_x - ltr.tabs[1].x
        );

        use HeaderFocusDirection::{Left, Right};
        use HeaderFocusTarget::{MenuButton, Tab};
        let step = |from, direction, rtl| {
            step_header_focus(HeaderMode::Tab, 3, 1, from, direction, rtl).focus
        };
        assert_eq!(step(Tab(1), Left, false), Tab(0));
        assert_eq!(step(Tab(1), Left, true), Tab(2));
        assert_eq!(step(MenuButton, Right, false), Tab(2));
        assert_eq!(step(MenuButton, Right, true), Tab(0));
        assert_eq!(step(Tab(1), Right, true), MenuButton);
        assert_eq!(step(Tab(2), Left, true), Tab(2));
    }
}
