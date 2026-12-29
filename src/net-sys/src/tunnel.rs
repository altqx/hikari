use std::io::{self, Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::time::{Duration, Instant};

use crate::proxy::{ProxyKind, SystemProxy};

const LONGEST_HEAD: usize = 16 << 10;

impl SystemProxy {
    /// Opens a connection to `host` through the proxy, within `limit`. The proxy looks the name up.
    pub fn connect(&self, host: &str, port: u16, limit: Duration) -> io::Result<TcpStream> {
        let end = Instant::now() + limit;
        let left = || {
            let left = end.saturating_duration_since(Instant::now());
            (!left.is_zero())
                .then_some(left)
                .ok_or(io::ErrorKind::TimedOut)
        };
        let mut last = io::Error::from(io::ErrorKind::HostUnreachable);
        for address in (&*self.host, self.port).to_socket_addrs()? {
            let stream = match TcpStream::connect_timeout(&address, left()?) {
                Ok(stream) => stream,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            stream.set_read_timeout(Some(left()?))?;
            stream.set_write_timeout(Some(left()?))?;
            match self.kind {
                ProxyKind::Http => self.ask_http(&stream, host, port)?,
                ProxyKind::Socks5 => self.ask_socks5(&stream, host, port)?,
                ProxyKind::Https | ProxyKind::Socks4 => {
                    return Err(refused("this kind of proxy isn't supported here"));
                }
            }
            stream.set_read_timeout(None)?;
            stream.set_write_timeout(None)?;
            return Ok(stream);
        }
        Err(last)
    }

    fn user_and_password(&self) -> Option<(String, String)> {
        let user = self.address.username();
        (!user.is_empty()).then(|| {
            let password = self.address.password().unwrap_or("");
            (percent_decoded(user), percent_decoded(password))
        })
    }

    fn ask_http(&self, mut stream: &TcpStream, host: &str, port: u16) -> io::Result<()> {
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let mut head = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
        if let Some((user, password)) = self.user_and_password() {
            let pair = hikari_base64::encode(format!("{user}:{password}").as_bytes());
            head.push_str(&format!("Proxy-Authorization: Basic {pair}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;

        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            answer.push(byte[0]);
            if answer.len() > LONGEST_HEAD {
                return Err(refused("the proxy's answer is too long"));
            }
        }
        let answer = String::from_utf8_lossy(&answer);
        let status = answer.split_whitespace().nth(1).unwrap_or("nothing");
        if status.len() == 3 && status.starts_with('2') {
            return Ok(());
        }
        Err(refused(&format!("the proxy answered {status}")))
    }

    /// RFC 1928, with the sign-in of RFC 1929.
    fn ask_socks5(&self, mut stream: &TcpStream, host: &str, port: u16) -> io::Result<()> {
        const NO_SIGN_IN: u8 = 0;
        const PASSWORD: u8 = 2;
        let sign_in = self.user_and_password();
        stream.write_all(match sign_in {
            Some(_) => &[5, 2, NO_SIGN_IN, PASSWORD],
            None => &[5, 1, NO_SIGN_IN],
        })?;
        let mut method = [0; 2];
        stream.read_exact(&mut method)?;
        match (method, sign_in) {
            ([5, NO_SIGN_IN], _) => {}
            ([5, PASSWORD], Some((user, password))) => {
                let mut request = vec![1];
                for text in [user, password] {
                    request.push(short_length(&text)?);
                    request.extend_from_slice(text.as_bytes());
                }
                stream.write_all(&request)?;
                let mut answer = [0; 2];
                stream.read_exact(&mut answer)?;
                if answer[1] != 0 {
                    return Err(refused("the proxy refused the sign-in"));
                }
            }
            _ => return Err(refused("the proxy wants another sign-in")),
        }

        let host = host.trim_matches(['[', ']']);
        let mut request = vec![5, 1, 0, 3, short_length(host)?];
        request.extend_from_slice(host.as_bytes());
        request.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&request)?;
        let mut answer = [0; 4];
        stream.read_exact(&mut answer)?;
        if answer[1] != 0 {
            return Err(refused(&format!("the proxy answered {}", answer[1])));
        }
        let address_length = match answer[3] {
            1 => 4,
            4 => 16,
            _ => {
                let mut length = [0];
                stream.read_exact(&mut length)?;
                usize::from(length[0])
            }
        };
        stream.read_exact(&mut vec![0; address_length + 2])
    }
}

fn refused(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionRefused, why)
}

fn short_length(text: &str) -> io::Result<u8> {
    u8::try_from(text.len()).map_err(|_| refused("a name is too long for the proxy"))
}

fn percent_decoded(text: &str) -> String {
    let pairs = format!("v={}", text.replace('+', "%2B").replace('&', "%26"));
    let decoded = url::form_urlencoded::parse(pairs.as_bytes()).next();
    decoded.map_or_else(String::new, |(_, value)| value.into_owned())
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    const LIMIT: Duration = Duration::from_secs(20);

    /// Runs `talk` as the proxy for one connection to `git.example.org:443`, then sends a byte.
    fn connect_through(
        proxy: &str,
        talk: impl FnOnce(&TcpStream) + Send + 'static,
    ) -> io::Result<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let served = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            talk(&stream);
            let _ = (&stream).write_all(b"!");
        });
        let proxy = SystemProxy::parse(&proxy.replace("PROXY", &address)).unwrap();
        let result = proxy
            .connect("git.example.org", 443, LIMIT)
            .and_then(|mut stream| {
                let mut first = [0];
                stream.read_exact(&mut first)?;
                Ok(first[0])
            });
        served.join().unwrap();
        result
    }

    fn expect(mut stream: &TcpStream, wanted: &[u8]) {
        let mut got = vec![0; wanted.len()];
        stream.read_exact(&mut got).unwrap();
        assert_eq!(got, wanted);
    }

    #[test]
    fn an_http_proxy_gets_the_name_and_sign_in_and_none_of_the_sites_bytes_are_lost() {
        let first = connect_through("http://ana:p%40w@PROXY", |mut stream| {
            expect(
                stream,
                b"CONNECT git.example.org:443 HTTP/1.1\r\nHost: git.example.org:443\r\n\
                  Proxy-Authorization: Basic YW5hOnBAdw==\r\n\r\n",
            );
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nVia: p\r\n\r\n")
                .unwrap();
        });
        assert_eq!(first.unwrap(), b'!');

        let refused = connect_through("http://PROXY", |mut stream| {
            expect(
                stream,
                b"CONNECT git.example.org:443 HTTP/1.1\r\nHost: git.example.org:443\r\n\r\n",
            );
            stream
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .unwrap();
        });
        assert!(refused.unwrap_err().to_string().contains("407"));
    }

    #[test]
    fn a_socks_proxy_gets_the_name_and_sign_in() {
        let first = connect_through("socks5://ana:p&+w@PROXY", |mut stream| {
            expect(stream, &[5, 2, 0, 2]);
            stream.write_all(&[5, 2]).unwrap();
            expect(stream, b"\x01\x03ana\x04p&+w");
            stream.write_all(&[1, 0]).unwrap();
            expect(stream, b"\x05\x01\x00\x03\x0fgit.example.org\x01\xbb");
            stream.write_all(&[5, 0, 0, 1, 10, 0, 0, 1, 0, 80]).unwrap();
        });
        assert_eq!(first.unwrap(), b'!');
    }
}
