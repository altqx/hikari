#![forbid(unsafe_code)]

mod driver;
mod platform;

use std::any::Any;
use std::cell::RefCell;
use std::future::Future;
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::rc::Rc;

use futures::FutureExt as _;

use gpui::{
    AnyView, App, AppContext, Application, AsyncApp, Bounds, Entity, Pixels, Render, Result, Size,
    Window, WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

pub use driver::{CommandDriver, CommandRun};
pub use hikari_perf::command::{
    CommandRequest, CommandResponse, PERF_COMMAND_OUT_ENV, PERF_COMMANDS_ENV,
};
pub use platform::{OffscreenFrame, render_scene_rgba};

use platform::{CaptureSlot, OffscreenPlatform};

/// Async handle passed into [`run_headless`] and [`run_headless_no_gpu`].
pub struct HeadlessSession {
    capture: Rc<CaptureSlot>,
    app: AsyncApp,
}

impl HeadlessSession {
    pub fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        self.app.update(f)
    }

    /// Opens an offscreen window of `dimensions` and draws its initial frame.
    pub async fn open_window<V: Render + 'static>(
        &self,
        dimensions: Size<Pixels>,
        build_root: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Result<WindowHandle<V>> {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: dimensions,
        };
        let task = self.app.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                build_root,
            )
        });
        let handle = task.await?;
        self.draw_window(handle)?;
        Ok(handle)
    }

    pub fn update_window<V: 'static, R>(
        &self,
        handle: WindowHandle<V>,
        f: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R> {
        self.app.update(|cx| cx.update_window(handle.into(), f))
    }

    pub fn draw_window<V: 'static>(&self, handle: WindowHandle<V>) -> Result<()> {
        self.update_window(handle, |_, window, _| {
            window.refresh();
        })?;
        self.capture.pump_frame();
        Ok(())
    }

    pub fn capture_frame<V: 'static>(&self, handle: WindowHandle<V>) -> Result<OffscreenFrame> {
        self.draw_window(handle)?;
        if let Some(err) = self.capture.last_error.borrow().clone() {
            return Err(gpui::private::anyhow::anyhow!(
                "offscreen readback failed: {err}"
            ));
        }
        self.capture
            .last_frame
            .borrow()
            .clone()
            .ok_or_else(|| gpui::private::anyhow::anyhow!("no offscreen frame was captured"))
    }

    pub fn draw_count(&self) -> usize {
        *self.capture.draw_count.borrow()
    }
}

/// Runs an async GPUI test closure on a headless platform with offscreen pixel readback enabled.
pub fn run_headless<R, Fut, F>(body: F) -> Result<R>
where
    R: 'static,
    Fut: Future<Output = Result<R>> + 'static,
    F: FnOnce(HeadlessSession) -> Fut + 'static,
{
    run_headless_with_readback(true, body)
}

/// Runs an async GPUI test closure on a headless platform without creating a GPU readback target.
pub fn run_headless_no_gpu<R, Fut, F>(body: F) -> Result<R>
where
    R: 'static,
    Fut: Future<Output = Result<R>> + 'static,
    F: FnOnce(HeadlessSession) -> Fut + 'static,
{
    run_headless_with_readback(false, body)
}

fn run_headless_with_readback<R, Fut, F>(enable_readback: bool, body: F) -> Result<R>
where
    R: 'static,
    Fut: Future<Output = Result<R>> + 'static,
    F: FnOnce(HeadlessSession) -> Fut + 'static,
{
    let capture = CaptureSlot::new();
    let platform = Rc::new(OffscreenPlatform::new(Rc::clone(&capture), enable_readback));
    type Outcome<T> = std::result::Result<Result<T>, Box<dyn Any + Send>>;
    let outcome: Rc<RefCell<Option<Outcome<R>>>> = Rc::new(RefCell::new(None));
    let outcome_slot = Rc::clone(&outcome);

    Application::with_platform(platform).run(move |cx: &mut App| {
        cx.spawn(async move |cx: &mut AsyncApp| {
            let session = HeadlessSession {
                capture: Rc::clone(&capture),
                app: cx.clone(),
            };
            let result = AssertUnwindSafe(body(session)).catch_unwind().await;
            *outcome_slot.borrow_mut() = Some(result);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    match outcome.borrow_mut().take() {
        Some(Ok(result)) => result,
        Some(Err(payload)) => resume_unwind(payload),
        None => Err(gpui::private::anyhow::anyhow!(
            "headless app did not launch"
        )),
    }
}

/// Asserts that `actual` RGBA is within `tolerance` per channel of `expected`.
pub fn assert_pixel_near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
    for (channel, (a, e)) in actual.into_iter().zip(expected).enumerate() {
        let diff = a.abs_diff(e);
        assert!(
            diff <= tolerance,
            "channel {channel}: expected {expected:?}, got {actual:?} (diff {diff} > {tolerance})"
        );
    }
}

/// Convenience helper returning a `Size<Pixels>` from integer dimensions.
pub fn viewport(width: u32, height: u32) -> Size<Pixels> {
    size(px(width as f32), px(height as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, div, prelude::*, rgb};
    use serde_json::json;

    struct SplitColors {
        swapped: bool,
    }

    impl Render for SplitColors {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let (left, right) = if self.swapped {
                (rgb(0x0000ff), rgb(0xff0000))
            } else {
                (rgb(0xff0000), rgb(0x0000ff))
            };
            div()
                .flex()
                .flex_row()
                .size_full()
                .child(div().w_1_2().h_full().bg(left))
                .child(div().w_1_2().h_full().bg(right))
        }
    }

    #[test]
    fn offscreen_pixel_readback_captures_gpui_layout_and_command_updates() {
        let result = run_headless(|session| async move {
            let root_slot: Rc<RefCell<Option<Entity<SplitColors>>>> = Rc::new(RefCell::new(None));
            let root_slot_init = Rc::clone(&root_slot);
            let win = session
                .open_window(viewport(64, 32), move |_, cx| {
                    let entity = cx.new(|_| SplitColors { swapped: false });
                    *root_slot_init.borrow_mut() = Some(entity.clone());
                    entity
                })
                .await?;
            let root = root_slot.borrow().clone().expect("root view created");
            let before = session.capture_frame(win)?;
            assert_eq!((before.width, before.height), (64, 32));
            assert_pixel_near(before.pixel(8, 16), [255, 0, 0, 255], 2);
            assert_pixel_near(before.pixel(48, 16), [0, 0, 255, 255], 2);

            let requests = vec![
                CommandRequest::new("TEST_SWAP_COLORS").with_settle_frames(1),
                CommandRequest::new("TEST_UNKNOWN"),
            ];
            let run = session.update_window(win, |_, window, cx| {
                let mut driver = CommandDriver::new(|req, _win, cx| match req.id.as_str() {
                    "TEST_SWAP_COLORS" => {
                        let swapped = root.update(cx, |view, cx| {
                            view.swapped = !view.swapped;
                            cx.notify();
                            view.swapped
                        });
                        Ok(json!({ "swapped": swapped }))
                    }
                    other => Err(format!("unknown command: {other}")),
                });
                driver.run_script(&requests, Some(window), cx)
            })?;
            assert_eq!(run.responses.len(), 2);
            assert!(run.responses[0].ok);
            assert_eq!(run.responses[0].result, json!({ "swapped": true }));
            assert!(!run.responses[1].ok);

            let after = session.capture_frame(win)?;
            assert_pixel_near(after.pixel(8, 16), [0, 0, 255, 255], 2);
            assert_pixel_near(after.pixel(48, 16), [255, 0, 0, 255], 2);
            Ok(())
        });
        result.expect("headless offscreen readback test");
    }

    #[test]
    fn windowless_command_driver_runs_without_gpu() {
        let result = run_headless_no_gpu(|session| async move {
            let mut count = 0usize;
            let mut driver = CommandDriver::new(|req, window, _cx| {
                assert!(window.is_none());
                if req.id == "APP_PING" {
                    count += 1;
                    Ok(json!({ "count": count }))
                } else {
                    Err("unsupported".into())
                }
            });
            let requests = vec![
                CommandRequest::new("APP_PING"),
                CommandRequest::new("APP_PING"),
            ];
            let run = session.update(|cx| driver.run_script(&requests, None, cx));
            assert!(run.all_ok());
            assert_eq!(run.responses.len(), 2);
            assert_eq!(run.responses[1].result, json!({ "count": 2 }));
            Ok(())
        });
        result.expect("windowless driver test");
    }
}
