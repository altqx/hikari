use std::thread;
use std::time::Duration;

use async_signal::{Signal, Signals};
use futures::StreamExt as _;
use futures::channel::oneshot;
use futures::executor::block_on;
use gpui::{App, AsyncApp};
use rustix::process::{Signal as KillSignal, getpid, kill_process};

/// A system that shuts down waits for the app, which may hang.
const TIME_TO_QUIT: Duration = Duration::from_secs(8);

/// Quits in the usual order when the session or the system ends.
pub(super) fn install(cx: &mut App) {
    let mut signals = match Signals::new([Signal::Term, Signal::Hup]) {
        Ok(signals) => signals,
        Err(error) => {
            eprintln!("cannot listen for the end of the session: {error}");
            return;
        }
    };
    let (ended, session_ended) = oneshot::channel();
    let listening = thread::Builder::new()
        .name("end-signals".into())
        .spawn(move || {
            if block_on(signals.next()).is_none() {
                return;
            }
            let _ = ended.send(());
            thread::sleep(TIME_TO_QUIT);
            let _ = kill_process(getpid(), KillSignal::KILL);
        });
    if let Err(error) = listening {
        eprintln!("cannot listen for the end of the session: {error}");
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        if session_ended.await.is_ok() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}
