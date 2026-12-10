#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use gpui_component::dock::{DockPlacement, PanelId};
use gpui_platform::application;
use hikari_docking_spike::envelope::RestoreOutcome;
use hikari_docking_spike::panel::{PANEL_QC_NOTES, PANEL_STYLES, PanelStore, find_panel_placement};
use hikari_docking_spike::sidebars::SideBarEdge;
use hikari_docking_spike::tabs::TabSwitchOutcome;
use hikari_docking_spike::workspace::SpikeWorkspace;

fn main() {
    let scripted = std::env::args().any(|arg| arg == "--scripted");

    application().run(move |cx| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("HikariSub Docking Spike (#1878)".into()),
                ..Default::default()
            }),
            focus: true,
            show: true,
            ..Default::default()
        };

        let opening = cx.open_window(options, |window, cx| {
            let ws = cx.new(|cx| SpikeWorkspace::new(window, cx));
            cx.new(|cx| Root::new(ws, window, cx))
        });

        cx.spawn(async move |cx| {
            let main_handle = opening.await?;
            let specs = cx.update(|cx| {
                main_handle.update(cx, |_, window, _| window.gpu_specs())
            })?;
            println!("gpu_specs={specs:?}");
            println!(
                "os={} arch={} display={:?} wayland_display={:?}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                std::env::var("DISPLAY").ok(),
                std::env::var("WAYLAND_DISPLAY").ok()
            );

            if !scripted {
                return Ok::<_, anyhow::Error>(());
            }

            let t0 = Instant::now();
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;

            let ws = cx.update(|cx| {
                main_handle.update(cx, |root, _, _cx| {
                    root.view()
                        .clone()
                        .downcast::<SpikeWorkspace>()
                        .expect("root wraps SpikeWorkspace")
                })
            })?;

            let (main_win_id, qc_id) = cx.update(|cx| {
                let main_id = main_handle.window_id().as_u64();
                let qc = PanelStore::get(PANEL_QC_NOTES, cx).expect("qc panel");
                qc.update(cx, |p, cx| {
                    p.increment(cx);
                    p.set_note("scripted-live", cx);
                    p.emit_ping(cx);
                });
                (main_id, qc.entity_id())
            });

            let t_tear = Instant::now();
            let tear_task = cx.update(|cx| {
                main_handle.update(cx, |_, window, cx| {
                    SpikeWorkspace::tear_out_panel(&ws, PANEL_QC_NOTES, window, cx)
                })
            })?;
            let floating_handle = tear_task.await?;
            let tear_ms = t_tear.elapsed().as_secs_f64() * 1000.0;
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;

            let (float_win_id, float_bounds, float_specs) = cx.update(|cx| {
                let fid = floating_handle.window_id().as_u64();
                let fbounds = floating_handle
                    .update(cx, |_, w, _| w.window_bounds())
                    .ok();
                let fspecs = floating_handle
                    .update(cx, |_, w, _| w.gpu_specs())
                    .ok()
                    .flatten();
                let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
                qc.update(cx, |p, cx| p.emit_ping(cx));
                (fid, fbounds, fspecs)
            });
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;

            let saved_json = cx.update(|cx| ws.update(cx, |w, cx| w.save_layout_json(cx)))?;
            let t_dock = Instant::now();
            cx.update(|cx| {
                main_handle.update(cx, |_, window, cx| {
                    SpikeWorkspace::dock_back_panel(&ws, PANEL_QC_NOTES, window, cx)
                })
            })??;
            let dock_ms = t_dock.elapsed().as_secs_f64() * 1000.0;
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;

            let t_restore = Instant::now();
            let restore_task = cx.update(|cx| {
                main_handle.update(cx, |_, window, cx| {
                    ws.update(cx, |w, cx| w.restore_layout_json(&saved_json, window, cx))
                })
            })?;
            let restore_outcome = restore_task.await?;
            let restore_ms = t_restore.elapsed().as_secs_f64() * 1000.0;
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;

            let t_tab = Instant::now();
            let tab_copy = cx.update(|cx| {
                let live = SpikeWorkspace::capture_envelope_of(&ws, cx);
                ws.update(cx, |w, _| w.tabs_mut().open_tab("ep02.ass", false, live))
            });
            let same_outcome = cx
                .update(|cx| {
                    main_handle.update(cx, |_, window, cx| {
                        ws.update(cx, |w, cx| w.switch_tab(tab_copy, window, cx))
                    })
                })?
                .await?;
            let tab_tl = cx.update(|cx| {
                let live = SpikeWorkspace::capture_envelope_of(&ws, cx);
                ws.update(cx, |w, _| w.tabs_mut().open_tab("ep03-tl.ass", true, live))
            });
            let tl_outcome = cx
                .update(|cx| {
                    main_handle.update(cx, |_, window, cx| {
                        ws.update(cx, |w, cx| w.switch_tab(tab_tl, window, cx))
                    })
                })?
                .await?;
            let tab_ms = t_tab.elapsed().as_secs_f64() * 1000.0;

            let (pings, counter, sidebar_ok) = cx.update(|cx| {
                let qc = PanelStore::get(PANEL_QC_NOTES, cx).unwrap();
                let dock = ws.read(cx).dock_area().clone();
                let moved = main_handle
                    .update(cx, |_, window, cx| {
                        let a = ws.update(cx, |w, cx| {
                            w.sidebars_mut().move_panel_to_sidebar(
                                PANEL_STYLES,
                                SideBarEdge::Left,
                                &dock,
                                1280.0,
                                window,
                                cx,
                            )
                        });
                        let b = ws.update(cx, |w, cx| {
                            w.sidebars_mut().move_panel_to_dock(
                                PANEL_STYLES,
                                DockPlacement::Right,
                                &dock,
                                window,
                                cx,
                            )
                        });
                        a && b
                    })
                    .unwrap_or(false);
                (
                    qc.read(cx).ping_windows().to_vec(),
                    qc.read(cx).counter(),
                    moved
                        && find_panel_placement(dock.read(cx), PanelId::from(qc_id)).is_none(),
                )
            });

            println!("main_window_id={main_win_id} floating_window_id={float_win_id}");
            println!("floating_bounds={float_bounds:?}");
            println!("floating_gpu_specs={float_specs:?}");
            println!(
                "timings_ms: tear_out={tear_ms:.2} dock_back={dock_ms:.2} restore_envelope={restore_ms:.2} tab_swaps={tab_ms:.2} total={:.2}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
            println!(
                "checks: restore_ok={} same_tab={same_outcome:?} tl_tab={tl_outcome:?} qc_counter={counter} pings={pings:?} sidebar_move_ok={sidebar_ok}",
                matches!(restore_outcome, RestoreOutcome::Restored(_))
            );
            assert!(matches!(restore_outcome, RestoreOutcome::Restored(_)));
            assert_eq!(same_outcome, TabSwitchOutcome::SkippedIdenticalArrangement);
            assert_eq!(tl_outcome, TabSwitchOutcome::SwappedLayout);
            assert_eq!(counter, 1);
            assert!(pings.contains(&main_win_id) && pings.contains(&float_win_id));

            cx.update(|cx| cx.quit());
            Ok::<_, anyhow::Error>(())
        })
        .detach_and_log_err(cx);
    });
}
