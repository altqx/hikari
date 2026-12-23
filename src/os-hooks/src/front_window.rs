/// The frontmost window of any program at a point of the screen in device pixels, leaving out
/// `except` and windows that let clicks through. Always `None` outside Windows.
pub fn front_window_at(x: i32, y: i32, except: Option<isize>) -> Option<isize> {
    platform::front_window_at(x, y, except)
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
        WS_EX_TRANSPARENT,
    };

    struct Search {
        x: i32,
        y: i32,
        except: Option<isize>,
        found: Option<isize>,
    }

    pub fn front_window_at(x: i32, y: i32, except: Option<isize>) -> Option<isize> {
        let mut search = Search {
            x,
            y,
            except,
            found: None,
        };
        // SAFETY: `search` outlives the call, and only `visit` uses the pointer, during it.
        unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
        search.found
    }

    /// Windows calls this for each window from front to back, until it returns 0.
    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> i32 {
        // SAFETY: `front_window_at` passes a pointer to its own live `Search`.
        let search = unsafe { &mut *(search as *mut Search) };
        if Some(window as isize) == search.except || !takes_clicks_at(window, search.x, search.y) {
            return 1;
        }
        search.found = Some(window as isize);
        0
    }

    fn takes_clicks_at(window: HWND, x: i32, y: i32) -> bool {
        // SAFETY: these calls only read `window` and fail for one that is gone.
        let shown = unsafe {
            IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT == 0
        };
        if !shown || is_cloaked(window) {
            return false;
        }
        let mut rect = RECT::default();
        // SAFETY: `rect` is writable.
        let read = unsafe { GetWindowRect(window, &raw mut rect) } != 0;
        read && (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
    }

    fn is_cloaked(window: HWND) -> bool {
        let mut cloaked = 0_u32;
        // SAFETY: `cloaked` is writable and has the size given.
        let read = unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            )
        };
        read == 0 && cloaked != 0
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn front_window_at(_x: i32, _y: i32, _except: Option<isize>) -> Option<isize> {
        None
    }
}
