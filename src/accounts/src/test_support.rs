use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::thread;

use hikari_seams::{CredentialStore, ServiceError};

#[derive(Default)]
pub(crate) struct MemoryKeyring {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl CredentialStore for MemoryKeyring {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned())
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        self.entries
            .lock()
            .unwrap()
            .insert((service.to_owned(), account.to_owned()), secret.to_owned());
        Ok(())
    }

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .remove(&(service.to_owned(), account.to_owned()))
            .is_some())
    }
}

pub(crate) struct CapturedRequest {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

pub(crate) struct LoopbackServer {
    pub(crate) base_url: String,
    handle: Option<thread::JoinHandle<()>>,
}

impl LoopbackServer {
    pub(crate) fn spawn(
        expected_requests: usize,
        handler: impl Fn(CapturedRequest) -> (u16, Vec<(&'static str, String)>, Vec<u8>)
        + Send
        + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..expected_requests {
                let (mut stream, _) = listener.accept().unwrap();
                let req = read_request(&mut stream);
                let (status, resp_headers, body) = handler(req);
                let mut out = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (k, v) in resp_headers {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                out.push_str("\r\n");
                stream.write_all(out.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
                stream.flush().unwrap();
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            handle: Some(handle),
        }
    }

    pub(crate) fn spawn_json(
        expected_requests: usize,
        handler: impl Fn(CapturedRequest) -> (u16, Vec<u8>) + Send + 'static,
    ) -> Self {
        Self::spawn(expected_requests, move |req| {
            let (status, body) = handler(req);
            let content_type = ("Content-Type", "application/json".to_owned());
            (status, vec![content_type], body)
        })
    }

    pub(crate) fn finish(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}

pub(crate) fn read_request(stream: &mut TcpStream) -> CapturedRequest {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let head_end = loop {
        let n = stream.read(&mut tmp).unwrap();
        assert!(n > 0);
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let mut parsed_headers = [httparse::EMPTY_HEADER; 32];
    let mut req = httparse::Request::new(&mut parsed_headers);
    assert!(matches!(
        req.parse(&buf[..head_end]).unwrap(),
        httparse::Status::Complete(_)
    ));
    let method = req.method.unwrap().to_owned();
    let path = req.path.unwrap().to_owned();
    let mut headers = HashMap::new();
    for h in req.headers.iter() {
        headers.insert(
            h.name.to_ascii_lowercase(),
            String::from_utf8_lossy(h.value).into_owned(),
        );
    }
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).unwrap();
        assert!(n > 0);
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_len);
    CapturedRequest {
        method,
        path,
        headers,
        body,
    }
}

pub(crate) fn send_loopback_http(port: u16, path_and_query: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    resp
}
