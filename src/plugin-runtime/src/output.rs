use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hikari_base64::encode as b64_encode;
use serde_json::{Value, json};

use crate::backlog::{Backlog, Waiting};
use crate::programs::{EventSinkFn, MAX_EVENT_CHUNK_BYTES, ProgramEncoding, ProgramEvent};

/// What the smallest piece costs, so that many tiny ones fill the backlog too.
const PIECE_OVERHEAD: usize = 512;

/// Output of a program that its plugin hasn't taken yet. More of the same stream joins it until then.
#[derive(Debug)]
pub struct OutputPiece(Mutex<Option<Held>>);

#[derive(Debug)]
struct Held {
    bytes: Vec<u8>,
    waiting: Waiting,
}

impl OutputPiece {
    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn join(&self, bytes: &[u8], waiting: Waiting) -> Result<(), Waiting> {
        match &mut *self.held() {
            Some(held) if held.bytes.len() + bytes.len() <= MAX_EVENT_CHUNK_BYTES => {
                held.bytes.extend_from_slice(bytes);
                held.waiting.join(waiting);
                Ok(())
            }
            _ => Err(waiting),
        }
    }

    pub fn size(&self) -> usize {
        self.held().as_ref().map_or(0, |held| held.bytes.len())
    }

    /// Hands the output over and makes room for more.
    pub fn take(&self, encoding: ProgramEncoding) -> String {
        let bytes = self.held().take().map(|held| held.bytes);
        let bytes = bytes.unwrap_or_default();
        match encoding {
            ProgramEncoding::Utf8 => String::from_utf8_lossy(&bytes).into_owned(),
            ProgramEncoding::Base64 => b64_encode(&bytes),
        }
    }
}

impl ProgramEvent {
    pub fn plugin_id(&self) -> &str {
        match self {
            Self::Output { plugin_id, .. } | Self::Exited { plugin_id, .. } => plugin_id,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Output { .. } => "program.output",
            Self::Exited { .. } => "program.exited",
        }
    }

    /// The event's data as its plugin gets it, with all output that joined until now.
    pub fn into_data(self) -> Value {
        match self {
            Self::Output {
                process,
                stream,
                encoding,
                piece,
                ..
            } => json!({
                "process": process,
                "stream": stream,
                "data": piece.take(encoding),
                "encoding": encoding.as_str(),
            }),
            Self::Exited {
                process,
                exit_code,
                stopped,
                ..
            } => json!({ "process": process, "exitCode": exit_code, "stopped": stopped }),
        }
    }
}

/// Passes on what one process writes, both streams in the order they were read.
pub(crate) struct ProcessOutput {
    pub(crate) plugin_id: String,
    pub(crate) encoding: ProgramEncoding,
    process: String,
    backlog: Arc<Backlog>,
    sink: EventSinkFn,
    last: Mutex<Option<(&'static str, Weak<OutputPiece>)>>,
}

impl ProcessOutput {
    pub(crate) fn new(
        plugin_id: &str,
        process: &str,
        encoding: ProgramEncoding,
        backlog: Arc<Backlog>,
        sink: EventSinkFn,
    ) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            encoding,
            process: process.to_owned(),
            backlog,
            sink,
            last: Mutex::default(),
        }
    }

    /// Blocks while the plugin has too much waiting.
    pub(crate) fn tell(&self, stream: &'static str, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let waiting = self.backlog.add(bytes.len());
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let open = last.as_ref().filter(|(of, _)| *of == stream);
        let mut waiting = match open.and_then(|(_, piece)| piece.upgrade()) {
            Some(piece) => match piece.join(bytes, waiting) {
                Ok(()) => return,
                Err(waiting) => waiting,
            },
            None => waiting,
        };
        waiting.join(self.backlog.add(PIECE_OVERHEAD));
        let piece = Arc::new(OutputPiece(Mutex::new(Some(Held {
            bytes: bytes.to_vec(),
            waiting,
        }))));
        *last = Some((stream, Arc::downgrade(&piece)));
        (self.sink)(ProgramEvent::Output {
            plugin_id: self.plugin_id.clone(),
            process: self.process.clone(),
            stream,
            encoding: self.encoding,
            piece,
        });
    }
}
