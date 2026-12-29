use std::path::Path;

/// What the harness reports about the machine; its fingerprint is what `tests/perf/reference-hosts.json` lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Host {
    pub cpu: String,
    pub logical_cores: usize,
    pub os: String,
    pub compiler: String,
}

impl Host {
    pub fn fingerprint(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.cpu, self.logical_cores, self.os, self.compiler
        )
    }
}

pub fn current() -> Host {
    Host {
        cpu: cpu(),
        logical_cores: std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(0),
        os: os(),
        compiler: env!("HIKARI_PERF_RUSTC").to_owned(),
    }
}

#[cfg(target_os = "linux")]
fn cpu() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, name)| name.trim().to_owned())
        })
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn os() -> String {
    let read = |file: &str| {
        std::fs::read_to_string(format!("/proc/sys/kernel/{file}")).unwrap_or_default()
    };
    format!("{} {}", read("ostype").trim(), read("osrelease").trim())
}

#[cfg(windows)]
fn registry(key: &str, value: &str) -> String {
    std::process::Command::new("reg")
        .args(["query", key, "/v", value])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| {
            text.lines()
                .find_map(|line| {
                    line.trim()
                        .strip_prefix(value)?
                        .trim()
                        .strip_prefix("REG_SZ")
                        .map(str::trim)
                })
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

#[cfg(windows)]
fn cpu() -> String {
    registry(
        r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
}

#[cfg(windows)]
fn os() -> String {
    let nt = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    format!(
        "Windows {} build {}",
        registry(nt, "DisplayVersion"),
        registry(nt, "CurrentBuild")
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
fn cpu() -> String {
    String::new()
}

#[cfg(not(any(target_os = "linux", windows)))]
fn os() -> String {
    std::env::consts::OS.to_owned()
}

#[cfg(target_os = "linux")]
pub fn resident_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rest = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kib: f64 = rest.split_whitespace().next()?.parse().ok()?;
    Some(kib / 1024.0)
}

#[cfg(not(target_os = "linux"))]
pub fn resident_mib() -> Option<f64> {
    None
}

/// A missing or unreadable list calibrates no host.
pub fn is_calibrated(host: &Host, reference_hosts: &Path) -> bool {
    std::fs::read_to_string(reference_hosts)
        .map(|text| text.contains(&format!("\"{}\"", host.fingerprint())))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_listed_fingerprint_is_calibrated() {
        let host = Host {
            cpu: "c".into(),
            logical_cores: 2,
            os: "o".into(),
            compiler: "r".into(),
        };
        let list =
            std::env::temp_dir().join(format!("hikari-perf-hosts-{}.json", std::process::id()));
        std::fs::write(&list, "[\"c|2|o|r\"]").expect("writes");
        assert!(is_calibrated(&host, &list));
        std::fs::write(&list, "[]").expect("writes");
        assert!(!is_calibrated(&host, &list));
        assert!(!is_calibrated(&host, Path::new("/nonexistent/hosts.json")));
    }
}
