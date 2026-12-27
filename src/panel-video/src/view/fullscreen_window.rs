use std::time::Duration;

use gpui::{
    AnyView, Global, WindowBounds, WindowDecorations, WindowId, WindowKind, WindowOptions, point,
    rgba,
};
use hikari_shell::{
    ContextMenuEvent, ContextMenuHost, DialogHost, adopt_window, move_focus_by_tab,
};
use hikari_theme::UiFontStyled as _;

use super::*;

pub const FULLSCREEN_BAR_IDLE_MS: u64 = 2_000;

/// Callback type for [`VideoFullscreenOpener`].
pub type VideoFullscreenOpenerFn = Rc<dyn Fn(i32, Entity<VideoPanelView>, &mut Window, &mut App)>;

/// Global hook opening the separate video full-screen window on `monitor` (`0` = main window's).
pub struct VideoFullscreenOpener(pub VideoFullscreenOpenerFn);

impl Global for VideoFullscreenOpener {}

/// Installs `opener` as the global [`VideoFullscreenOpener`].
pub fn install_video_fullscreen_opener(opener: VideoFullscreenOpenerFn, cx: &mut App) {
    cx.set_global(VideoFullscreenOpener(opener));
}

/// Global answering which monitors the full-screen window can use, the first one first.
pub struct VideoMonitors {
    pub count: fn(&App) -> usize,
    /// The monitor a [`VideoFullscreenOpenerFn`] number means, seen from the main window.
    pub index_for: fn(i32, &Window, &App) -> Option<usize>,
}

impl Global for VideoMonitors {}

/// A way of leaving full screen after which the line at the shown frame may be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullscreenLeave {
    DoubleClick,
    OpenEditor,
}

/// Callback type for [`VideoFullscreenLeaveHandler`]; the window is the main one.
pub type VideoFullscreenLeaveFn =
    Rc<dyn Fn(FullscreenLeave, &Entity<VideoPanelView>, &mut Window, &mut App)>;

/// Global hook run after the video left full screen in one of the [`FullscreenLeave`] ways.
pub struct VideoFullscreenLeaveHandler(pub VideoFullscreenLeaveFn);

impl Global for VideoFullscreenLeaveHandler {}

/// Installs `handler` as the global [`VideoFullscreenLeaveHandler`].
pub fn install_video_fullscreen_leave_handler(handler: VideoFullscreenLeaveFn, cx: &mut App) {
    cx.set_global(VideoFullscreenLeaveHandler(handler));
}

/// Root view hosted in the separate full-screen video window, sharing one [`VideoPanelView`].
pub struct VideoFullscreenRoot {
    panel: Entity<VideoPanelView>,
    focus_handle: FocusHandle,
    context_menu: Entity<ContextMenuHost>,
    dialogs: Entity<DialogHost>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for VideoFullscreenRoot {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Builds the root view for the full-screen video window, wiring focus, close, and context menu.
pub fn video_fullscreen_root(
    panel: Entity<VideoPanelView>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<VideoFullscreenRoot> {
    let win_handle = window.window_handle();
    let win_id = win_handle.window_id();
    let main_window = panel.read(cx).main_window.map(|main| main.window_id());
    adopt_window(window, main_window, cx);
    let (focus_handle, i18n, still_fullscreen, prior_window) = panel.update(cx, |p, _| {
        let active = p.is_fullscreen();
        let prior = if active {
            p.replace_fullscreen_window(win_handle)
        } else {
            None
        };
        (p.fullscreen_focus_handle(), p.i18n_entity(), active, prior)
    });
    if let Some(old) = prior_window
        && old.window_id() != win_id
    {
        cx.defer(move |cx| {
            let _ = old.update(cx, |_, win, _| win.remove_window());
        });
    }
    if !still_fullscreen {
        window.defer(cx, |window, _| window.remove_window());
    }

    let weak_panel = panel.downgrade();
    window.on_window_should_close(cx, move |_window, cx| {
        let weak_panel = weak_panel.clone();
        cx.defer(move |cx| {
            let _ = weak_panel.update(cx, |panel, cx| {
                panel.on_fullscreen_window_closed(win_id, cx);
            });
        });
        true
    });

    let keymap = cx
        .try_global::<KeymapHandle>()
        .map(|h| h.0.read(cx).keymap().clone())
        .unwrap_or_else(Keymap::with_defaults);
    let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
    let context_menu = cx.new(|_| {
        let mut host = ContextMenuHost::new(i18n, keymap);
        host.bind_window(win_id);
        host
    });

    window.focus(&focus_handle, cx);

    cx.new(|cx: &mut Context<VideoFullscreenRoot>| {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&panel, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && this.panel.read(cx).is_fullscreen() {
                window.focus(&this.focus_handle, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &context_menu,
            window,
            |this, _, event: &ContextMenuEvent, window, cx| match event {
                ContextMenuEvent::Opened => {
                    let panel = this.panel.clone();
                    cx.defer(move |cx| {
                        panel.update(cx, |panel, cx| panel.set_fullscreen_menu_open(true, cx));
                    });
                }
                ContextMenuEvent::Closed => {
                    let panel = this.panel.clone();
                    let focus = this.focus_handle.clone();
                    window.defer(cx, move |window, cx| {
                        panel.update(cx, |panel, cx| panel.set_fullscreen_menu_open(false, cx));
                        if panel.read(cx).is_fullscreen() {
                            window.focus(&focus, cx);
                        }
                    });
                }
                ContextMenuEvent::CommandTriggered(_) => {}
            },
        ));
        if let Some(keymap_handle) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            let menu = context_menu.clone();
            subscriptions.push(cx.subscribe(
                &keymap_handle,
                move |_, entity, _: &KeymapChanged, cx| {
                    let next = entity.read(cx).keymap().clone();
                    menu.update(cx, |host, cx| host.set_keymap(next, cx));
                },
            ));
        }
        VideoFullscreenRoot {
            panel,
            focus_handle,
            context_menu,
            dialogs,
            _subscriptions: subscriptions,
        }
    })
}

impl Render for VideoFullscreenRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self
            .panel
            .update(cx, |panel, cx| panel.render_fullscreen_window(window, cx));
        let name = self.panel.read(cx).t("video-full-screen-video", cx);
        let panel_move = self.panel.clone();
        let panel_hover = self.panel.clone();
        let panel_key_down = self.panel.clone();
        let panel_key_up = self.panel.clone();
        let picture = self.focus_handle.clone();
        let panel_menu_key = self.panel.clone();
        div()
            .id("video-fullscreen-root")
            .role(gpui::accesskit::Role::Pane)
            .aria_label(name)
            .relative()
            .size_full()
            .ui_font(cx)
            .bg(rgba(0x0000_00FF))
            .key_context(hikari_shell::VIDEO_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_mouse_move(move |ev: &MouseMoveEvent, _window, cx| {
                panel_move.update(cx, |panel, cx| {
                    panel.fullscreen_pointer_moved(ev.position, cx);
                });
            })
            .on_hover(move |hovered: &bool, _window, cx| {
                if !hovered {
                    panel_hover.update(cx, |panel, _| panel.fullscreen_pointer_left());
                }
            })
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                let on_control = window.focused(cx).is_some_and(|focus| focus != picture);
                if on_control && move_focus_by_tab(ev, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                let chrome = panel_key_down.update(cx, |panel, cx| {
                    let typesetting = panel.is_typesetting_fullscreen();
                    let chrome = typesetting.then(|| panel.tool_chrome(cx)).flatten()?;
                    Some((panel.typesetting_regions.clone(), chrome.typesetting))
                });
                if let Some((regions, chrome)) = chrome
                    && regions.take_key(&ev.keystroke, &chrome, &picture, window, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                panel_key_down.update(cx, |panel, cx| {
                    panel.handle_key_down(ev, window, cx);
                });
            })
            .on_action(
                move |_: &hikari_shell::ShowFocusedContextMenu, window, cx| {
                    panel_menu_key.update(cx, |panel, cx| {
                        panel.show_focused_context_menu(window, cx);
                    });
                },
            )
            .on_key_up(move |ev: &KeyUpEvent, window, cx| {
                panel_key_up.update(cx, |panel, cx| {
                    panel.handle_key_up(ev, window, cx);
                });
            })
            .child(content)
            .child(self.context_menu.clone())
            .child(self.dialogs.clone())
            .children(hikari_shell::question_layer(window, cx))
    }
}

/// Shows the panel's full-screen window on `monitor`, unless it is there already.
pub(super) fn show_on_monitor(
    monitor: i32,
    panel: Entity<VideoPanelView>,
    main_window: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    if !panel.read(cx).is_fullscreen() {
        return;
    }
    let asked = main_window.and_then(|main_window| {
        let panel = panel.clone();
        main_window
            .update(cx, |_, window, cx| {
                let index = cx
                    .try_global::<VideoMonitors>()
                    .and_then(|monitors| (monitors.index_for)(monitor, window, cx));
                let shown = panel.read(cx);
                if shown.fullscreen_window.is_some() && shown.fullscreen_monitor == index {
                    return;
                }
                panel.update(cx, |panel, _| panel.fullscreen_monitor = index);
                open_fullscreen_window(monitor, panel, window, cx);
            })
            .ok()
    });
    if asked.is_none() && panel.read(cx).fullscreen_window.is_none() {
        open_fallback_fullscreen_window(panel, None, cx);
    }
}

pub(super) fn open_fullscreen_window(
    monitor: i32,
    panel: Entity<VideoPanelView>,
    main_window: &mut Window,
    cx: &mut App,
) {
    if let Some(opener) = cx
        .try_global::<VideoFullscreenOpener>()
        .map(|h| Rc::clone(&h.0))
    {
        opener(monitor, panel, main_window, cx);
        return;
    }
    open_fallback_fullscreen_window(panel, Some(main_window), cx);
}

// MUST KILL: fallback until the app installs W19's opener (#2382)
pub(super) fn open_fallback_fullscreen_window(
    panel: Entity<VideoPanelView>,
    main_window: Option<&Window>,
    cx: &mut App,
) {
    let display = main_window
        .and_then(|win| win.display(cx))
        .or_else(|| cx.primary_display());
    let bounds = display
        .as_ref()
        .map(|d| d.bounds())
        .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(720.0))));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Fullscreen(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::Normal,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.as_ref().map(|d| d.id()),
        window_decorations: Some(WindowDecorations::Client),
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        thermal_frame_interval: None,
        ..Default::default()
    };
    let panel_for_root = panel.clone();
    let opening = cx.open_window(options, move |window, cx| {
        video_fullscreen_root(panel_for_root, window, cx)
    });
    cx.spawn(async move |cx| match opening.await {
        Ok(handle) => {
            let any: AnyWindowHandle = handle.into();
            cx.update(|cx| {
                if panel.read(cx).is_fullscreen() {
                    panel.update(cx, |p, _| p.set_fullscreen_window(any));
                } else {
                    let _ = any.update(cx, |_, win, _| win.remove_window());
                }
            });
        }
        Err(_) => {
            cx.update(|cx| {
                panel.update(cx, |p, cx| p.exit_fullscreen_in_window(None, cx));
            });
        }
    })
    .detach();
}

impl VideoPanelView {
    /// Stores the opened full-screen window handle so leaving full screen can close it.
    pub fn set_fullscreen_window(&mut self, handle: AnyWindowHandle) {
        self.fullscreen_window = Some(handle);
    }

    /// Playback position and the start of the last frame, in milliseconds.
    pub fn time_and_length_ms(&self, cx: &App) -> Option<(i64, i64)> {
        let last_frame = self.active_meta(cx)?.frame_count.saturating_sub(1).max(0);
        Some((self.pts_ms, self.frame_pts_ms(last_frame, cx)?))
    }

    pub(super) fn leave_fullscreen_for(
        &mut self,
        leave: FullscreenLeave,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !self.fullscreen {
            return;
        }
        self.exit_fullscreen_in_window(window, cx);
        let (Some(main), Some(handler)) = (
            self.main_window,
            cx.try_global::<VideoFullscreenLeaveHandler>()
                .map(|h| Rc::clone(&h.0)),
        ) else {
            return;
        };
        let panel = cx.entity();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| handler(leave, &panel, window, cx));
        });
    }

    pub fn fullscreen_window(&self) -> Option<AnyWindowHandle> {
        self.fullscreen_window
    }

    pub(super) fn replace_fullscreen_window(
        &mut self,
        handle: AnyWindowHandle,
    ) -> Option<AnyWindowHandle> {
        self.fullscreen_window.replace(handle)
    }

    pub(super) fn is_fullscreen_window(&self, window: &Window) -> bool {
        self.fullscreen_window
            .is_some_and(|h| h.window_id() == window.window_handle().window_id())
    }

    pub(super) fn fullscreen_focus_handle(&self) -> FocusHandle {
        self.fullscreen_focus_handle.clone()
    }

    pub(super) fn i18n_entity(&self) -> Entity<I18nEntity> {
        self.i18n.clone()
    }

    pub fn fullscreen_pointer_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.fullscreen || self.fullscreen_last_pointer == Some(position) {
            return;
        }
        self.fullscreen_last_pointer = Some(position);
        self.wake_fullscreen_bar(cx);
    }

    pub(super) fn fullscreen_pointer_left(&mut self) {
        self.fullscreen_last_pointer = None;
    }

    pub(super) fn fullscreen_key_pressed(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.fullscreen && key != "space" {
            self.wake_fullscreen_bar(cx);
        }
    }

    pub fn set_fullscreen_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.context_menu_open == open {
            return;
        }
        self.context_menu_open = open;
        if !open && self.fullscreen {
            self.fullscreen_bar_awake = true;
            self.restart_fullscreen_idle_timer(cx);
        }
        cx.notify();
    }

    pub(super) fn wake_fullscreen_bar(&mut self, cx: &mut Context<Self>) {
        let changed = !self.fullscreen_bar_awake;
        self.fullscreen_bar_awake = true;
        self.restart_fullscreen_idle_timer(cx);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn restart_fullscreen_idle_timer(&mut self, cx: &mut Context<Self>) {
        self.fullscreen_idle_task = None;
        if !self.fullscreen {
            return;
        }
        let delay = Duration::from_millis(FULLSCREEN_BAR_IDLE_MS);
        self.fullscreen_idle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |panel, cx| {
                panel.fullscreen_idle_task = None;
                if panel.fullscreen && panel.fullscreen_bar_awake {
                    panel.fullscreen_bar_awake = false;
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn on_fullscreen_window_closed(&mut self, win_id: WindowId, cx: &mut Context<Self>) {
        let matches = self
            .fullscreen_window
            .is_some_and(|h| h.window_id() == win_id);
        if matches {
            self.fullscreen_window = None;
        }
        if self.fullscreen && (matches || self.fullscreen_window.is_none()) {
            self.exit_fullscreen_in_window(None, cx);
        }
    }

    /// Renders the video stage and optional full-screen strip inside the full-screen window.
    pub fn render_fullscreen_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.show_asked_jump_to(window, cx);
        let mut root = div()
            .id("video-fullscreen-window")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(0x0000_00FF));
        if !self.fullscreen {
            return root;
        }
        self.stage.borrow_mut().fit_wanted = false;
        self.schedule_vsync_tick(window, cx);

        let pal = TransportPalette::from_app(cx);
        let meta = self.active_meta(cx);
        let frame_count = meta.as_ref().map_or(0, |m| m.frame_count.max(0));
        let has_video = meta.is_some();

        let mut stage_wrap = self
            .render_stage_wrap(&pal, has_video, cx)
            .children(self.render_seeking(cx))
            .children(self.render_undecodable_frame(window, cx))
            .children(self.render_fullscreen_progress(window, cx));
        let hint = self.render_fullscreen_hint(cx);
        root = root.child(self.slider_drag_tracker(cx));

        let fs_bar_shown = self.fullscreen_bar_shown();
        let fs_bar_over = self.fullscreen_bar_over_video();
        match self.fullscreen_mode {
            FullscreenMode::Simple if fs_bar_shown => {
                let strip =
                    self.render_fullscreen_strip(fs_bar_over, has_video, frame_count, window, cx);
                if fs_bar_over {
                    stage_wrap = stage_wrap
                        .child(div().absolute().bottom_0().left_0().right_0().child(strip));
                    root.child(stage_wrap.children(hint))
                } else {
                    root.child(stage_wrap.children(hint)).child(strip)
                }
            }
            FullscreenMode::Typesetting => {
                let Some(chrome) = self.tool_chrome(cx).map(|chrome| chrome.typesetting) else {
                    return root.child(stage_wrap.children(hint));
                };
                let regions = &self.typesetting_regions;
                let region = |focus: &FocusHandle, pane: AnyView| {
                    div().flex_shrink_0().track_focus(focus).child(pane)
                };
                let split = || div().flex_shrink_0().bg(pal.line);
                let picture = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(stage_wrap.children(hint).min_h_0())
                    .child(split().h(px(1.0)).w_full())
                    .child(region(&regions.line_box, chrome.line_box));
                let body = div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(chrome.rail)
                    .child(split().w(px(1.0)).h_full())
                    .child(picture)
                    .child(split().w(px(1.0)).h_full())
                    .child(region(&regions.inspector, chrome.inspector).h_full());
                root.bg(pal.panel)
                    .child(region(&regions.top, chrome.top))
                    .child(split().h(px(1.0)).w_full())
                    .child(body)
                    .child(split().h(px(1.0)).w_full())
                    .child(region(&regions.status, chrome.status))
            }
            FullscreenMode::Simple => root.child(stage_wrap.children(hint)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use gpui::{Keystroke, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nHandle, SettingsEntity, VideoFullscreenRequest, WorkspaceEntity, command_window,
        dialog_host_for, install_shell_globals, register_shell_window, route_shell_keys,
        shell_window_of,
    };

    use super::*;

    struct DockedPanel(Entity<VideoPanelView>);

    impl Render for DockedPanel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            route_shell_keys(div().size_full()).child(self.0.clone())
        }
    }

    #[gpui::test]
    fn tab_in_the_docked_panel_moves_the_focus_and_leaves_the_full_screen_bar(
        cx: &mut TestAppContext,
    ) {
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            crate::commands::register_video_commands(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            cx.new(|_| I18nEntity::bundled())
        });
        let (root, vcx) = cx.add_window_view(|_, cx| {
            DockedPanel(cx.new(|cx| VideoPanelView::new(hikari_settings::WindowId(0), i18n, cx)))
        });
        let view = root.read_with(vcx, |root, _| root.0.clone());
        let (panel, seek_bar, bar_mode) = view.update(vcx, |v, cx| {
            let _ = v.set_dummy_video(1280, 720, cx);
            (
                v.focus_handle.clone(),
                v.seek_focus.clone(),
                v.fullscreen_settings.bar_mode,
            )
        });
        vcx.update(|window, cx| window.focus(&panel, cx));
        vcx.run_until_parked();

        vcx.simulate_keystrokes("tab");
        assert!(vcx.update(|window, _| seek_bar.is_focused(window)));
        vcx.simulate_keystrokes("tab");
        assert!(!vcx.update(|window, _| seek_bar.is_focused(window)));
        view.read_with(vcx, |v, _| {
            assert_eq!(v.fullscreen_settings.bar_mode, bar_mode);
        });
    }

    #[gpui::test]
    fn fullscreen_window_opener_idle_timer_and_leave_paths(cx: &mut TestAppContext) {
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings));
            cx.set_global(I18nHandle(i18n.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(hikari_shell::WorkspaceHandle(workspace));
            i18n
        });
        let (view, vcx) = cx.add_window_view(|_window, cx| {
            VideoPanelView::new(hikari_settings::WindowId(0), i18n, cx)
        });
        let shell_window = vcx.update(register_shell_window);

        let opened_calls: Rc<RefCell<Vec<(i32, WindowId)>>> = Rc::default();
        let calls_for_hook = Rc::clone(&opened_calls);
        let main_id = vcx.update(|win, cx| {
            install_video_fullscreen_opener(
                Rc::new(move |monitor, panel, main_win, cx| {
                    calls_for_hook
                        .borrow_mut()
                        .push((monitor, main_win.window_handle().window_id()));
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::Fullscreen(Bounds::new(
                            point(px(0.0), px(0.0)),
                            size(px(1280.0), px(720.0)),
                        ))),
                        titlebar: None,
                        ..Default::default()
                    };
                    let panel_for_root = panel.clone();
                    let opening = cx.open_window(options, move |win, cx| {
                        video_fullscreen_root(panel_for_root, win, cx)
                    });
                    cx.spawn(async move |cx| {
                        if let Ok(handle) = opening.await {
                            cx.update(|cx| {
                                panel.update(cx, |p, _| p.set_fullscreen_window(handle.into()));
                            });
                        }
                    })
                    .detach();
                }),
                cx,
            );
            win.window_handle().window_id()
        });

        let left: Rc<RefCell<Vec<(FullscreenLeave, WindowId)>>> = Rc::default();
        let left_for_hook = Rc::clone(&left);
        vcx.update(|_, cx| {
            install_video_fullscreen_leave_handler(
                Rc::new(move |leave, panel, main, cx| {
                    assert!(!panel.read(cx).is_fullscreen());
                    left_for_hook
                        .borrow_mut()
                        .push((leave, main.window_handle().window_id()));
                }),
                cx,
            );
        });

        view.update(vcx, |v, cx| {
            let _ = v.set_dummy_video(1280, 720, cx);
            v.set_playing(true, None, cx);
            v.enter_fullscreen_in_window(None, cx);
        });
        vcx.run_until_parked();

        assert_eq!(*opened_calls.borrow(), vec![(0, main_id)]);
        assert!(!vcx.update(|win, _| win.is_fullscreen()));
        let fs_handle = view.read_with(vcx, |v, _| {
            assert!(v.is_fullscreen());
            assert!(v.fullscreen_bar_shown());
            assert!(!v.fullscreen_pointer_hidden());
            v.fullscreen_window().expect("fullscreen window handle")
        });
        assert_ne!(fs_handle.window_id(), main_id);
        assert_eq!(
            vcx.update(|_, cx| shell_window_of(fs_handle.window_id(), cx)),
            Some(shell_window)
        );
        let commands_act_on = fs_handle
            .update(vcx, |_, win, cx| command_window(Some(win), cx))
            .expect("full-screen window");
        assert_eq!(commands_act_on, Some(shell_window));
        assert!(vcx.update(|_, cx| dialog_host_for(fs_handle.window_id(), cx).is_some()));

        vcx.executor()
            .advance_clock(Duration::from_millis(FULLSCREEN_BAR_IDLE_MS));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert!(!v.fullscreen_bar_shown());
            assert!(v.fullscreen_pointer_hidden());
        });

        view.update(vcx, |v, _| {
            v.fullscreen_mode = FullscreenMode::Typesetting;
        });
        view.read_with(vcx, |v, _| {
            assert!(!v.fullscreen_pointer_hidden());
        });
        let picture_has_keyboard = fs_handle
            .update(vcx, |_, win, cx| {
                view.update(cx, |v, cx| {
                    win.focus(&v.typesetting_regions.top, cx);
                    v.apply_fullscreen_request(VideoFullscreenRequest::Simple, Some(&mut *win), cx);
                    v.fullscreen_focus_handle.is_focused(win)
                })
            })
            .expect("full-screen window");
        assert!(picture_has_keyboard);

        view.update(vcx, |v, cx| {
            v.fullscreen_pointer_moved(point(px(20.0), px(30.0)), cx);
        });
        view.read_with(vcx, |v, _| {
            assert!(v.fullscreen_bar_shown());
            assert!(!v.fullscreen_pointer_hidden());
        });

        vcx.executor()
            .advance_clock(Duration::from_millis(FULLSCREEN_BAR_IDLE_MS / 2));
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.fullscreen_pointer_moved(point(px(20.0), px(30.0)), cx);
        });
        vcx.executor()
            .advance_clock(Duration::from_millis(FULLSCREEN_BAR_IDLE_MS / 2));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert!(!v.fullscreen_bar_shown());
            assert!(v.fullscreen_pointer_hidden());
        });

        view.update(vcx, |v, cx| {
            v.set_fullscreen_menu_open(true, cx);
            v.set_fullscreen_pointer_over_bar(true, cx);
        });
        vcx.executor()
            .advance_clock(Duration::from_millis(FULLSCREEN_BAR_IDLE_MS * 2));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert!(v.fullscreen_bar_shown());
            assert!(!v.fullscreen_pointer_hidden());
        });

        view.update(vcx, |v, cx| {
            v.set_fullscreen_menu_open(false, cx);
            v.set_fullscreen_pointer_over_bar(false, cx);
        });
        view.read_with(vcx, |v, _| assert!(v.fullscreen_bar_shown()));
        vcx.executor()
            .advance_clock(Duration::from_millis(FULLSCREEN_BAR_IDLE_MS));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| assert!(!v.fullscreen_bar_shown()));

        let tab = KeyDownEvent {
            keystroke: Keystroke::parse("tab").expect("tab keystroke"),
            is_held: false,
            prefer_character_input: false,
            numpad: false,
        };
        let bar_mode = view.read_with(vcx, |v, _| v.fullscreen_settings.bar_mode);
        let _ = fs_handle.update(vcx, |_, win, cx| {
            view.update(cx, |v, cx| v.handle_key_down(&tab, win, cx));
        });
        view.read_with(vcx, |v, _| {
            assert_ne!(v.fullscreen_settings.bar_mode, bar_mode);
        });

        let pick_cancelled = Arc::new(AtomicBool::new(false));
        let pick_flag = Arc::clone(&pick_cancelled);
        vcx.update(|_, cx| {
            let _ = VideoOverlayRegistry::begin_point_pick_global(
                None,
                Box::new(move |picked, _| {
                    if picked.is_none() {
                        pick_flag.store(true, Ordering::SeqCst);
                    }
                }),
                cx,
            );
        });

        let esc = KeyDownEvent {
            keystroke: Keystroke::parse("escape").expect("escape keystroke"),
            is_held: false,
            prefer_character_input: false,
            numpad: false,
        };
        let _ = fs_handle.update(vcx, |_, win, cx| {
            view.update(cx, |v, cx| v.handle_key_down(&esc, win, cx));
        });
        vcx.run_until_parked();
        assert!(pick_cancelled.load(Ordering::SeqCst));
        view.read_with(vcx, |v, _| assert!(v.is_fullscreen()));

        view.update(vcx, |v, cx| {
            v.set_association_offer(
                Some(AssociationOfferPrompt {
                    text: "Load associated subtitles?".into(),
                    ..Default::default()
                }),
                cx,
            );
        });
        let _ = fs_handle.update(vcx, |_, win, cx| {
            view.update(cx, |v, cx| v.handle_key_down(&esc, win, cx));
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert!(!v.is_fullscreen());
            assert!(v.fullscreen_window().is_none());
            assert!(v.association_offer().is_some());
        });
        assert!(left.borrow().is_empty());

        vcx.update(|_, cx| {
            cx.set_global(VideoMonitors {
                count: |_| 2,
                index_for: |monitor, _, _| usize::try_from(monitor.max(0)).ok(),
            });
        });
        view.update(vcx, |v, cx| v.enter_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        let first = view.read_with(vcx, |v, _| v.fullscreen_window().expect("first monitor"));
        for monitor in [1, 1] {
            view.update(vcx, |v, cx| v.enter_fullscreen_on(monitor, None, cx));
            vcx.run_until_parked();
        }
        assert_eq!(
            opened_calls.borrow()[1..],
            [(0, main_id), (1, main_id)],
            "choosing the monitor it is on opens nothing"
        );
        assert!(first.update(vcx, |_, _, _| ()).is_err());
        view.read_with(vcx, |v, _| {
            assert!(v.is_fullscreen());
            assert_eq!(v.fullscreen_monitor, Some(1));
        });
        view.update(vcx, |v, cx| {
            v.leave_fullscreen_for(FullscreenLeave::DoubleClick, None, cx);
        });
        vcx.run_until_parked();
        assert_eq!(
            *left.borrow(),
            vec![(FullscreenLeave::DoubleClick, main_id)]
        );
    }
}
