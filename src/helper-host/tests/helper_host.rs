#![forbid(unsafe_code)]

use hikari_helper_framing::{
    Decoder, HEADER_LEN, Header, MAX_PAYLOAD, Outcome, encode, encode_header, kind,
};
use hikari_helper_host::{Event, HelperHost, HostError, HostEvent, Limits, State};
use hikari_helper_messages::{Reader, Writer};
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

// parity: HelperHostTest.AHandshakeThatCameWhileTheOwnerWasBusyStillCounts
#[test]
fn a_handshake_that_came_while_the_owner_was_busy_still_counts() {
    let host = start_helper(
        &[],
        Limits {
            handshake_timeout: Duration::from_millis(200),
            ..Limits::default()
        },
    );
    thread::sleep(Duration::from_millis(400));
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(2)
    ));
    assert_eq!(host.state(), State::Ready);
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

// parity: HelperHostTest.AHelperWithoutAnEventHandlerEndsAnEventUnsupported
#[test]
fn a_helper_without_an_event_handler_ends_an_event_unsupported() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    assert!(host.push(1, b"saved", results.handler()).is_ok());
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    let events = results.snapshot();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].as_ref().unwrap().outcome, Outcome::Unsupported);
}

// parity: HelperHostTest.APayloadOverTheFrameLimitFailsOnlyItsRequest
#[test]
fn a_payload_over_the_frame_limit_fails_only_its_request() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    for command in ["huge-reply", "huge-call", "huge-terminal"] {
        let huge = Results::default();
        assert!(
            host.request(1, command.as_bytes(), huge.handler()).is_ok(),
            "{command}"
        );
        assert!(
            wait_for(|| huge.resolved(), Duration::from_secs(10)),
            "{command}"
        );
        let events = huge.snapshot();
        let last = events.last().unwrap().as_ref().expect("helper not lost");
        assert_eq!(last.outcome, Outcome::Failed, "{command}");
        assert_eq!(
            last.payload, b"the payload is over the 64 MiB frame limit",
            "{command}"
        );

        let next = Results::default();
        assert!(host.request(1, b"echo:after", next.handler()).is_ok());
        assert!(wait_for(|| next.resolved(), Duration::from_secs(10)));
        assert_eq!(
            next.snapshot().last().unwrap().as_ref().unwrap().outcome,
            Outcome::Ok
        );
    }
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

// parity: HelperHostTest.ProgressThenTerminal
#[test]
fn progress_then_terminal() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    assert!(host.request(1, b"progress", results.handler()).is_ok());
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    let events = results.snapshot();
    assert_eq!(events.len(), 4);
    for (i, ev) in events[..3].iter().enumerate() {
        let ev = ev.as_ref().unwrap();
        assert_eq!(ev.kind, kind::PROGRESS);
        assert_eq!(ev.payload, (i + 1).to_string().as_bytes());
    }
    assert_eq!(events[3].as_ref().unwrap().kind, kind::TERMINAL);
    assert_eq!(events[3].as_ref().unwrap().outcome, Outcome::Ok);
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

// parity: HelperHostTest.AStoppedHelpersLateSignalsReachNeitherItNorItsReplacement
#[test]
fn a_stopped_helpers_late_signals_reach_neither_it_nor_its_replacement() {
    let old_lost = Arc::new(AtomicUsize::new(0));
    let old_lost_cb = Arc::clone(&old_lost);
    let old = HelperHost::new(TEST_HELPER, Vec::<&str>::new(), 1, Limits::default())
        .with_lifecycle(move |ev| {
            if ev == HostEvent::Lost {
                old_lost_cb.fetch_add(1, Ordering::SeqCst);
            }
        });
    old.start();
    assert!(wait_for(
        || old.state() == State::Ready,
        Duration::from_secs(10)
    ));
    old.stop();
    assert_eq!(old_lost.load(Ordering::SeqCst), 1);
    old.start();

    let replacement_lost = Arc::new(AtomicUsize::new(0));
    let rep_lost_cb = Arc::clone(&replacement_lost);
    let replacement = HelperHost::new(TEST_HELPER, Vec::<&str>::new(), 1, Limits::default())
        .with_lifecycle(move |ev| {
            if ev == HostEvent::Lost {
                rep_lost_cb.fetch_add(1, Ordering::SeqCst);
            }
        });
    replacement.start();
    assert!(wait_for(
        || replacement.state() == State::Ready,
        Duration::from_secs(10)
    ));
    thread::sleep(Duration::from_millis(150));
    assert_eq!(old_lost.load(Ordering::SeqCst), 1);
    assert_eq!(old.state(), State::Lost);
    assert_eq!(replacement_lost.load(Ordering::SeqCst), 0);

    let echo = Results::default();
    assert!(
        replacement
            .request(1, b"echo:still here", echo.handler())
            .is_ok()
    );
    assert!(wait_for(|| echo.resolved(), Duration::from_secs(10)));
    assert_eq!(
        echo.snapshot().last().unwrap().as_ref().unwrap().outcome,
        Outcome::Ok
    );
}

// parity: HelperHostTest.ACrashIsLostOnceThoughQProcessSignalsItTwice
#[test]
fn a_crash_is_lost_once() {
    let lost = Arc::new(AtomicUsize::new(0));
    let lost_cb = Arc::clone(&lost);
    let host = HelperHost::new(TEST_HELPER, Vec::<&str>::new(), 1, Limits::default())
        .with_lifecycle(move |ev| {
            if ev == HostEvent::Lost {
                lost_cb.fetch_add(1, Ordering::SeqCst);
            }
        });
    host.start();
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let crashing = Results::default();
    assert!(host.request(1, b"crash", crashing.handler()).is_ok());
    assert!(wait_for(
        || host.state() == State::Lost && lost.load(Ordering::SeqCst) == 1,
        Duration::from_secs(10)
    ));
    thread::sleep(Duration::from_millis(150));
    assert_eq!(lost.load(Ordering::SeqCst), 1);
    assert_eq!(crashing.snapshot().len(), 1);
}

// parity: HelperHostTest.CancelReachesARunningRequest
#[test]
fn cancel_reaches_a_running_request() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    let id = host.request(1, b"wait", results.handler()).unwrap();
    host.cancel(id);
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    assert_eq!(
        results.snapshot().last().unwrap().as_ref().unwrap().outcome,
        Outcome::Cancelled
    );
}

// parity: HelperHostTest.DuplicateTerminalIsRejectedAndCounted
#[test]
fn duplicate_terminal_is_rejected_and_counted() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    assert!(host.request(1, b"duplicate", results.handler()).is_ok());
    assert!(wait_for(
        || host.rejected_frames() == 1,
        Duration::from_secs(10)
    ));
    assert_eq!(results.snapshot().len(), 1);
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

// parity: HelperHostTest.StopEndsTheSessionAndAReplacementGetsANewOne
#[test]
fn stop_ends_the_session_and_a_replacement_gets_a_new_one() {
    let first = start_helper(&[], Limits::default());
    assert!(wait_for(
        || first.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let session = first.session();
    let results = Results::default();
    assert!(first.request(1, b"wait", results.handler()).is_ok());
    first.stop();
    assert_eq!(results.snapshot(), vec![Err(HostError::HelperLost)]);

    let second = start_helper(&[], Limits::default());
    assert!(wait_for(
        || second.state() == State::Ready,
        Duration::from_secs(10)
    ));
    assert!(second.session() > session);
}

// parity: HelperHostTest.ServiceCallIsAnsweredOnceWithinItsRequest
#[test]
fn service_call_is_answered_once_within_its_request() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    let call_id = Arc::new(AtomicUsize::new(0));
    let asked = Arc::new(Mutex::new(Vec::<u8>::new()));
    let call_cb = Arc::clone(&call_id);
    let asked_cb = Arc::clone(&asked);
    let res_events = Arc::clone(&results.events);

    let id = host
        .request(1, b"service:question", move |event| {
            if let Ok(ref ev) = event
                && ev.kind == kind::SERVICE
            {
                call_cb.store(ev.call as usize, Ordering::SeqCst);
                *asked_cb.lock().unwrap() = ev.payload.clone();
            }
            res_events.lock().unwrap().push(event);
        })
        .unwrap();

    assert!(wait_for(
        || call_id.load(Ordering::SeqCst) != 0,
        Duration::from_secs(10)
    ));
    let call = call_id.load(Ordering::SeqCst) as u64;
    assert_eq!(*asked.lock().unwrap(), b"question");
    assert!(!host.answer(id, call + 1, Outcome::Ok, b"wrong call"));
    assert!(host.answer(id, call, Outcome::Ok, b"answer"));
    assert!(!host.answer(id, call, Outcome::Ok, b"again"));
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));

    let events = results.snapshot();
    assert_eq!(events.len(), 3);
    assert_eq!(events[1].as_ref().unwrap().payload, b"answer");
    assert_eq!(events[2].as_ref().unwrap().outcome, Outcome::Ok);
    assert!(!host.answer(id, call, Outcome::Ok, &[]));
}

// parity: HelperHostTest.ServiceFailureReachesTheHelper
#[test]
fn service_failure_reaches_the_helper() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    let handle = host.handle();
    let res_events = Arc::clone(&results.events);
    assert!(
        host.request(1, b"service:x", move |event| {
            if let Ok(ref ev) = event
                && ev.kind == kind::SERVICE
            {
                assert!(handle.answer(ev.request, ev.call, Outcome::Unsupported, &[]));
            }
            res_events.lock().unwrap().push(event);
        })
        .is_ok()
    );
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    assert_eq!(
        results.snapshot().last().unwrap().as_ref().unwrap().outcome,
        Outcome::Unsupported
    );
}

// parity: HelperHostTest.CancelReleasesAHelperWaitingOnAService
#[test]
fn cancel_releases_a_helper_waiting_on_a_service() {
    let host = start_helper(&[], Limits::default());
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    let call_id = Arc::new(AtomicUsize::new(0));
    let call_cb = Arc::clone(&call_id);
    let res_events = Arc::clone(&results.events);
    let id = host
        .request(1, b"service:never answered", move |event| {
            if let Ok(ref ev) = event
                && ev.kind == kind::SERVICE
            {
                call_cb.store(ev.call as usize, Ordering::SeqCst);
            }
            res_events.lock().unwrap().push(event);
        })
        .unwrap();

    assert!(wait_for(
        || call_id.load(Ordering::SeqCst) != 0,
        Duration::from_secs(10)
    ));
    let call = call_id.load(Ordering::SeqCst) as u64;
    host.cancel(id);
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    assert_eq!(
        results.snapshot().last().unwrap().as_ref().unwrap().outcome,
        Outcome::Cancelled
    );
    assert!(!host.answer(id, call, Outcome::Ok, &[]));

    let next = Results::default();
    assert!(host.request(1, b"echo:after", next.handler()).is_ok());
    assert!(wait_for(|| next.resolved(), Duration::from_secs(10)));
    assert_eq!(next.snapshot()[0].as_ref().unwrap().payload, b"after");
}

// parity: HelperHostTest.DiagnosticsKeepOnlyTheNewestBytes
#[test]
fn diagnostics_keep_only_the_newest_bytes() {
    let host = start_helper(
        &[],
        Limits {
            max_diagnostic_bytes: 20,
            ..Limits::default()
        },
    );
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    assert!(host.request(1, b"noisy", results.handler()).is_ok());
    assert!(wait_for(
        || {
            results.resolved()
                && String::from_utf8_lossy(&host.diagnostics())
                    .trim()
                    .ends_with("junk on stderr")
        },
        Duration::from_secs(10)
    ));
    assert!(host.diagnostics().len() <= 20);
    assert!(host.dropped_diagnostic_bytes() > 0);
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

// parity: HelperProtocol.TheHeaderAloneStartsTheEncodedFrame
#[test]
fn the_header_alone_starts_the_encoded_frame() {
    let header = Header {
        kind: kind::TERMINAL,
        code: 1,
        session: 2,
        run: 3,
        request: 4,
    };
    let head = encode_header(&header, b"payload".len()).unwrap();
    let whole = encode(&header, b"payload").unwrap();
    assert_eq!(&whole[..HEADER_LEN], &head);
    assert_eq!(whole.len(), HEADER_LEN + b"payload".len());
    assert!(encode_header(&Header::default(), MAX_PAYLOAD + 1).is_none());
}

// parity: HelperProtocol.AViewReadsABytesFieldWhereItIs
#[test]
fn a_view_reads_a_bytes_field_where_it_is() {
    let mut writer = Writer::new();
    writer.i32(7).str(b"pixels").u8(1);
    let payload = writer.into_vec();

    let mut reader = Reader::new(&payload);
    assert_eq!(reader.i32(), 7);
    let view = reader.bytes();
    assert_eq!(view, b"pixels");
    let start = payload.as_ptr() as usize;
    let end = start + payload.len();
    let view_ptr = view.as_ptr() as usize;
    assert!(view_ptr >= start && view_ptr < end);
    assert_eq!(reader.u8(), 1);
    assert!(reader.at_end());
    assert!(reader.bytes().is_empty());
    assert!(!reader.ok());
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

#[test]
fn prepare_hook_customizes_child_command() {
    let host = HelperHost::new(TEST_HELPER, Vec::<&str>::new(), 1, Limits::default()).with_prepare(
        |cmd| {
            cmd.arg("--events");
        },
    );
    host.start();
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let results = Results::default();
    assert!(host.push(1, b"via-prepare", results.handler()).is_ok());
    assert!(wait_for(|| results.resolved(), Duration::from_secs(10)));
    let events = results.snapshot();
    assert_eq!(events[0].as_ref().unwrap().payload, b"event:via-prepare");
    assert_eq!(events[1].as_ref().unwrap().outcome, Outcome::Ok);
}

#[test]
fn outstanding_byte_limit_is_enforced() {
    let host = start_helper(
        &[],
        Limits {
            max_outstanding_bytes: 12,
            ..Limits::default()
        },
    );
    assert!(wait_for(
        || host.state() == State::Ready,
        Duration::from_secs(10)
    ));
    let a = Results::default();
    let b = Results::default();
    let id = host.request(1, b"wait", a.handler()).unwrap();
    assert_eq!(
        host.request(1, b"echo:toolong", b.handler()),
        Err(HostError::Busy)
    );
    host.cancel(id);
    assert!(wait_for(|| a.resolved(), Duration::from_secs(10)));
}
