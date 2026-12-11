use hikari_helper_endpoint::OVER_FRAME_LIMIT;
use hikari_helper_framing::{Header, MAX_PAYLOAD, Outcome, encode_header, kind};
use hikari_helper_messages::{Reader, Writer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// Errors returned when submitting work to a [`crate::HelperHost`] or when the helper disconnects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostError {
    NotReady,
    Busy,
    HelperLost,
}

/// Lifecycle state of a [`crate::HelperHost`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Starting,
    Ready,
    Refused,
    Lost,
}

/// Lifecycle notifications emitted by a [`crate::HelperHost`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostEvent {
    Ready,
    Refused(u16),
    Lost,
}

/// Per-host limits matching the HKRI protocol bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_outstanding: usize,
    pub max_outstanding_bytes: usize,
    pub handshake_timeout: Duration,
    pub max_diagnostic_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_outstanding: 64,
            max_outstanding_bytes: 16 << 20,
            handshake_timeout: Duration::from_secs(10),
            max_diagnostic_bytes: 64 << 10,
        }
    }
}

/// A Reply, Progress, Service, or Terminal frame delivered to a request handler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: u16,
    pub outcome: Outcome,
    pub request: u64,
    pub payload: Vec<u8>,
    pub call: u64,
}

pub type Handler = Box<dyn FnMut(Result<Event, HostError>) + Send + 'static>;

pub(crate) struct Pending {
    pub(crate) handler: Option<Handler>,
    pub(crate) bytes: usize,
    pub(crate) calls: BTreeSet<u64>,
}

pub(crate) enum FrameAction {
    None,
    Lifecycle(HostEvent, bool),
    NonTerminal {
        request: u64,
        handler: Handler,
        event: Event,
    },
    Terminal {
        handler: Handler,
        event: Event,
    },
}

/// Pure protocol and session state machine for the host side of HKRI.
pub struct HostCore {
    protocol_version: u16,
    limits: Limits,
    state: State,
    session: u64,
    next_request: u64,
    helper_name: String,
    pending: BTreeMap<u64, Pending>,
    pending_bytes: usize,
    rejected_frames: usize,
    diagnostics: Vec<u8>,
    dropped_diagnostic_bytes: usize,
    outgoing: Vec<u8>,
    close_stdin_after_flush: bool,
}

impl HostCore {
    pub fn new(protocol_version: u16, limits: Limits) -> Self {
        Self {
            protocol_version,
            limits,
            state: State::Idle,
            session: 0,
            next_request: 1,
            helper_name: String::new(),
            pending: BTreeMap::new(),
            pending_bytes: 0,
            rejected_frames: 0,
            diagnostics: Vec::new(),
            dropped_diagnostic_bytes: 0,
            outgoing: Vec::new(),
            close_stdin_after_flush: false,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn session(&self) -> u64 {
        self.session
    }

    pub fn helper_name(&self) -> &str {
        &self.helper_name
    }

    pub fn rejected_frames(&self) -> usize {
        self.rejected_frames
    }

    pub fn outstanding(&self) -> usize {
        self.pending.len()
    }

    pub fn diagnostics(&self) -> &[u8] {
        &self.diagnostics
    }

    pub fn dropped_diagnostic_bytes(&self) -> usize {
        self.dropped_diagnostic_bytes
    }

    pub(crate) fn begin_start(&mut self) -> bool {
        if self.state != State::Idle {
            return false;
        }
        self.state = State::Starting;
        true
    }

    pub(crate) fn push_diagnostics(&mut self, data: &[u8]) {
        let limit = self.limits.max_diagnostic_bytes;
        if limit == 0 {
            self.dropped_diagnostic_bytes += data.len();
            return;
        }
        self.diagnostics.extend_from_slice(data);
        if self.diagnostics.len() > limit {
            let excess = self.diagnostics.len() - limit;
            self.dropped_diagnostic_bytes += excess;
            self.diagnostics.drain(..excess);
        }
    }

    pub(crate) fn take_outgoing(&mut self) -> (Vec<u8>, bool) {
        (
            std::mem::take(&mut self.outgoing),
            self.close_stdin_after_flush,
        )
    }

    pub(crate) fn has_outgoing(&self) -> bool {
        !self.outgoing.is_empty() || self.close_stdin_after_flush
    }

    pub(crate) fn clear_outgoing(&mut self) {
        self.outgoing.clear();
    }

    fn enqueue_frame(&mut self, header: Header, payload: &[u8]) -> bool {
        let Some(encoded) = encode_header(&header, payload.len()) else {
            return false;
        };
        self.outgoing.extend_from_slice(&encoded);
        self.outgoing.extend_from_slice(payload);
        true
    }

    pub(crate) fn send(
        &mut self,
        frame_kind: u16,
        run: u64,
        payload: &[u8],
        handler: Handler,
    ) -> Result<u64, HostError> {
        if self.state != State::Ready {
            return Err(HostError::NotReady);
        }
        if self.pending.len() >= self.limits.max_outstanding
            || payload.len() > MAX_PAYLOAD
            || self.pending_bytes.saturating_add(payload.len()) > self.limits.max_outstanding_bytes
        {
            return Err(HostError::Busy);
        }
        let id = self.next_request;
        self.next_request += 1;
        let bytes = payload.len();
        self.pending.insert(
            id,
            Pending {
                handler: Some(handler),
                bytes,
                calls: BTreeSet::new(),
            },
        );
        self.pending_bytes += bytes;
        self.enqueue_frame(
            Header {
                kind: frame_kind,
                code: 0,
                session: self.session,
                run,
                request: id,
            },
            payload,
        );
        Ok(id)
    }

    pub(crate) fn cancel(&mut self, request: u64) -> bool {
        if self.state != State::Ready || !self.pending.contains_key(&request) {
            return false;
        }
        self.enqueue_frame(
            Header {
                kind: kind::CANCEL,
                code: 0,
                session: self.session,
                run: 0,
                request,
            },
            &[],
        )
    }

    pub(crate) fn answer(
        &mut self,
        request: u64,
        call: u64,
        mut outcome: Outcome,
        payload: &[u8],
    ) -> bool {
        if self.state != State::Ready {
            return false;
        }
        let Some(entry) = self.pending.get_mut(&request) else {
            return false;
        };
        if !entry.calls.remove(&call) {
            return false;
        }
        let body_payload = if payload.len().saturating_add(8) > MAX_PAYLOAD {
            outcome = Outcome::Failed;
            OVER_FRAME_LIMIT
        } else {
            payload
        };
        let mut writer = Writer::with_capacity(8 + body_payload.len());
        writer.i64(call as i64);
        let mut body = writer.into_vec();
        body.extend_from_slice(body_payload);
        self.enqueue_frame(
            Header {
                kind: kind::SERVICE_REPLY,
                code: outcome as u16,
                session: self.session,
                run: 0,
                request,
            },
            &body,
        )
    }

    pub(crate) fn on_frame(&mut self, header: Header, payload: &[u8]) -> FrameAction {
        if self.state == State::Starting {
            if header.kind != kind::HELLO {
                self.rejected_frames += 1;
                return FrameAction::None;
            }
            self.helper_name = String::from_utf8_lossy(payload).into_owned();
            if header.code != self.protocol_version {
                self.enqueue_frame(
                    Header {
                        kind: kind::REFUSE,
                        code: self.protocol_version,
                        session: 0,
                        run: 0,
                        request: 0,
                    },
                    &[],
                );
                self.state = State::Refused;
                self.close_stdin_after_flush = true;
                return FrameAction::Lifecycle(HostEvent::Refused(header.code), true);
            }
            self.session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
            self.enqueue_frame(
                Header {
                    kind: kind::WELCOME,
                    code: 0,
                    session: self.session,
                    run: 0,
                    request: 0,
                },
                &[],
            );
            self.state = State::Ready;
            return FrameAction::Lifecycle(HostEvent::Ready, false);
        }

        if self.state != State::Ready {
            return FrameAction::None;
        }

        let valid_kind = matches!(
            header.kind,
            kind::REPLY | kind::PROGRESS | kind::SERVICE | kind::TERMINAL
        );
        if header.session != self.session
            || !valid_kind
            || !self.pending.contains_key(&header.request)
        {
            self.rejected_frames += 1;
            return FrameAction::None;
        }

        if header.kind == kind::SERVICE {
            if payload.len() < 8 {
                self.rejected_frames += 1;
                return FrameAction::None;
            }
            let mut reader = Reader::new(payload);
            let call = reader.i64() as u64;
            let entry = self.pending.get_mut(&header.request).expect("checked");
            if !entry.calls.insert(call) {
                self.rejected_frames += 1;
                return FrameAction::None;
            }
            let Some(handler) = entry.handler.take() else {
                self.rejected_frames += 1;
                return FrameAction::None;
            };
            return FrameAction::NonTerminal {
                request: header.request,
                handler,
                event: Event {
                    kind: kind::SERVICE,
                    outcome: Outcome::Ok,
                    request: header.request,
                    payload: payload[8..].to_vec(),
                    call,
                },
            };
        }

        if header.kind == kind::TERMINAL {
            let entry = self.pending.remove(&header.request).expect("checked");
            self.pending_bytes -= entry.bytes;
            let Some(handler) = entry.handler else {
                return FrameAction::None;
            };
            let outcome = Outcome::from_u16(header.code).unwrap_or(Outcome::Failed);
            return FrameAction::Terminal {
                handler,
                event: Event {
                    kind: kind::TERMINAL,
                    outcome,
                    request: header.request,
                    payload: payload.to_vec(),
                    call: 0,
                },
            };
        }

        let entry = self.pending.get_mut(&header.request).expect("checked");
        let Some(handler) = entry.handler.take() else {
            return FrameAction::None;
        };
        FrameAction::NonTerminal {
            request: header.request,
            handler,
            event: Event {
                kind: header.kind,
                outcome: Outcome::Ok,
                request: header.request,
                payload: payload.to_vec(),
                call: 0,
            },
        }
    }

    pub(crate) fn return_handler(&mut self, request: u64, handler: Handler) -> Option<Handler> {
        if let Some(entry) = self.pending.get_mut(&request) {
            entry.handler = Some(handler);
            None
        } else {
            Some(handler)
        }
    }

    pub(crate) fn fail(&mut self) -> (bool, Vec<Handler>) {
        let was_live = matches!(self.state, State::Starting | State::Ready);
        if self.state != State::Refused {
            self.state = State::Lost;
        }
        self.pending_bytes = 0;
        let drained = std::mem::take(&mut self.pending);
        let handlers = drained
            .into_values()
            .filter_map(|entry| entry.handler)
            .collect();
        (was_live, handlers)
    }
}
