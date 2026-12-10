use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, rgb,
};
use gpui_component::{
    ActiveTheme as _,
    button::Button,
    dock::{
        BasePanel, DockArea, DockPlacement, Panel, PanelBuildContext, PanelEvent, PanelId,
        PanelInfo, PanelState, panel_handle, register_panel,
    },
    h_flex, v_flex,
};
use serde::{Deserialize, Serialize};

pub const PANEL_GRID: &str = "hikari.grid";
pub const PANEL_VIDEO: &str = "hikari.video";
pub const PANEL_AUDIO: &str = "hikari.audio";
pub const PANEL_EDITOR: &str = "hikari.editor";
pub const PANEL_STYLES: &str = "hikari.styles";
pub const PANEL_EXPLORER: &str = "hikari.explorer";
pub const PANEL_QC_NOTES: &str = "hikari.qc_notes";
pub const PANEL_AGENT: &str = "hikari.agent";
pub const PANEL_REVIEW: &str = "hikari.review";
pub const PANEL_TIMING: &str = "hikari.timing";

pub const ALL_PANELS: &[(&str, &str)] = &[
    (PANEL_GRID, "Grid"),
    (PANEL_VIDEO, "Video"),
    (PANEL_AUDIO, "Audio"),
    (PANEL_EDITOR, "Line editor"),
    (PANEL_STYLES, "Styles"),
    (PANEL_EXPLORER, "Explorer"),
    (PANEL_QC_NOTES, "QC notes"),
    (PANEL_AGENT, "Agent"),
    (PANEL_REVIEW, "Review"),
    (PANEL_TIMING, "Timing postprocessor"),
];

pub fn panel_title(name: &str) -> &'static str {
    ALL_PANELS
        .iter()
        .find(|(id, _)| *id == name)
        .map(|(_, title)| *title)
        .unwrap_or("Panel")
}

pub fn canonical_panel_name(name: &str) -> Option<&'static str> {
    ALL_PANELS
        .iter()
        .find(|(id, _)| *id == name)
        .map(|(id, _)| *id)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpikePanelData {
    pub counter: u32,
    pub note: String,
}

pub struct PanelPing;

pub struct TearOutRequested {
    pub panel_name: &'static str,
}

#[derive(Default)]
pub struct PanelStore {
    panels: HashMap<&'static str, Entity<SpikePanel>>,
    tear_out_handler: Option<Arc<dyn Fn(&'static str, &mut Window, &mut App) + Send + Sync>>,
}

impl Global for PanelStore {}

impl PanelStore {
    pub fn init(cx: &mut App) {
        if cx.try_global::<Self>().is_none() {
            cx.set_global(Self::default());
        }
    }

    pub fn set_tear_out_handler(
        cx: &mut App,
        handler: impl Fn(&'static str, &mut Window, &mut App) + Send + Sync + 'static,
    ) {
        Self::init(cx);
        cx.global_mut::<Self>().tear_out_handler = Some(Arc::new(handler));
    }

    pub fn get(name: &'static str, cx: &App) -> Option<Entity<SpikePanel>> {
        cx.try_global::<Self>()
            .and_then(|store| store.panels.get(name).cloned())
    }

    pub fn get_or_create(
        name: &'static str,
        initial: Option<SpikePanelData>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<SpikePanel> {
        Self::init(cx);
        if let Some(existing) = cx.global::<Self>().panels.get(name).cloned() {
            if let Some(data) = initial {
                existing.update(cx, |panel, cx| {
                    panel.apply_saved_data(data);
                    cx.notify();
                });
            }
            return existing;
        }
        let entity = SpikePanel::new(name, initial.unwrap_or_default(), window, cx);
        cx.global_mut::<Self>().panels.insert(name, entity.clone());
        entity
    }

    pub fn request_tear_out(name: &'static str, window: &mut Window, cx: &mut App) {
        let handler = cx
            .try_global::<Self>()
            .and_then(|store| store.tear_out_handler.clone());
        if let Some(handler) = handler {
            handler(name, window, cx);
        }
    }
}

pub struct SpikePanel {
    panel_name: &'static str,
    title: SharedString,
    counter: u32,
    note: String,
    active_calls: u32,
    removed_calls: u32,
    last_render_window_id: Option<u64>,
    ping_windows: Vec<u64>,
    closable: bool,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SpikePanel {
    pub fn new(
        panel_name: &'static str,
        data: SpikePanelData,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            let entity = cx.entity();
            let sub = cx.subscribe_in::<_, PanelPing>(
                &entity,
                window,
                |this: &mut Self, _, _, window, cx| {
                    this.ping_windows
                        .push(window.window_handle().window_id().as_u64());
                    cx.notify();
                },
            );
            Self {
                panel_name,
                title: panel_title(panel_name).into(),
                counter: data.counter,
                note: data.note,
                active_calls: 0,
                removed_calls: 0,
                last_render_window_id: None,
                ping_windows: Vec::new(),
                closable: panel_name != PANEL_GRID,
                focus_handle: cx.focus_handle(),
                _subscriptions: vec![sub],
            }
        })
    }

    pub fn panel_id_name(&self) -> &'static str {
        self.panel_name
    }

    pub fn title_text(&self) -> SharedString {
        self.title.clone()
    }

    pub fn counter(&self) -> u32 {
        self.counter
    }

    pub fn increment(&mut self, cx: &mut Context<Self>) {
        self.counter += 1;
        cx.notify();
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    pub fn set_note(&mut self, note: impl Into<String>, cx: &mut Context<Self>) {
        self.note = note.into();
        cx.notify();
    }

    pub fn active_calls(&self) -> u32 {
        self.active_calls
    }

    pub fn removed_calls(&self) -> u32 {
        self.removed_calls
    }

    pub fn last_render_window_id(&self) -> Option<u64> {
        self.last_render_window_id
    }

    pub fn ping_windows(&self) -> &[u64] {
        &self.ping_windows
    }

    pub fn emit_ping(&mut self, cx: &mut Context<Self>) {
        cx.emit(PanelPing);
    }

    pub fn saved_data(&self) -> SpikePanelData {
        SpikePanelData {
            counter: self.counter,
            note: self.note.clone(),
        }
    }

    pub fn apply_saved_data(&mut self, data: SpikePanelData) {
        self.counter = data.counter;
        self.note = data.note;
    }
}

impl EventEmitter<PanelEvent> for SpikePanel {}
impl EventEmitter<PanelPing> for SpikePanel {}
impl EventEmitter<TearOutRequested> for SpikePanel {}

impl Focusable for SpikePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SpikePanel {
    fn panel_name(&self) -> &'static str {
        self.panel_name
    }

    fn closable(&self, _: &App) -> bool {
        self.closable
    }

    fn set_active(&mut self, active: bool, _: &mut Window, _: &mut Context<Self>) {
        if active {
            self.active_calls += 1;
        }
    }

    fn on_removed(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.removed_calls += 1;
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(self.panel_name);
        state.info = PanelInfo::panel(
            serde_json::to_value(self.saved_data()).unwrap_or(serde_json::Value::Null),
        );
        state
    }
}

impl Panel for SpikePanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }

    fn toolbar_buttons(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<Vec<Button>> {
        let name = self.panel_name;
        Some(vec![
            Button::new(SharedString::from(format!("float-panel-{name}")))
                .label("Float")
                .on_click(move |_, window, cx| {
                    PanelStore::request_tear_out(name, window, cx);
                }),
        ])
    }
}

impl Render for SpikePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id().as_u64();
        self.last_render_window_id = Some(window_id);
        let name = self.panel_name;
        let entity = cx.entity();

        v_flex()
            .id(SharedString::from(format!("spike-panel-{name}")))
            .size_full()
            .p_3()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_sm().child(format!("{} ({})", self.title, name)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x8892a0))
                            .child(format!("win #{window_id}")),
                    ),
            )
            .child(div().text_xs().child(format!(
                "counter={} active={} removed={} pings={:?}",
                self.counter, self.active_calls, self.removed_calls, self.ping_windows
            )))
            .child(div().text_xs().child(format!("note: {}", self.note)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("inc-counter-{name}")))
                            .label("+1")
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |panel, cx| panel.increment(cx));
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("ping-panel-{name}")))
                            .label("Ping")
                            .on_click(move |_, _, cx| {
                                if let Some(panel) = PanelStore::get(name, cx) {
                                    panel.update(cx, |panel, cx| panel.emit_ping(cx));
                                }
                            }),
                    ),
            )
    }
}

pub fn register_spike_panels(cx: &mut App) {
    PanelStore::init(cx);
    for &(name, _) in ALL_PANELS {
        register_panel(cx, name, move |ctx: PanelBuildContext, window, cx| {
            let initial = match ctx.info() {
                PanelInfo::Panel(value) if !value.is_null() => {
                    serde_json::from_value::<SpikePanelData>(value.clone()).ok()
                }
                _ => None,
            };
            let entity = PanelStore::get_or_create(name, initial, window, cx);
            panel_handle(entity)
        });
    }
}

pub fn find_panel_placement(area: &DockArea, panel_id: PanelId) -> Option<DockPlacement> {
    for placement in [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ] {
        if area
            .layout(placement)
            .and_then(|tree| tree.find_panel_node(panel_id))
            .is_some()
        {
            return Some(placement);
        }
    }
    None
}
