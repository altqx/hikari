use std::time::Instant;

use gpui::{App, Window};
use hikari_perf::command::{CommandRequest, CommandResponse};
use hikari_perf::stats::{Distribution, distribution_of};
use serde_json::Value;

/// Result of running a sequence of headless commands through [`CommandDriver`].
#[derive(Debug, Clone)]
pub struct CommandRun {
    pub responses: Vec<CommandResponse>,
    pub latency_ms: Distribution,
}

impl CommandRun {
    pub fn all_ok(&self) -> bool {
        self.responses.iter().all(|r| r.ok)
    }
}

/// Drives [`CommandRequest`] sequences against a headless command handler matching
/// `hikari-shell`'s `dispatch_headless` contract (`Option<&mut Window>`).
pub struct CommandDriver<F> {
    handler: F,
}

impl<F> CommandDriver<F>
where
    F: FnMut(&CommandRequest, Option<&mut Window>, &mut App) -> Result<Value, String>,
{
    pub fn new(handler: F) -> Self {
        Self { handler }
    }

    pub fn dispatch_one(
        &mut self,
        request: &CommandRequest,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> CommandResponse {
        let start = Instant::now();
        let outcome = (self.handler)(request, window, cx);
        let elapsed_ns = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        match outcome {
            Ok(result) => CommandResponse::ok(&request.id, result, elapsed_ns),
            Err(error) => CommandResponse::err(&request.id, error, elapsed_ns),
        }
    }

    /// Runs `requests` against `window` (if present), pumping `request.settle_frames` redraws
    /// after each successful command.
    pub fn run_script(
        &mut self,
        requests: &[CommandRequest],
        mut window: Option<&mut Window>,
        cx: &mut App,
    ) -> CommandRun {
        let mut responses = Vec::with_capacity(requests.len());
        let mut samples_ms = Vec::with_capacity(requests.len());
        for request in requests {
            let response = self.dispatch_one(request, window.as_deref_mut(), cx);
            samples_ms.push(response.elapsed_ns as f64 / 1_000_000.0);
            if response.ok
                && let Some(win) = window.as_deref_mut()
            {
                for _ in 0..request.settle_frames {
                    let clear = win.draw(cx);
                    clear.clear(cx);
                }
            }
            responses.push(response);
        }
        CommandRun {
            responses,
            latency_ms: distribution_of(samples_ms),
        }
    }
}
