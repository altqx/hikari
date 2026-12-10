use std::collections::HashMap;

use anyhow::{Context as _, Result, anyhow};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, TitlebarOptions, Window,
    WindowKind, WindowOptions, div, px, rgb,
};
use gpui_component::{
    ActiveTheme as _, Root,
    button::Button,
    dock::{DockArea, DockPlacement, PanelId, panel_handle},
    h_flex, v_flex,
};

use crate::envelope::{FloatingPanelState, SavedWindowBounds};
use crate::panel::{
    PanelStore, SpikePanel, SpikePanelData, canonical_panel_name, find_panel_placement,
};

pub struct FloatingEntry {
    pub panel_name: &'static str,
    pub entity: Entity<SpikePanel>,
    pub last_placement: DockPlacement,
    pub window: AnyWindowHandle,
    pub last_bounds: SavedWindowBounds,
}

struct FloatingWindowView {
    panel_name: &'static str,
    title: SharedString,
    panel: Entity<SpikePanel>,
    host: Entity<FloatingHost>,
}

impl Render for FloatingWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id().as_u64();
        let panel_name = self.panel_name;
        let host = self.host.clone();

        v_flex()
            .id(SharedString::from(format!("floating-shell-{panel_name}")))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .h(px(34.))
                    .px_3()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_sm().child(self.title.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0x8892a0))
                                    .child(format!("floating win #{window_id}")),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("dock-back-{panel_name}")))
                            .label("Dock back")
                            .on_click(move |_, _, cx| {
                                _ = host.update(cx, |host, cx| host.dock_back(panel_name, cx));
                            }),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.panel.clone()))
    }
}

pub struct FloatingHost {
    main_window: AnyWindowHandle,
    dock_area: Entity<DockArea>,
    entries: HashMap<&'static str, FloatingEntry>,
    remembered_bounds: HashMap<&'static str, SavedWindowBounds>,
}

impl FloatingHost {
    pub fn new(main_window: AnyWindowHandle, dock_area: Entity<DockArea>) -> Self {
        Self {
            main_window,
            dock_area,
            entries: HashMap::new(),
            remembered_bounds: HashMap::new(),
        }
    }

    pub fn is_floating(&self, panel_name: &str) -> bool {
        self.entries.contains_key(panel_name)
    }

    pub fn floating_count(&self) -> usize {
        self.entries.len()
    }

    pub fn floating_window(&self, panel_name: &str) -> Option<AnyWindowHandle> {
        self.entries.get(panel_name).map(|e| e.window)
    }

    pub fn floating_entity(&self, panel_name: &str) -> Option<Entity<SpikePanel>> {
        self.entries.get(panel_name).map(|e| e.entity.clone())
    }

    pub fn tear_out(
        host: Entity<Self>,
        panel_name: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle>> {
        let setup = (|| -> Result<_> {
            if host.read(cx).entries.contains_key(panel_name) {
                return Err(anyhow!("panel {panel_name} is already floating"));
            }
            let entity = PanelStore::get(panel_name, cx)
                .ok_or_else(|| anyhow!("panel {panel_name} is not registered in PanelStore"))?;
            let panel_id = PanelId::from(entity.entity_id());
            let (dock_area, bounds) = {
                let state = host.read(cx);
                let bounds = state
                    .remembered_bounds
                    .get(panel_name)
                    .cloned()
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(state.entries.len()));
                (state.dock_area.clone(), bounds)
            };
            let placement =
                find_panel_placement(dock_area.read(cx), panel_id).unwrap_or(DockPlacement::Right);
            dock_area.update(cx, |area, cx| {
                area.remove_panel(entity.clone(), window, cx);
            });
            Ok((entity, placement, bounds))
        })();

        let (entity, placement, bounds) = match setup {
            Ok(v) => v,
            Err(err) => return Task::ready(Err(err)),
        };

        Self::open_floating_window(host, panel_name, entity, placement, bounds, cx)
    }

    pub fn open_floating_window(
        host: Entity<Self>,
        panel_name: &'static str,
        entity: Entity<SpikePanel>,
        last_placement: DockPlacement,
        bounds: SavedWindowBounds,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle>> {
        let title = entity.read(cx).title_text();
        let host_for_view = host.clone();
        let host_for_close = host.downgrade();
        let panel_for_view = entity.clone();
        let options = WindowOptions {
            window_bounds: Some(bounds.to_gpui()),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("HikariSub — {title}").into()),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: true,
            ..Default::default()
        };

        let opening = cx.open_window(options, move |window, cx| {
            let panel_name_close = panel_name;
            let host_close = host_for_close.clone();
            window.on_window_should_close(cx, move |window, cx| {
                let closing_bounds = SavedWindowBounds::from_gpui(window.window_bounds());
                let host_close = host_close.clone();
                cx.defer(move |cx| {
                    _ = host_close.update(cx, |host, cx| {
                        _ = host.dock_back_internal(
                            panel_name_close,
                            None,
                            Some(closing_bounds),
                            false,
                            cx,
                        );
                    });
                });
                true
            });
            let view = cx.new(|_| FloatingWindowView {
                panel_name,
                title,
                panel: panel_for_view,
                host: host_for_view,
            });
            cx.new(|cx| Root::new(view, window, cx))
        });

        cx.spawn(async move |cx| {
            let handle = opening.await?;
            let any_handle: AnyWindowHandle = handle.into();
            cx.update(|cx| {
                let actual_bounds = any_handle
                    .update(cx, |_, window, _| {
                        SavedWindowBounds::from_gpui(window.window_bounds())
                    })
                    .unwrap_or_else(|_| bounds.clone());
                host.update(cx, |host, cx| {
                    host.remembered_bounds
                        .insert(panel_name, actual_bounds.clone());
                    host.entries.insert(
                        panel_name,
                        FloatingEntry {
                            panel_name,
                            entity,
                            last_placement,
                            window: any_handle,
                            last_bounds: actual_bounds,
                        },
                    );
                    cx.notify();
                });
            });
            Ok(any_handle)
        })
    }

    pub fn dock_back(&mut self, panel_name: &'static str, cx: &mut Context<Self>) -> Result<()> {
        self.dock_back_internal(panel_name, None, None, true, cx)
    }

    pub fn dock_back_in_window(
        &mut self,
        panel_name: &'static str,
        main_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.dock_back_internal(panel_name, Some(main_window), None, true, cx)
    }

    fn dock_back_internal(
        &mut self,
        panel_name: &'static str,
        active_main_window: Option<&mut Window>,
        closing_bounds: Option<SavedWindowBounds>,
        close_window: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(entry) = self.entries.remove(panel_name) else {
            return Ok(());
        };
        let bounds = closing_bounds.unwrap_or_else(|| {
            entry
                .window
                .update(cx, |_, window, _| {
                    SavedWindowBounds::from_gpui(window.window_bounds())
                })
                .unwrap_or_else(|_| entry.last_bounds.clone())
        });
        self.remembered_bounds.insert(panel_name, bounds);

        let dock_area = self.dock_area.clone();
        let entity = entry.entity.clone();
        let placement = entry.last_placement;
        if let Some(window) = active_main_window {
            dock_area.update(cx, |area, cx| {
                area.add_panel_view(panel_handle(entity), placement, None, window, cx);
            });
        } else {
            self.main_window
                .update(cx, |_, window, cx| {
                    dock_area.update(cx, |area, cx| {
                        area.add_panel_view(panel_handle(entity), placement, None, window, cx);
                    });
                })
                .context("main window gone during dock_back")?;
        }

        if close_window {
            let floating_window = entry.window;
            cx.defer(move |cx| {
                _ = floating_window.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
        Ok(())
    }

    pub fn close_all_without_docking(&mut self, cx: &mut Context<Self>) {
        let drained: Vec<FloatingEntry> = self.entries.drain().map(|(_, entry)| entry).collect();
        for entry in drained {
            if let Ok(bounds) = entry.window.update(cx, |_, window, _| {
                SavedWindowBounds::from_gpui(window.window_bounds())
            }) {
                self.remembered_bounds.insert(entry.panel_name, bounds);
            }
            let win = entry.window;
            cx.defer(move |cx| {
                _ = win.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    pub fn dump_floating(host: &Entity<Self>, cx: &mut App) -> Vec<FloatingPanelState> {
        let mut snapshot: Vec<(
            &'static str,
            Entity<SpikePanel>,
            DockPlacement,
            AnyWindowHandle,
            SavedWindowBounds,
        )> = host
            .read(cx)
            .entries
            .values()
            .map(|e| {
                (
                    e.panel_name,
                    e.entity.clone(),
                    e.last_placement,
                    e.window,
                    e.last_bounds.clone(),
                )
            })
            .collect();
        snapshot.sort_unstable_by_key(|(name, ..)| *name);
        snapshot
            .into_iter()
            .map(
                |(panel_name, entity, last_placement, window, fallback_bounds)| {
                    let bounds = window
                        .update(cx, |_, window, _| {
                            SavedWindowBounds::from_gpui(window.window_bounds())
                        })
                        .unwrap_or(fallback_bounds);
                    let data = serde_json::to_value(entity.read(cx).saved_data())
                        .unwrap_or(serde_json::Value::Null);
                    FloatingPanelState {
                        panel_name: panel_name.to_string(),
                        last_placement,
                        bounds: Some(bounds),
                        open: true,
                        data,
                    }
                },
            )
            .collect()
    }

    pub fn restore_floating(
        host: Entity<Self>,
        floating: Vec<FloatingPanelState>,
        cx: &mut App,
    ) -> Task<Result<usize>> {
        let main_window = host.read(cx).main_window;
        host.update(cx, |host, cx| host.close_all_without_docking(cx));

        cx.spawn(async move |cx| {
            let mut opened = 0usize;
            for (index, item) in floating.into_iter().enumerate() {
                if !item.open {
                    continue;
                }
                let Some(panel_name) = canonical_panel_name(&item.panel_name) else {
                    continue;
                };
                let initial = if item.data.is_null() {
                    None
                } else {
                    serde_json::from_value::<SpikePanelData>(item.data).ok()
                };
                let bounds = item
                    .bounds
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(index));
                let entity = cx.update(|cx| {
                    main_window.update(cx, |_, window, cx| {
                        PanelStore::get_or_create(panel_name, initial, window, cx)
                    })
                })?;
                let task = cx.update(|cx| {
                    Self::open_floating_window(
                        host.clone(),
                        panel_name,
                        entity,
                        item.last_placement,
                        bounds,
                        cx,
                    )
                });
                task.await?;
                opened += 1;
            }
            Ok(opened)
        })
    }
}
