#[cfg(unix)]
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use interprocess::local_socket::{Listener, ListenerOptions, Stream, prelude::*};
use serde::{Deserialize, Serialize};

const FRAME_MAGIC: &[u8; 8] = b"HKSI0001";
const STOP_MAGIC: &[u8; 8] = b"HKSTOP01";
const ACK_BYTE: u8 = 0x01;
const MAX_PAYLOAD_BYTES: usize = 1 << 20;

pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// Launch arguments forwarded from a secondary process to the running primary instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleInstancePayload {
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub activation_token: String,
    #[serde(default)]
    pub window_mode: String,
    #[serde(default)]
    pub pick_folder: bool,
}

/// Platform-local IPC endpoint for single-instance coordination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceEndpoint {
    id: String,
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(windows)]
    pipe_name: String,
}

impl InstanceEndpoint {
    /// Derives a scoped endpoint from `runtime_dir` (Unix socket parent) and `scope_key`.
    pub fn for_scope(runtime_dir: &Path, scope_key: &str) -> io::Result<Self> {
        let id = format!("{:016x}", fnv1a_64(scope_key.as_bytes()));
        #[cfg(unix)]
        {
            ensure_private_dir(runtime_dir)?;
            let socket_path = runtime_dir.join(format!("hikari-{id}.sock"));
            Ok(Self { id, socket_path })
        }
        #[cfg(windows)]
        {
            let _ = runtime_dir;
            Ok(Self {
                pipe_name: format!("hikarisub-{id}.sock"),
                id,
            })
        }
    }

    /// Names this endpoint's scope in file names.
    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(unix)]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    #[cfg(windows)]
    pub fn pipe_name(&self) -> &str {
        &self.pipe_name
    }

    fn to_local_name(&self) -> io::Result<interprocess::local_socket::Name<'_>> {
        #[cfg(unix)]
        {
            use interprocess::local_socket::GenericFilePath;
            self.socket_path.as_path().to_fs_name::<GenericFilePath>()
        }
        #[cfg(windows)]
        {
            use interprocess::local_socket::GenericNamespaced;
            self.pipe_name.as_str().to_ns_name::<GenericNamespaced>()
        }
    }

    fn remove_stale(&self) {
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

/// Builds a scope key combining `user_folder` and the active display session.
pub fn session_scope_key(user_folder: &Path) -> String {
    let mut key = user_folder.to_string_lossy().into_owned();
    key.push('|');
    if let Ok(wayland) = std::env::var("WAYLAND_DISPLAY")
        && !wayland.is_empty()
    {
        key.push_str("wayland:");
        key.push_str(&wayland);
    } else if let Ok(display) = std::env::var("DISPLAY")
        && !display.is_empty()
    {
        let normalized = display
            .split_once('.')
            .map(|(head, _)| head)
            .unwrap_or(display.as_str());
        key.push_str("x11:");
        key.push_str(normalized);
    } else {
        key.push_str("local");
    }
    key
}

/// Result of attempting to become the primary instance.
pub enum AcquireOutcome {
    Primary(SingleInstanceServer),
    Forwarded,
}

/// Running single-instance listener owned by the primary process.
pub struct SingleInstanceServer {
    endpoint: InstanceEndpoint,
    rx: mpsc::Receiver<SingleInstancePayload>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl SingleInstanceServer {
    pub fn endpoint(&self) -> &InstanceEndpoint {
        &self.endpoint
    }

    pub fn try_recv(&self) -> Option<SingleInstancePayload> {
        self.rx.try_recv().ok()
    }

    pub fn drain(&self) -> Vec<SingleInstancePayload> {
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            out.push(item);
        }
        out
    }
}

impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        self.stop();
    }
}

impl SingleInstanceServer {
    /// Stops listening and returns the launches that no [`Self::drain`] has taken.
    pub fn close(mut self) -> Vec<SingleInstancePayload> {
        self.stop();
        self.drain()
    }

    fn stop(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        let woke = self
            .endpoint
            .to_local_name()
            .ok()
            .and_then(|name| Stream::connect(name).ok())
            .is_some_and(|mut stream| {
                let _ = stream.write_all(STOP_MAGIC);
                let _ = stream.flush();
                true
            });
        if woke {
            let _ = worker.join();
        }
        self.endpoint.remove_stale();
    }
}

/// Attempts to forward `payload` to an already-running primary instance; otherwise starts listening.
pub fn acquire_or_forward(
    endpoint: InstanceEndpoint,
    payload: &SingleInstancePayload,
    wake: Option<WakeFn>,
) -> io::Result<AcquireOutcome> {
    if try_forward(&endpoint, payload)? {
        return Ok(AcquireOutcome::Forwarded);
    }

    endpoint.remove_stale();
    let listener = match ListenerOptions::new()
        .name(endpoint.to_local_name()?)
        .create_sync()
    {
        Ok(listener) => listener,
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            if try_forward(&endpoint, payload)? {
                return Ok(AcquireOutcome::Forwarded);
            }
            endpoint.remove_stale();
            ListenerOptions::new()
                .name(endpoint.to_local_name()?)
                .create_sync()?
        }
        Err(err) => return Err(err),
    };
    serve(endpoint, listener, wake).map(AcquireOutcome::Primary)
}

/// Starts listening unless another instance already does. That one is left alone.
pub fn acquire_if_free(
    endpoint: InstanceEndpoint,
    wake: Option<WakeFn>,
) -> io::Result<Option<SingleInstanceServer>> {
    if connect(&endpoint)?.is_some() {
        return Ok(None);
    }
    endpoint.remove_stale();
    match ListenerOptions::new()
        .name(endpoint.to_local_name()?)
        .create_sync()
    {
        Ok(listener) => serve(endpoint, listener, wake).map(Some),
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => Ok(None),
        Err(err) => Err(err),
    }
}

fn serve(
    endpoint: InstanceEndpoint,
    listener: Listener,
    wake: Option<WakeFn>,
) -> io::Result<SingleInstanceServer> {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_worker = Arc::clone(&stop);

    let worker = thread::Builder::new()
        .name("hikari-single-instance".to_owned())
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_worker.load(Ordering::Acquire) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    if stop_worker.load(Ordering::Acquire) {
                        break;
                    }
                    continue;
                };
                match read_frame(&mut stream) {
                    Ok(Frame::Stop) => break,
                    Ok(Frame::Payload(item)) => {
                        let _ = stream.write_all(&[ACK_BYTE]);
                        let _ = stream.flush();
                        let _ = tx.send(item);
                        if let Some(cb) = &wake {
                            cb();
                        }
                    }
                    Err(_) => {}
                }
            }
        })?;

    Ok(SingleInstanceServer {
        endpoint,
        rx,
        stop,
        worker: Some(worker),
    })
}

/// `None` when nobody listens.
fn connect(endpoint: &InstanceEndpoint) -> io::Result<Option<Stream>> {
    match Stream::connect(endpoint.to_local_name()?) {
        Ok(stream) => Ok(Some(stream)),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn try_forward(endpoint: &InstanceEndpoint, payload: &SingleInstancePayload) -> io::Result<bool> {
    let Some(mut stream) = connect(endpoint)? else {
        return Ok(false);
    };

    let body = serde_json::to_vec(payload)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    if body.len() > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "single-instance payload exceeds maximum size",
        ));
    }
    stream.write_all(FRAME_MAGIC)?;
    stream.write_all(&(body.len() as u32).to_be_bytes())?;
    stream.write_all(&body)?;
    stream.flush()?;

    let mut ack = [0u8; 1];
    stream.read_exact(&mut ack)?;
    Ok(ack[0] == ACK_BYTE)
}

enum Frame {
    Stop,
    Payload(SingleInstancePayload),
}

fn read_frame(stream: &mut Stream) -> io::Result<Frame> {
    let mut magic = [0u8; 8];
    stream.read_exact(&mut magic)?;
    if &magic == STOP_MAGIC {
        return Ok(Frame::Stop);
    }
    if &magic != FRAME_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid single-instance frame magic",
        ));
    }
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_PAYLOAD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "single-instance frame too large",
        ));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    let payload = serde_json::from_slice(&body)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(Frame::Payload(payload))
}

#[cfg(unix)]
fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
