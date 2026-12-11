use raw_window_handle::RawWindowHandle;
use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::Command;

const MAX_OS_RELEASE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplaySupport {
    ReadyX11,
    ReadyWindows,
    NeedsX11 { reason: String },
    DisabledAlmaLinux9,
    Unsupported(String),
}

impl DisplaySupport {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::ReadyX11 | Self::ReadyWindows)
    }
}

pub fn parse_almalinux9(os_release: &str) -> bool {
    let mut is_alma = false;
    let mut is_v9 = false;
    for raw_line in os_release.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let val = val.trim().trim_matches('"').trim_matches('\'');
        match key.trim() {
            "ID" if val.eq_ignore_ascii_case("almalinux") => is_alma = true,
            "VERSION_ID" if val == "9" || val.starts_with("9.") => is_v9 = true,
            _ => {}
        }
    }
    is_alma && is_v9
}

pub fn current_os_release() -> Option<String> {
    let file = std::fs::File::open("/etc/os-release").ok()?;
    let mut limited = file.take(MAX_OS_RELEASE_BYTES);
    let mut text = String::new();
    limited.read_to_string(&mut text).ok()?;
    Some(text)
}

pub fn detect_support(
    os_release: Option<&str>,
    window_handle: Option<RawWindowHandle>,
    has_wayland_env: bool,
) -> DisplaySupport {
    if let Some(text) = os_release
        && parse_almalinux9(text)
    {
        return DisplaySupport::DisabledAlmaLinux9;
    }

    match window_handle {
        Some(RawWindowHandle::Xlib(_)) | Some(RawWindowHandle::Xcb(_)) => DisplaySupport::ReadyX11,
        Some(RawWindowHandle::Win32(_)) => DisplaySupport::ReadyWindows,
        Some(RawWindowHandle::Wayland(_)) => DisplaySupport::NeedsX11 {
            reason: "Native Wayland window handle; child WebKitGTK requires X11/XWayland."
                .to_string(),
        },
        Some(other) => DisplaySupport::Unsupported(format!("Unsupported window handle: {other:?}")),
        None => {
            if has_wayland_env {
                DisplaySupport::NeedsX11 {
                    reason: "WAYLAND_DISPLAY set without an X11 window handle.".to_string(),
                }
            } else {
                DisplaySupport::Unsupported("Window handle unavailable.".to_string())
            }
        }
    }
}

/// Builds a relaunch command that clears Wayland variables and selects X11/XWayland.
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
    use raw_window_handle::{WaylandWindowHandle, Win32WindowHandle, XcbWindowHandle};
    use std::num::{NonZeroIsize, NonZeroU32};
    use std::ptr::NonNull;

    #[test]
    fn detects_almalinux_9() {
        let alma9 = "NAME=\"AlmaLinux\"\nID=\"almalinux\"\nVERSION_ID=\"9.5\"\n";
        assert!(parse_almalinux9(alma9));
        assert!(!parse_almalinux9("ID=almalinux\nVERSION_ID=\"10.0\"\n"));
        assert!(!parse_almalinux9("ID=arch\n"));
        assert_eq!(
            detect_support(Some(alma9), None, false),
            DisplaySupport::DisabledAlmaLinux9
        );
    }

    #[test]
    fn detects_wayland_x11_and_windows() {
        let wl = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        assert!(matches!(
            detect_support(Some("ID=arch\n"), Some(wl), true),
            DisplaySupport::NeedsX11 { .. }
        ));

        let xcb = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(42).unwrap()));
        assert_eq!(
            detect_support(Some("ID=arch\n"), Some(xcb), true),
            DisplaySupport::ReadyX11
        );

        let win = RawWindowHandle::Win32(Win32WindowHandle::new(NonZeroIsize::new(99).unwrap()));
        assert_eq!(
            detect_support(None, Some(win), false),
            DisplaySupport::ReadyWindows
        );
    }

    #[test]
    fn xwayland_relaunch_strips_wayland_and_forces_x11() {
        let cmd = xwayland_relaunch_command(Path::new("/usr/bin/hikarisub"), &[]);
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
                .any(|(k, v)| *k == "GDK_BACKEND" && *v == Some(std::ffi::OsStr::new("x11")))
        );
        assert!(
            envs.iter()
                .any(|(k, v)| *k == "XDG_SESSION_TYPE" && *v == Some(std::ffi::OsStr::new("x11")))
        );
    }
}
