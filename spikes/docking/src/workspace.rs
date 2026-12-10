use std::rc::Rc;

use anyhow::Result;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px, rgb,
};
use gpui_component::{
    ActiveTheme as _,
    button::Button,
    dock::{DockArea, DockSkin},
    h_flex, v_flex,
};

use crate::envelope::{ENVELOPE_VERSION, RestoreOutcome, WorkspaceEnvelope};
use crate::floating::FloatingHost;
use crate::panel::{
    PANEL_AGENT, PANEL_EXPLORER, PANEL_QC_NOTES, PANEL_REVIEW, PANEL_STYLES, PANEL_TIMING,
    PanelStore, canonical_panel_name, panel_title, register_spike_panels,
};
use crate::sidebars::{SideBarEdge, SideBarFrameState};
use crate::tabs::{
    DocumentTabWorkspace, TabSwitchOutcome, build_editing_preset, build_translation_preset,
};

pub struct SpikeWorkspace {
    dock_area: Entity<DockArea>,
    _skin: Rc<DockSkin>,
    floating_host: Entity<FloatingHost>,
    tabs: DocumentTabWorkspace,
    sidebars: SideBarFrameState,
    default_editing: WorkspaceEnvelope,
    last_saved_json: Option<String>,
    status_line: String,
}

impl SpikeWorkspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        register_spike_panels(cx);
        let main_window = window.window_handle();
        let (dock_area, skin) =
            DockSkin::dock_area("hikari-spike-dock", Some(ENVELOPE_VERSION), window, cx);
        skin.set_toggle_button_visible(true, cx);

        for name in [
            PANEL_AGENT,
            PANEL_REVIEW,
            PANEL_EXPLORER,
            PANEL_STYLES,
            PANEL_TIMING,
            PANEL_QC_NOTES,
        ] {
            let _ = PanelStore::get_or_create(name, None, window, cx);
        }

        let translation_preset = build_translation_preset(&dock_area, window, cx);
        let editing_preset = build_editing_preset(&dock_area, window, cx);

        let floating_host = cx.new(|_| FloatingHost::new(main_window, dock_area.clone()));
        let host_for_tear_out = floating_host.clone();
        PanelStore::set_tear_out_handler(cx, move |panel_name, window, cx| {
            let task = FloatingHost::tear_out(host_for_tear_out.clone(), panel_name, window, cx);
            cx.spawn(async move |_| {
                let _ = task.await;
            })
            .detach();
        });

        let tabs =
            DocumentTabWorkspace::new("ep01.ass", editing_preset.clone(), translation_preset);
        let sidebars = SideBarFrameState::for_window_width(f32::from(window.bounds().size.width));

        Self {
            dock_area,
            _skin: skin,
            floating_host,
            tabs,
            sidebars,
            default_editing: editing_preset,
            last_saved_json: None,
            status_line: "Ready".to_string(),
        }
    }

    pub fn dock_area(&self) -> &Entity<DockArea> {
        &self.dock_area
    }

    pub fn floating_host(&self) -> &Entity<FloatingHost> {
        &self.floating_host
    }

    pub fn tabs(&self) -> &DocumentTabWorkspace {
        &self.tabs
    }

    pub fn tabs_mut(&mut self) -> &mut DocumentTabWorkspace {
        &mut self.tabs
    }

    pub fn sidebars(&self) -> &SideBarFrameState {
        &self.sidebars
    }

    pub fn sidebars_mut(&mut self) -> &mut SideBarFrameState {
        &mut self.sidebars
    }

    pub fn capture_envelope(&self, cx: &mut App) -> WorkspaceEnvelope {
        WorkspaceEnvelope {
            version: ENVELOPE_VERSION,
            preset: self.tabs.active_tab().arrangement.preset.clone(),
            dock: self.dock_area.read(cx).dump(cx),
            floating: FloatingHost::dump_floating(&self.floating_host, cx),
        }
    }

    pub fn capture_envelope_of(ws: &Entity<Self>, cx: &mut App) -> WorkspaceEnvelope {
        let (preset, dock_area, floating_host) = {
            let state = ws.read(cx);
            (
                state.tabs.active_tab().arrangement.preset.clone(),
                state.dock_area.clone(),
                state.floating_host.clone(),
            )
        };
        WorkspaceEnvelope {
            version: ENVELOPE_VERSION,
            preset,
            dock: dock_area.read(cx).dump(cx),
            floating: FloatingHost::dump_floating(&floating_host, cx),
        }
    }

    pub fn save_layout_json(&mut self, cx: &mut Context<Self>) -> Result<String> {
        let env = self.capture_envelope(cx);
        let json = env.to_json()?;
        self.last_saved_json = Some(json.clone());
        self.status_line = format!(
            "Saved layout ({} bytes, {} floating)",
            json.len(),
            env.floating.len()
        );
        cx.notify();
        Ok(json)
    }

    pub fn restore_layout_json(
        &mut self,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<RestoreOutcome>> {
        let outcome = WorkspaceEnvelope::parse_or_reject(raw);
        let target = match &outcome {
            RestoreOutcome::Restored(env) => {
                self.status_line = format!("Restored preset '{}'", env.preset);
                env.clone()
            }
            RestoreOutcome::FellBackToDefault { reason, .. } => {
                self.status_line = format!("Rejected layout ({reason}); restored editing preset");
                self.default_editing.clone()
            }
        };
        let load_res = self
            .dock_area
            .update(cx, |area, cx| area.load(target.dock.clone(), window, cx));
        if let Err(err) = load_res {
            return Task::ready(Err(err));
        }
        let restore_floating =
            FloatingHost::restore_floating(self.floating_host.clone(), target.floating, cx);
        cx.notify();
        cx.spawn(async move |_, _| {
            restore_floating.await?;
            Ok(outcome)
        })
    }

    pub fn tear_out_panel(
        ws: &Entity<Self>,
        panel_name: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle>> {
        let host = ws.read(cx).floating_host.clone();
        FloatingHost::tear_out(host, panel_name, window, cx)
    }

    pub fn dock_back_panel(
        ws: &Entity<Self>,
        panel_name: &'static str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<()> {
        let host = ws.read(cx).floating_host.clone();
        host.update(cx, |host, cx| {
            host.dock_back_in_window(panel_name, window, cx)
        })
    }

    pub fn switch_tab(
        &mut self,
        target_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<TabSwitchOutcome>> {
        let task = self.tabs.switch_to(
            target_index,
            window,
            self.dock_area.clone(),
            self.floating_host.clone(),
            cx,
        );
        cx.notify();
        task
    }

    fn render_sidebar(
        &self,
        edge: SideBarEdge,
        window_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let slot = self.sidebars.slot(edge);
        let panels = slot.panels.clone();
        let active_name = slot.active.clone();
        let open = slot.open;
        let width = slot.width;
        let workspace = cx.entity();

        let mut strip = h_flex()
            .h(px(30.))
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border);

        for name in &panels {
            let title = panel_title(name);
            let is_active = open && active_name.as_deref() == Some(name.as_str());
            let name_owned = name.clone();
            let ws = workspace.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("sb-icon-{edge:?}-{name}")))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_xs()
                    .bg(if is_active {
                        rgb(0x2b3a4d)
                    } else {
                        rgb(0x1b2028)
                    })
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        ws.update(cx, |this, cx| {
                            this.sidebars.click_icon(edge, &name_owned, window_width);
                            cx.notify();
                        });
                    })
                    .child(title),
            );
        }

        if !open {
            return div()
                .id(SharedString::from(format!("sb-closed-{edge:?}")))
                .w(px(0.));
        }

        let body = if panels.is_empty() {
            div()
                .flex_1()
                .p_3()
                .text_xs()
                .text_color(rgb(0x8892a0))
                .child("Drag a panel here")
                .into_any_element()
        } else if let Some(active) = active_name
            .as_deref()
            .and_then(canonical_panel_name)
            .and_then(|name| PanelStore::get(name, cx))
        {
            div().flex_1().min_h_0().child(active).into_any_element()
        } else {
            div().flex_1().into_any_element()
        };

        let container = v_flex()
            .id(SharedString::from(format!("sb-open-{edge:?}")))
            .w(px(width))
            .h_full()
            .bg(cx.theme().background)
            .child(strip)
            .child(body);

        match edge {
            SideBarEdge::Left => container.border_r_1().border_color(cx.theme().border),
            SideBarEdge::Right => container.border_l_1().border_color(cx.theme().border),
        }
    }
}

impl Render for SpikeWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let window_width = f32::from(window.bounds().size.width);
        let workspace = cx.entity();
        let active_tab = self.tabs.active_index();
        let tabs: Vec<(usize, String, bool)> = self
            .tabs
            .tabs()
            .iter()
            .enumerate()
            .map(|(i, t)| (i, t.title.clone(), t.tl_mode))
            .collect();

        let mut tab_strip = h_flex().gap_1().items_center();
        for (ix, title, tl_mode) in tabs {
            let ws = workspace.clone();
            let label = if tl_mode {
                format!("{title} [TL]")
            } else {
                title
            };
            tab_strip = tab_strip.child(
                div()
                    .id(("doc-tab", ix))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_xs()
                    .cursor_pointer()
                    .bg(if ix == active_tab {
                        rgb(0x2b3a4d)
                    } else {
                        rgb(0x1b2028)
                    })
                    .on_click(move |_, window, cx| {
                        let task = ws.update(cx, |this, cx| this.switch_tab(ix, window, cx));
                        cx.spawn(async move |_| {
                            let _ = task.await;
                        })
                        .detach();
                    })
                    .child(label),
            );
        }

        let ws_left = workspace.clone();
        let ws_right = workspace.clone();
        let ws_swap = workspace.clone();
        let ws_float = workspace.clone();
        let ws_save = workspace.clone();
        let ws_load = workspace.clone();

        let toolbar =
            h_flex()
                .h(px(38.))
                .px_2()
                .gap_2()
                .justify_between()
                .items_center()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(tab_strip)
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(Button::new("toggle-left-sb").label("Left SB").on_click(
                            move |_, _, cx| {
                                ws_left.update(cx, |this, cx| {
                                    this.sidebars.toggle(SideBarEdge::Left, window_width);
                                    cx.notify();
                                });
                            },
                        ))
                        .child(Button::new("toggle-right-sb").label("Right SB").on_click(
                            move |_, _, cx| {
                                ws_right.update(cx, |this, cx| {
                                    this.sidebars.toggle(SideBarEdge::Right, window_width);
                                    cx.notify();
                                });
                            },
                        ))
                        .child(
                            Button::new("swap-sb")
                                .label("Swap SB")
                                .on_click(move |_, _, cx| {
                                    ws_swap.update(cx, |this, cx| {
                                        this.sidebars.swap();
                                        cx.notify();
                                    });
                                }),
                        )
                        .child(Button::new("float-qc").label("Float QC").on_click(
                            move |_, window, cx| {
                                let task = SpikeWorkspace::tear_out_panel(
                                    &ws_float,
                                    PANEL_QC_NOTES,
                                    window,
                                    cx,
                                );
                                cx.spawn(async move |_| {
                                    let _ = task.await;
                                })
                                .detach();
                            },
                        ))
                        .child(Button::new("save-layout").label("Save").on_click(
                            move |_, _, cx| {
                                _ = ws_save.update(cx, |this, cx| this.save_layout_json(cx));
                            },
                        ))
                        .child(Button::new("load-layout").label("Restore").on_click(
                            move |_, window, cx| {
                                let saved = ws_load.read(cx).last_saved_json.clone();
                                if let Some(raw) = saved {
                                    let task = ws_load.update(cx, |this, cx| {
                                        this.restore_layout_json(&raw, window, cx)
                                    });
                                    cx.spawn(async move |_| {
                                        let _ = task.await;
                                    })
                                    .detach();
                                }
                            },
                        )),
                );

        let left_sb = self.render_sidebar(SideBarEdge::Left, window_width, cx);
        let right_sb = self.render_sidebar(SideBarEdge::Right, window_width, cx);

        v_flex()
            .id("spike-workspace")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(left_sb)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.dock_area.clone()),
                    )
                    .child(right_sb),
            )
            .child(
                div()
                    .h(px(24.))
                    .px_3()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(rgb(0x8892a0))
                    .child(self.status_line.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, size};
    use gpui_component::Root;
    use gpui_component::dock::{DockPlacement, PanelId};

    use crate::panel::{PANEL_GRID, PANEL_STYLES, find_panel_placement};

    fn open_workspace(
        cx: &mut TestAppContext,
        window_size: gpui::Size<gpui::Pixels>,
    ) -> (Entity<SpikeWorkspace>, VisualTestContext) {
        cx.update(gpui_component::init);
        let mut ws_slot: Option<Entity<SpikeWorkspace>> = None;
        let window = cx.open_window(window_size, |window, cx| {
            let ws = cx.new(|cx| SpikeWorkspace::new(window, cx));
            ws_slot = Some(ws.clone());
            Root::new(ws, window, cx)
        });
        let ws = ws_slot.expect("workspace created");
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        (ws, vcx)
    }

    #[gpui::test]
    async fn dock_regions_and_json_round_trip(cx: &mut TestAppContext) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));

        let saved_json = vcx.update(|_, cx| {
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            qc.update(cx, |p, cx| {
                p.increment(cx);
                p.increment(cx);
                p.set_note("check line 42", cx);
            });
            let area = ws.read(cx).dock_area().read(cx);
            assert!(area.has_dock(DockPlacement::Left));
            assert!(area.has_dock(DockPlacement::Right));
            assert!(area.has_dock(DockPlacement::Bottom));
            assert_eq!(
                find_panel_placement(area, PanelId::from(qc.entity_id())),
                Some(DockPlacement::Right)
            );
            ws.update(cx, |w, cx| w.save_layout_json(cx)).unwrap()
        });

        vcx.update(|window, cx| {
            let dock = ws.read(cx).dock_area().clone();
            dock.update(cx, |area, cx| {
                area.toggle_dock(DockPlacement::Bottom, window, cx);
                area.remove_dock(DockPlacement::Left, window, cx);
            });
            assert!(!dock.read(cx).has_dock(DockPlacement::Left));
            assert!(!dock.read(cx).is_dock_open(DockPlacement::Bottom));
        });

        let restore_task = vcx.update(|window, cx| {
            ws.update(cx, |w, cx| w.restore_layout_json(&saved_json, window, cx))
        });
        vcx.run_until_parked();
        let outcome = restore_task.await.unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored(_)));

        vcx.update(|_, cx| {
            let area = ws.read(cx).dock_area().read(cx);
            assert!(area.has_dock(DockPlacement::Left));
            assert!(area.has_dock(DockPlacement::Right));
            assert!(area.is_dock_open(DockPlacement::Bottom));
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            assert_eq!(qc.read(cx).counter(), 2);
            assert_eq!(qc.read(cx).note(), "check line 42");
        });
    }

    #[gpui::test]
    async fn corrupt_and_empty_envelope_falls_back_keeping_rejected_text(cx: &mut TestAppContext) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));

        let bad_json = "{not-valid-json";
        let task = vcx.update(|window, cx| {
            ws.update(cx, |w, cx| w.restore_layout_json(bad_json, window, cx))
        });
        vcx.run_until_parked();
        let outcome = task.await.unwrap();
        match outcome {
            RestoreOutcome::FellBackToDefault {
                rejected_text,
                reason,
            } => {
                assert_eq!(rejected_text, bad_json);
                assert!(reason.contains("malformed"));
            }
            RestoreOutcome::Restored(_) => panic!("malformed JSON must not restore"),
        }

        let empty_center = r#"{"version":1,"preset":"broken","dock":{"center":{"panel_name":"","children":[],"info":{"panel":null}}},"floating":[]}"#;
        let outcome2 = WorkspaceEnvelope::parse_or_reject(empty_center);
        assert!(matches!(outcome2, RestoreOutcome::FellBackToDefault { .. }));
    }

    #[gpui::test]
    async fn tear_out_and_dock_back_preserves_live_entity_and_subscriptions(
        cx: &mut TestAppContext,
    ) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));
        let main_win_id = vcx.update(|window, _| window.window_handle().window_id().as_u64());

        let qc_entity_id = vcx.update(|_, cx| {
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            qc.update(cx, |p, cx| {
                p.increment(cx);
                p.increment(cx);
                p.increment(cx);
                p.set_note("floating-state", cx);
                p.emit_ping(cx);
            });
            qc.entity_id()
        });
        vcx.run_until_parked();

        let tear_task = vcx
            .update(|window, cx| SpikeWorkspace::tear_out_panel(&ws, PANEL_QC_NOTES, window, cx));
        vcx.run_until_parked();
        let floating_handle = tear_task.await.unwrap();
        let floating_win_id = floating_handle.window_id().as_u64();
        assert_ne!(floating_win_id, main_win_id);

        vcx.update(|_, cx| {
            let area = ws.read(cx).dock_area().read(cx);
            assert_eq!(
                find_panel_placement(area, PanelId::from(qc_entity_id)),
                None
            );
            let host = ws.read(cx).floating_host().read(cx);
            assert!(host.is_floating(PANEL_QC_NOTES));
            assert_eq!(host.floating_count(), 1);
            let live = host.floating_entity(PANEL_QC_NOTES).unwrap();
            assert_eq!(live.entity_id(), qc_entity_id);
            assert_eq!(live.read(cx).counter(), 3);
            assert_eq!(live.read(cx).note(), "floating-state");
        });

        let mut float_vcx = VisualTestContext::from_window(floating_handle, cx);
        float_vcx.update(|window, cx| window.draw(cx).clear(cx));
        float_vcx.update(|_, cx| {
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            qc.update(cx, |p, cx| p.emit_ping(cx));
        });
        float_vcx.run_until_parked();

        vcx.update(|window, cx| {
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            assert_eq!(qc.read(cx).last_render_window_id(), Some(floating_win_id));
            assert_eq!(qc.read(cx).ping_windows(), &[main_win_id, floating_win_id]);

            SpikeWorkspace::dock_back_panel(&ws, PANEL_QC_NOTES, window, cx).unwrap();
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        vcx.update(|_, cx| {
            let host = ws.read(cx).floating_host().read(cx);
            assert_eq!(host.floating_count(), 0);
            let area = ws.read(cx).dock_area().read(cx);
            assert_eq!(
                find_panel_placement(area, PanelId::from(qc_entity_id)),
                Some(DockPlacement::Right)
            );
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            assert_eq!(qc.entity_id(), qc_entity_id);
            assert_eq!(qc.read(cx).counter(), 3);
            qc.update(cx, |p, cx| p.emit_ping(cx));
        });
        vcx.run_until_parked();

        vcx.update(|_, cx| {
            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            assert_eq!(
                qc.read(cx).ping_windows(),
                &[main_win_id, floating_win_id, main_win_id]
            );
        });
    }

    #[gpui::test]
    async fn envelope_save_and_restore_reopens_floating_window(cx: &mut TestAppContext) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));

        let tear_task = vcx
            .update(|window, cx| SpikeWorkspace::tear_out_panel(&ws, PANEL_QC_NOTES, window, cx));
        vcx.run_until_parked();
        let _ = tear_task.await.unwrap();

        let saved_json = vcx.update(|_, cx| {
            let env = SpikeWorkspace::capture_envelope_of(&ws, cx);
            assert_eq!(env.floating.len(), 1);
            assert_eq!(env.floating[0].panel_name, PANEL_QC_NOTES);
            assert_eq!(env.floating[0].last_placement, DockPlacement::Right);
            assert!(env.floating[0].bounds.is_some());
            ws.update(cx, |w, cx| w.save_layout_json(cx)).unwrap()
        });

        vcx.update(|window, cx| {
            SpikeWorkspace::dock_back_panel(&ws, PANEL_QC_NOTES, window, cx).unwrap()
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|_, cx| ws.read(cx).floating_host().read(cx).floating_count()),
            0
        );

        let restore_task = vcx.update(|window, cx| {
            ws.update(cx, |w, cx| w.restore_layout_json(&saved_json, window, cx))
        });
        vcx.run_until_parked();
        let outcome = restore_task.await.unwrap();
        assert!(matches!(outcome, RestoreOutcome::Restored(_)));

        vcx.update(|_, cx| {
            let host = ws.read(cx).floating_host().read(cx);
            assert_eq!(host.floating_count(), 1);
            assert!(host.is_floating(PANEL_QC_NOTES));
        });
    }

    #[gpui::test]
    async fn per_tab_layouts_swap_and_skip_identical_arrangement(cx: &mut TestAppContext) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));
        let initial_bounds = vcx.update(|window, _| window.window_bounds());

        let tab_copy = vcx.update(|_, cx| {
            let live = SpikeWorkspace::capture_envelope_of(&ws, cx);
            ws.update(cx, |w, _| w.tabs_mut().open_tab("ep02.ass", false, live))
        });
        let switch_same =
            vcx.update(|window, cx| ws.update(cx, |w, cx| w.switch_tab(tab_copy, window, cx)));
        vcx.run_until_parked();
        assert_eq!(
            switch_same.await.unwrap(),
            TabSwitchOutcome::SkippedIdenticalArrangement
        );

        let tear_task =
            vcx.update(|window, cx| SpikeWorkspace::tear_out_panel(&ws, PANEL_STYLES, window, cx));
        vcx.run_until_parked();
        let _ = tear_task.await.unwrap();
        assert_eq!(
            vcx.update(|_, cx| ws.read(cx).floating_host().read(cx).floating_count()),
            1
        );

        let tab_tl = vcx.update(|_, cx| {
            let live = SpikeWorkspace::capture_envelope_of(&ws, cx);
            ws.update(cx, |w, _| w.tabs_mut().open_tab("ep03-tl.ass", true, live))
        });
        let switch_tl =
            vcx.update(|window, cx| ws.update(cx, |w, cx| w.switch_tab(tab_tl, window, cx)));
        vcx.run_until_parked();
        assert_eq!(switch_tl.await.unwrap(), TabSwitchOutcome::SwappedLayout);

        vcx.update(|window, cx| {
            assert_eq!(window.window_bounds(), initial_bounds);
            assert!(
                !ws.read(cx)
                    .dock_area()
                    .read(cx)
                    .has_dock(DockPlacement::Left)
            );
            assert_eq!(ws.read(cx).floating_host().read(cx).floating_count(), 0);
        });

        let switch_back =
            vcx.update(|window, cx| ws.update(cx, |w, cx| w.switch_tab(tab_copy, window, cx)));
        vcx.run_until_parked();
        assert_eq!(switch_back.await.unwrap(), TabSwitchOutcome::SwappedLayout);
        vcx.update(|_, cx| {
            assert_eq!(ws.read(cx).floating_host().read(cx).floating_count(), 1);
            assert!(
                ws.read(cx)
                    .floating_host()
                    .read(cx)
                    .is_floating(PANEL_STYLES)
            );
        });
    }

    #[gpui::test]
    fn sidebars_live_entity_move_swap_and_narrow_window_rules(cx: &mut TestAppContext) {
        let (ws, mut vcx) = open_workspace(cx, size(px(1400.), px(900.)));

        vcx.update(|window, cx| {
            let sb = ws.read(cx).sidebars();
            assert!(
                !sb.left.open,
                "narrow 1400px window starts with AI side bar hidden"
            );
            assert!(sb.right.open);

            ws.update(cx, |w, _| {
                w.sidebars_mut().toggle(SideBarEdge::Left, 1400.0)
            });
            assert!(ws.read(cx).sidebars().left.open);
            assert!(
                !ws.read(cx).sidebars().right.open,
                "narrow window hides opposite side bar"
            );

            let wide = SideBarFrameState::for_window_width(2200.0);
            assert!(wide.left.open && wide.right.open);

            let dock_before = ws.read(cx).dock_area().read(cx).dump(cx);
            ws.update(cx, |w, _| w.sidebars_mut().swap());
            assert!(!ws.read(cx).sidebars().ai_on_start);
            assert_eq!(
                ws.read(cx).dock_area().read(cx).dump(cx),
                dock_before,
                "side bars stay outside DockAreaState"
            );

            let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
            let qc_id = qc.entity_id();
            qc.update(cx, |p, cx| p.increment(cx));
            let dock = ws.read(cx).dock_area().clone();
            assert!(ws.update(cx, |w, cx| {
                w.sidebars_mut().move_panel_to_sidebar(
                    PANEL_QC_NOTES,
                    SideBarEdge::Left,
                    &dock,
                    2200.0,
                    window,
                    cx,
                )
            }));
            assert_eq!(
                find_panel_placement(dock.read(cx), PanelId::from(qc_id)),
                None
            );
            assert!(
                ws.read(cx)
                    .sidebars()
                    .left
                    .panels
                    .iter()
                    .any(|p| p == PANEL_QC_NOTES)
            );

            assert!(ws.update(cx, |w, cx| {
                w.sidebars_mut().move_panel_to_dock(
                    PANEL_QC_NOTES,
                    DockPlacement::Bottom,
                    &dock,
                    window,
                    cx,
                )
            }));
            assert_eq!(
                find_panel_placement(dock.read(cx), PanelId::from(qc_id)),
                Some(DockPlacement::Bottom)
            );
            assert_eq!(
                PanelStore::get(PANEL_QC_NOTES, cx)
                    .unwrap()
                    .read(cx)
                    .counter(),
                1
            );
            assert!(
                find_panel_placement(
                    dock.read(cx),
                    PanelId::from(PanelStore::get(PANEL_GRID, cx).unwrap().entity_id())
                ) == Some(DockPlacement::Center)
            );
        });
    }
}
