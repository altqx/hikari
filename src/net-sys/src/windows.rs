use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use url::Url;
use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP,
    WINHTTP_AUTO_DETECT_TYPE_DNS_A, WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL,
    WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
    WinHttpSetTimeouts,
};
use windows_sys::core::PWSTR;

use crate::proxy::SystemProxy;
use crate::settings::{is_excepted, proxy_in_list};

const REMEMBERED_FOR: Duration = Duration::from_secs(60);
const SCRIPT_TIME_LIMIT_MS: i32 = 10_000;

/// Text that WinHTTP allocates for its caller to free.
struct OwnedText(PWSTR);

impl OwnedText {
    fn read(&self) -> Option<String> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: WinHTTP returns null-terminated text, and it lives until `drop`.
        let text = unsafe {
            let length = (0..).take_while(|&at| *self.0.add(at) != 0).count();
            std::slice::from_raw_parts(self.0, length)
        };
        Some(String::from_utf16_lossy(text)).filter(|text| !text.trim().is_empty())
    }
}

impl Drop for OwnedText {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the caller owns the text, and nothing else frees it.
            unsafe { GlobalFree(self.0.cast()) };
        }
    }
}

struct Session(*mut c_void);

impl Session {
    fn open() -> Option<Self> {
        // SAFETY: null stands for no agent, proxy and bypass, and the handle is closed in `drop`.
        let handle =
            unsafe { WinHttpOpen(null(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0) };
        if handle.is_null() {
            return None;
        }
        let limit = SCRIPT_TIME_LIMIT_MS;
        // SAFETY: the handle is open. When this fails, the usual limits stay.
        unsafe { WinHttpSetTimeouts(handle, limit, limit, limit, limit) };
        Some(Self(handle))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The user's settings: a proxy script to find, its address, or fixed proxies.
struct UserSettings {
    finds_script: bool,
    script: Option<String>,
    proxies: Option<String>,
    exceptions: Option<String>,
}

impl UserSettings {
    fn read() -> Option<Self> {
        let mut raw = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        // SAFETY: `raw` is a valid place for the answer, whose texts are freed below.
        if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut raw) } == 0 {
            return None;
        }
        Some(Self {
            finds_script: raw.fAutoDetect != 0,
            script: OwnedText(raw.lpszAutoConfigUrl).read(),
            proxies: OwnedText(raw.lpszProxy).read(),
            exceptions: OwnedText(raw.lpszProxyBypass).read(),
        })
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What the script at `script`, or the one the network announces, answers for `address`: a list
/// of proxies, or an empty one to go directly. `None` when no script answered.
fn ask_script(address: &Url, script: Option<&str>) -> Option<String> {
    let session = Session::open()?;
    let script = script.map(wide);
    let site = wide(address.as_str());
    let mut options = WINHTTP_AUTOPROXY_OPTIONS::default();
    match &script {
        Some(script) => {
            options.dwFlags = WINHTTP_AUTOPROXY_CONFIG_URL;
            options.lpszAutoConfigUrl = script.as_ptr();
        }
        None => {
            options.dwFlags = WINHTTP_AUTOPROXY_AUTO_DETECT;
            options.dwAutoDetectFlags =
                WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
        }
    }
    // The script's own site can want the user's Windows sign-in, which costs a slower second try.
    for signs_in in [0, 1] {
        options.fAutoLogonIfChallenged = signs_in;
        let mut answer = WINHTTP_PROXY_INFO::default();
        // SAFETY: the session is open, the texts are null-terminated and outlive the call, and
        // `answer` is a valid place for the answer, whose texts are freed below.
        let is_answered =
            unsafe { WinHttpGetProxyForUrl(session.0, site.as_ptr(), &mut options, &mut answer) };
        if is_answered != 0 {
            let proxies = OwnedText(answer.lpszProxy).read();
            drop(OwnedText(answer.lpszProxyBypass));
            let is_named = answer.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY;
            return Some(proxies.filter(|_| is_named).unwrap_or_default());
        }
    }
    None
}

fn look_up(address: &Url) -> Option<SystemProxy> {
    let settings = UserSettings::read()?;
    let found = settings.finds_script.then(|| ask_script(address, None));
    let answered = found.flatten().or_else(|| {
        let script = settings.script.as_deref()?;
        ask_script(address, Some(script))
    });
    if let Some(proxies) = answered {
        return proxy_in_list(&proxies, address.scheme());
    }
    let exceptions = settings.exceptions.unwrap_or_default();
    if is_excepted(&exceptions, address) {
        return None;
    }
    proxy_in_list(&settings.proxies?, address.scheme())
}

type Remembered = HashMap<String, (Instant, Option<SystemProxy>)>;

/// Remembers each site's answer for a while. A script sees no more of an address than its site.
pub(crate) fn proxy_for(address: &Url) -> Option<SystemProxy> {
    static REMEMBERED: Mutex<Option<Remembered>> = Mutex::new(None);
    let site = Url::parse(&address.origin().ascii_serialization()).ok()?;
    let remembered = || REMEMBERED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((since, proxy)) = remembered().as_ref().and_then(|all| all.get(site.as_str()))
        && since.elapsed() < REMEMBERED_FOR
    {
        return proxy.clone();
    }
    let proxy = look_up(&site);
    let mut all = remembered();
    let all = all.get_or_insert_default();
    all.retain(|_, (since, _)| since.elapsed() < REMEMBERED_FOR);
    all.insert(site.into(), (Instant::now(), proxy.clone()));
    proxy
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn a_proxy_script_decides_by_the_site() {
        const SCRIPT: &str = "function FindProxyForURL(url, host) {\
            return host == 'inside.example' ? 'DIRECT' : 'PROXY proxy.example:3128'; }";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let script = format!("http://{}/proxy.pac", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let lines = BufReader::new(&stream).lines().map_while(Result::ok);
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let _ = write!(
                    &stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{SCRIPT}",
                    SCRIPT.len()
                );
            }
        });
        let ask = |site: &str| ask_script(&Url::parse(site).unwrap(), Some(&script));
        let outside = ask("https://git.example.org/").expect("the script answers");
        let proxy = proxy_in_list(&outside, "https").unwrap();
        assert_eq!(proxy, SystemProxy::parse("proxy.example:3128").unwrap());
        assert_eq!(ask("https://inside.example/").as_deref(), Some(""));
    }
}
