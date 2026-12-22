use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Prompt received by [`AskpassBridge`] from a `GIT_ASKPASS` / `SSH_ASKPASS` child process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskpassPrompt {
    pub prompt: String,
    pub secret: bool,
}

#[derive(Serialize, Deserialize)]
struct WireRequest {
    token: String,
    prompt: String,
    secret: bool,
}

#[derive(Serialize, Deserialize)]
struct WireResponse {
    answer: Option<String>,
}

/// Local loopback bridge answering Git/SSH credential prompts over an authenticated socket.
pub struct AskpassBridge {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
    prompts_open: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl AskpassBridge {
    pub fn start<F>(handler: F) -> std::io::Result<Self>
    where
        F: Fn(AskpassPrompt) -> Option<String> + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let token = random_token()?;
        let expected_token = token.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let prompts_open = Arc::new(AtomicUsize::new(0));
        let open = Arc::clone(&prompts_open);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let mut line = String::new();
                        let read_ok = {
                            let reader = BufReader::new(&stream);
                            reader.take(8192).read_line(&mut line).is_ok()
                        };
                        if !read_ok {
                            continue;
                        }
                        let response = match serde_json::from_str::<WireRequest>(&line) {
                            Ok(req) if ct_eq(req.token.as_bytes(), expected_token.as_bytes()) => {
                                open.fetch_add(1, Ordering::SeqCst);
                                let answer = handler(AskpassPrompt {
                                    prompt: req.prompt,
                                    secret: req.secret,
                                });
                                open.fetch_sub(1, Ordering::SeqCst);
                                WireResponse { answer }
                            }
                            _ => WireResponse { answer: None },
                        };
                        if let Ok(mut encoded) = serde_json::to_string(&response) {
                            encoded.push('\n');
                            let _ = stream.write_all(encoded.as_bytes());
                            let _ = stream.flush();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            addr,
            token,
            stop,
            prompts_open,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// How many prompts wait for an answer now.
    pub fn prompts_open(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.prompts_open)
    }

    /// Environment pairs passed to the Git child process so the askpass helper reaches this bridge.
    pub fn env_vars(&self) -> Vec<(String, String)> {
        vec![
            ("HIKARI_ASKPASS_ADDR".to_owned(), self.addr.to_string()),
            ("HIKARI_ASKPASS_TOKEN".to_owned(), self.token.clone()),
        ]
    }
}

impl Drop for AskpassBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(50));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Client side used by the `GIT_ASKPASS` / `SSH_ASKPASS` helper process to request an answer.
///
/// It waits as long as the person answering takes. The app closing ends the wait.
pub fn askpass_client_exchange(
    addr: &str,
    token: &str,
    prompt: &str,
    secret: bool,
) -> std::io::Result<Option<String>> {
    let mut stream = TcpStream::connect(addr)?;
    let mut req = serde_json::to_string(&WireRequest {
        token: token.to_owned(),
        prompt: prompt.to_owned(),
        secret,
    })
    .map_err(std::io::Error::other)?;
    req.push('\n');
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    let mut line = String::new();
    let reader = BufReader::new(&stream);
    reader.take(8192).read_line(&mut line)?;
    let resp: WireResponse = serde_json::from_str(&line).map_err(std::io::Error::other)?;
    Ok(resp.answer)
}

fn random_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| std::io::Error::other(format!("OS CSPRNG unavailable: {e}")))?;
    let mut out = String::with_capacity(64);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
