use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::drivers::run_as_driver;
use crate::prompts::SignInPrompt;

pub(crate) const ASKPASS_ADDRESS: &str = "HIKARI_ASKPASS_ADDR";
const ASKPASS_TOKEN: &str = "HIKARI_ASKPASS_TOKEN";
/// SSH sets it to `none` for a message that takes no answer.
const SSH_PROMPT_KIND: &str = "SSH_ASKPASS_PROMPT";
const LONGEST_MESSAGE: u64 = 8192;
const HELPER_ANSWERS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
struct WireRequest {
    token: String,
    prompt: String,
    takes_answer: bool,
}

#[derive(Serialize, Deserialize)]
struct WireResponse {
    answer: Option<String>,
}

/// Passes the prompts of one job's Git and SSH from the askpass helper to a handler, over a
/// loopback socket that takes only requests with its token. Dropping it ends the listening.
pub struct AskpassBridge {
    addr: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
    prompts_open: Arc<AtomicUsize>,
}

impl AskpassBridge {
    /// `handler` runs on the bridge's thread, for one prompt at a time, and may wait for the user.
    pub fn start<F>(handler: F) -> std::io::Result<Self>
    where
        F: Fn(SignInPrompt) -> Option<String> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let bridge = Self {
            addr: listener.local_addr()?,
            token: random_token()?,
            stop: Arc::new(AtomicBool::new(false)),
            prompts_open: Arc::new(AtomicUsize::new(0)),
        };
        let token = bridge.token.clone();
        let stop = Arc::clone(&bridge.stop);
        let open = Arc::clone(&bridge.prompts_open);
        thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = stream {
                    let _ = answer_helper(&stream, &token, &open, &handler);
                }
            }
        });
        Ok(bridge)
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
            (ASKPASS_ADDRESS.to_owned(), self.addr.to_string()),
            (ASKPASS_TOKEN.to_owned(), self.token.clone()),
        ]
    }
}

impl Drop for AskpassBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(50));
    }
}

fn answer_helper(
    stream: &TcpStream,
    token: &str,
    open: &AtomicUsize,
    handler: &dyn Fn(SignInPrompt) -> Option<String>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(HELPER_ANSWERS_WITHIN))?;
    stream.set_write_timeout(Some(HELPER_ANSWERS_WITHIN))?;
    let mut line = String::new();
    BufReader::new(stream.take(LONGEST_MESSAGE)).read_line(&mut line)?;
    let request = serde_json::from_str::<WireRequest>(&line)
        .ok()
        .filter(|request| ct_eq(request.token.as_bytes(), token.as_bytes()));
    let answer = request.and_then(|request| {
        open.fetch_add(1, Ordering::SeqCst);
        let answer = handler(SignInPrompt::read(&request.prompt, request.takes_answer));
        open.fetch_sub(1, Ordering::SeqCst);
        answer
    });
    send(stream, &WireResponse { answer })
}

fn send(mut stream: &TcpStream, message: &impl Serialize) -> std::io::Result<()> {
    let mut encoded = serde_json::to_string(message).map_err(std::io::Error::other)?;
    encoded.push('\n');
    stream.write_all(encoded.as_bytes())?;
    stream.flush()
}

/// Client side used by the `GIT_ASKPASS` / `SSH_ASKPASS` helper process to request an answer.
///
/// It waits as long as the person answering takes. The app closing ends the wait.
pub fn askpass_client_exchange(
    addr: &str,
    token: &str,
    prompt: &str,
    takes_answer: bool,
) -> std::io::Result<Option<String>> {
    let stream = TcpStream::connect(addr)?;
    send(
        &stream,
        &WireRequest {
            token: token.to_owned(),
            prompt: prompt.to_owned(),
            takes_answer,
        },
    )?;
    let mut line = String::new();
    BufReader::new(stream.take(LONGEST_MESSAGE)).read_line(&mut line)?;
    let resp: WireResponse = serde_json::from_str(&line).map_err(std::io::Error::other)?;
    Ok(resp.answer)
}

/// Does what Git or SSH started this process for: answering a prompt, or merging or comparing a
/// file as the drivers do. `None` in any other process.
///
/// `before_printing` runs once a driver has something for the terminal.
pub fn run_as_git_helper(before_printing: fn()) -> Option<ExitCode> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    run_as_askpass_helper(&args).or_else(|| run_as_driver(&args, before_printing))
}

fn run_as_askpass_helper(args: &[OsString]) -> Option<ExitCode> {
    let addr = std::env::var(ASKPASS_ADDRESS).ok()?;
    let [prompt] = args else {
        return None;
    };
    let prompt = prompt.to_str().filter(|it| !it.starts_with("--"))?;
    let token = std::env::var(ASKPASS_TOKEN).unwrap_or_default();
    let takes_answer = std::env::var(SSH_PROMPT_KIND).as_deref() != Ok("none");
    let answer = askpass_client_exchange(&addr, &token, prompt, takes_answer)
        .ok()
        .flatten();
    Some(match answer {
        Some(answer) if writeln!(std::io::stdout(), "{answer}").is_ok() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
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
