use raw_window_handle::RawWindowHandle;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplaySupport {
    ReadyX11,
    ReadyWindows,
    NeedsX11 { reason: String },
    DisabledAlmaLinux9,
    Unsupported(String),
}

pub fn parse_almalinux9(os_release: &str) -> bool {
    let mut is_alma = false;
    let mut is_v9 = false;
    for line in os_release.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("ID=") {
            let unquoted = val.trim_matches('"').trim_matches('\'');
            is_alma = unquoted.eq_ignore_ascii_case("almalinux");
        } else if let Some(val) = trimmed.strip_prefix("VERSION_ID=") {
            let unquoted = val.trim_matches('"').trim_matches('\'');
            is_v9 = unquoted == "9" || unquoted.starts_with("9.");
        }
    }
    is_alma && is_v9
}

pub fn detect_support(
    os_release: Option<&str>,
    raw_handle: Option<RawWindowHandle>,
    wayland_env: bool,
) -> DisplaySupport {
    if let Some(text) = os_release
        && parse_almalinux9(text)
    {
        return DisplaySupport::DisabledAlmaLinux9;
    }
    match raw_handle {
        Some(RawWindowHandle::Win32(_)) => DisplaySupport::ReadyWindows,
        Some(RawWindowHandle::Xcb(_) | RawWindowHandle::Xlib(_)) => DisplaySupport::ReadyX11,
        Some(RawWindowHandle::Wayland(_)) => DisplaySupport::NeedsX11 {
            reason: "Native Wayland window handle; WebKitGTK child embedding requires X11/XWayland"
                .to_string(),
        },
        None if wayland_env => DisplaySupport::NeedsX11 {
            reason: "Wayland session without X11 handle".to_string(),
        },
        Some(other) => DisplaySupport::Unsupported(format!("Unsupported window handle: {other:?}")),
        None => DisplaySupport::Unsupported("Window handle unavailable".to_string()),
    }
}

pub fn current_os_release() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/etc/os-release").ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn xwayland_relaunch_command(exe: &Path, args: &[OsString]) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    cmd.env_remove("WAYLAND_DISPLAY");
    cmd.env_remove("WAYLAND_SOCKET");
    cmd.env("GDK_BACKEND", "x11");
    cmd.env("XDG_SESSION_TYPE", "x11");
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{WaylandWindowHandle, XcbWindowHandle};
    use std::num::NonZeroU32;
    use std::ptr::NonNull;

    #[test]
    fn detects_almalinux_9() {
        let alma9 = "NAME=\"AlmaLinux\"\nID=\"almalinux\"\nVERSION_ID=\"9.5\"\n";
        assert!(parse_almalinux9(alma9));
        let alma10 = "ID=\"almalinux\"\nVERSION_ID=\"10.0\"\n";
        assert!(!parse_almalinux9(alma10));
        let arch = "ID=arch\n";
        assert!(!parse_almalinux9(arch));
        assert_eq!(
            detect_support(Some(alma9), None, false),
            DisplaySupport::DisabledAlmaLinux9
        );
    }

    #[test]
    fn detects_wayland_vs_x11() {
        let wl = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        assert!(matches!(
            detect_support(Some("ID=arch\n"), Some(wl), true),
            DisplaySupport::NeedsX11 { .. }
        ));
        let xcb = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(42).unwrap()));
        assert_eq!(
            detect_support(Some("ID=arch\n"), Some(xcb), false),
            DisplaySupport::ReadyX11
        );
    }

    #[test]
    fn xwayland_relaunch_strips_wayland_and_forces_x11() {
        let cmd = xwayland_relaunch_command(Path::new("/bin/hikarisub"), &[OsString::from("--x")]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(
            envs.iter()
                .any(|(k, v)| *k == "WAYLAND_DISPLAY" && v.is_none())
        );
        assert!(
            envs.iter()
                .any(|(k, v)| *k == "WAYLAND_SOCKET" && v.is_none())
        );
        assert!(
            envs.iter()
                .any(|(k, v)| *k == "GDK_BACKEND" && *v == Some("x11".as_ref()))
        );
        assert!(
            envs.iter()
                .any(|(k, v)| *k == "XDG_SESSION_TYPE" && *v == Some("x11".as_ref()))
        );
    }
}
