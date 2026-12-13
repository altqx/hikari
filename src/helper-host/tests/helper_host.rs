#![forbid(unsafe_code)]

use hikari_helper_framing::{Decoder, Header, Outcome, encode, kind};
use hikari_helper_host::{Event, HelperHost, HostError, HostEvent, Limits, State};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const TEST_HELPER: &str = env!("CARGO_BIN_EXE_hikari-test-helper");

fn wait_for(mut done: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !done() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    done()
}

#[derive(Clone, Default)]
struct Results {
    events: Arc<Mutex<Vec<Result<Event, HostError>>>>,
}

impl Results {
    fn handler(&self) -> impl FnMut(Result<Event, HostError>) + Send + 'static {
        let events = Arc::clone(&self.events);
        move |event| {
            events.lock().unwrap().push(event);
        }
    }

    fn resolved(&self) -> bool {
        let guard = self.events.lock().unwrap();
        matches!(
            guard.last(),
            Some(Err(_))
                | Some(Ok(Event {
                    kind: kind::TERMINAL,
                    ..
                }))
        )
    }

    fn snapshot(&self) -> Vec<Result<Event, HostError>> {
        self.events.lock().unwrap().clone()
    }
}

fn start_helper(args: &[&str], limits: Limits) -> HelperHost {
    let host = HelperHost::new(TEST_HELPER, args, 1, limits);
    host.start();
    host
}

// parity: HelperHostTest.HandshakeThenRoundTrip
#[test]
fn handshake_then_round_trip() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    assert_eq!(host.helper_name(), "test-helper");
    assert!(host.session() > 0);
    assert!(host.process_id() > 0);

    let results = Results::default();
    assert!(host.request(1, b"echo:hello", results.handler()).is_ok());
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));

    let events = results.snapshot();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].as_ref().unwrap().kind, kind::REPLY);
    assert_eq!(events[0].as_ref().unwrap().payload, b"hello");
    assert_eq!(events[1].as_ref().unwrap().kind, kind::TERMINAL);
    assert_eq!(events[1].as_ref().unwrap().outcome, Outcome::Ok);
    assert_eq!(host.outstanding(), 0);
}

// parity: HelperHostTest.AnEventWaitsBehindRunningWorkAndReachesTheEventHandler
#[test]
fn an_event_waits_behind_running_work_and_reaches_the_event_handler() {
    let host = start_helper(&["--events"], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));

    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let make_cb = |order: &Arc<Mutex<Vec<String>>>| {
        let order = Arc::clone(order);
        move |event: Result<Event, HostError>| {
            if let Ok(event) = event {
                let mut guard = order.lock().unwrap();
                if event.kind == kind::REPLY {
                    guard.push(String::from_utf8_lossy(&event.payload).into_owned());
                } else if event.kind == kind::TERMINAL {
                    guard.push(if event.outcome == Outcome::Ok {
                        "ok".into()
                    } else {
                        "not ok".into()
                    });
                }
            }
        }
    };

    assert!(host.request(1, b"echo:first", make_cb(&order)).is_ok());
    assert!(host.push(2, b"saved", make_cb(&order)).is_ok());
    assert!(host.request(1, b"echo:last", make_cb(&order)).is_ok());
    assert!(wait_for(
        || order.lock().unwrap().len() == 6,
        Duration::from_secs(10)
    ));
    assert_eq!(
        *order.lock().unwrap(),
        vec!["first", "ok", "event:saved", "ok", "last", "ok"]
    );
    assert_eq!(host.outstanding(), 0);
}

// parity: HelperHostTest.IncompatibleHelperIsRefusedBeforeAnyWork
#[test]
fn incompatible_helper_is_refused_before_any_work() {
    let refused_version = Arc::new(AtomicUsize::new(0));
    let rv = Arc::clone(&refused_version);
    let host = HelperHost::new(TEST_HELPER, ["--version", "2"], 1, Limits::default())
        .with_lifecycle(move |ev| {
            if let HostEvent::Refused(v) = ev {
                rv.store(v as usize, Ordering::SeqCst);
            }
        });
    host.start();
    assert!(wait_for(
        || host.state() == State::Refused,
        Duration::from_secs(10)
    ));
    assert_eq!(refused_version.load(Ordering::SeqCst), 2);
    let results = Results::default();
    assert_eq!(
        host.request(1, b"echo:x", results.handler()),
        Err(HostError::NotReady)
    );
}

// parity: HelperHostTest.CrashResolvesEveryPendingRequestOnce
#[test]
fn crash_resolves_every_pending_request_once() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let crashing = Results::default();
    let queued = Results::default();
    let call_id = Arc::new(AtomicU64::new(0));
    let call_cb = Arc::clone(&call_id);
    let crashing_events = Arc::clone(&crashing.events);
    let id = host
        .request(1, b"crash-after-service", move |event| {
            if let Ok(ref ev) = event
                && ev.kind == kind::SERVICE
            {
                call_cb.store(ev.call, Ordering::SeqCst);
                return;
            }
            crashing_events.lock().unwrap().push(event);
        })
        .unwrap();
    assert!(wait_for(
        || call_id.load(Ordering::SeqCst) != 0,
        Duration::from_secs(10)
    ));
    assert!(host.request(1, b"echo:never", queued.handler()).is_ok());
    assert!(host.answer(id, call_id.load(Ordering::SeqCst), Outcome::Ok, &[]));
    assert!(wait_for(
        || host.state() == State::Lost && crashing.resolved() && queued.resolved(),
        Duration::from_secs(10)
    ));
    assert_eq!(crashing.snapshot(), vec![Err(HostError::HelperLost)]);
    assert_eq!(queued.snapshot(), vec![Err(HostError::HelperLost)]);
    let after = Results::default();
    assert_eq!(
        host.request(1, b"echo:x", after.handler()),
        Err(HostError::NotReady)
    );
}

// parity: HelperHostTest.AHelperThatCannotStartIsLostAndItsOwnerMayDeleteItThen
#[test]
fn a_helper_that_cannot_start_is_lost_and_its_owner_may_delete_it_then() {
    let missing = std::env::temp_dir().join("hikari-no-such-helper-binary");
    let slot: Arc<Mutex<Option<HelperHost>>> = Arc::new(Mutex::new(None));
    let slot_cb = Arc::clone(&slot);
    let host = HelperHost::new(missing, Vec::<&str>::new(), 1, Limits::default()).with_lifecycle(
        move |ev| {
            if ev == HostEvent::Lost {
                *slot_cb.lock().unwrap() = None;
            }
        },
    );
    *slot.lock().unwrap() = Some(host);
    slot.lock().unwrap().as_ref().unwrap().start();
    assert!(wait_for(
        || slot.lock().unwrap().is_none(),
        Duration::from_secs(10)
    ));
}

// parity: HelperHostTest.AHelperThatCrashesIsLostAndItsOwnerMayDeleteItThen
#[test]
fn a_helper_that_crashes_is_lost_and_its_owner_may_delete_it_then() {
    let slot: Arc<Mutex<Option<HelperHost>>> = Arc::new(Mutex::new(None));
    let slot_cb = Arc::clone(&slot);
    let host = HelperHost::new(TEST_HELPER, Vec::<&str>::new(), 1, Limits::default())
        .with_lifecycle(move |ev| {
            if ev == HostEvent::Lost {
                *slot_cb.lock().unwrap() = None;
            }
        });
    host.start();
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let handle = host.handle();
    *slot.lock().unwrap() = Some(host);
    let crashing = Results::default();
    assert!(handle.request(1, b"crash", crashing.handler()).is_ok());
    assert!(wait_for(
        || slot.lock().unwrap().is_none(),
        Duration::from_secs(10)
    ));
    assert_eq!(crashing.snapshot(), vec![Err(HostError::HelperLost)]);
}

// parity: HelperHostTest.OutstandingWorkIsBounded
#[test]
fn outstanding_work_is_bounded() {
    let host = start_helper(
        &[],
        Limits {
            max_outstanding: 2,
            ..Limits::default()
        },
    );
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let (a, b, c) = (Results::default(), Results::default(), Results::default());
    let first = host.request(1, b"wait", a.handler()).unwrap();
    assert!(host.request(1, b"echo:queued", b.handler()).is_ok());
    assert_eq!(
        host.request(1, b"echo:x", c.handler()),
        Err(HostError::Busy)
    );
    host.cancel(first);
    assert!(wait_for(
        || a.resolved() && b.resolved(),
        Duration::from_secs(10)
    ));
    assert!(host.request(1, b"echo:x", c.handler()).is_ok());
    assert!(wait_for(|| c.resolved(), Duration::from_secs(10)));
}

// parity: HelperProtocol.DecoderHandlesSplitAndMalformedInput
#[test]
fn decoder_handles_split_and_malformed_input() {
    let bytes = encode(
        &Header {
            kind: kind::REPLY,
            code: 7,
            session: 1,
            run: 2,
            request: 3,
        },
        b"payload",
    )
    .unwrap();
    let mut decoder = Decoder::new();
    decoder.feed(&bytes[..5]);
    assert!(decoder.take_frame().is_none());
    decoder.feed(&bytes[5..]);
    let frame = decoder.take_frame().expect("complete frame");
    assert_eq!(frame.header.code, 7);
    assert_eq!(frame.header.request, 3);
    assert_eq!(decoder.payload(&frame), b"payload");

    let mut bad = Decoder::new();
    bad.feed(&[b'x'; 40]);
    assert!(bad.take_frame().is_none());
    assert!(bad.failed());
}

#[test]
fn silent_helper_times_out_during_handshake() {
    let host = start_helper(
        &["--silent"],
        Limits {
            handshake_timeout: Duration::from_millis(120),
            ..Limits::default()
        },
    );
    assert!(wait_for(
        || host.state() == State::Lost,
        Duration::from_secs(5)
    ));
}
