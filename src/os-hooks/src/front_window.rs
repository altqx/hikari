/// The frontmost window of any program at a point of the screen in device pixels, leaving out
/// `except`, minimised windows and those on another workspace: `Some(None)` where there is none,
/// `None` where the system doesn't tell, as on Wayland.
pub fn front_window_at(x: i32, y: i32, except: Option<isize>) -> Option<Option<isize>> {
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

    pub fn front_window_at(x: i32, y: i32, except: Option<isize>) -> Option<Option<isize>> {
        let mut search = Search {
            x,
            y,
            except,
            found: None,
        };
        // SAFETY: `search` outlives the call, and only `visit` uses the pointer, during it.
        unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
        Some(search.found)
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

#[cfg(target_os = "linux")]
mod platform {
    use std::sync::OnceLock;

    use x11rb::cookie::Cookie;
    use x11rb::errors::{ConnectionError, ReplyError};
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, ConnectionExt as _, GetPropertyReply, MapState, Window,
    };
    use x11rb::rust_connection::RustConnection;

    x11rb::atom_manager! {
        Atoms: AtomsCookie {
            _NET_CLIENT_LIST_STACKING,
            _NET_CURRENT_DESKTOP,
            _NET_WM_DESKTOP,
            _NET_WM_STATE,
            _NET_WM_STATE_HIDDEN,
            _NET_FRAME_EXTENTS,
            _GTK_FRAME_EXTENTS,
        }
    }

    const ALL_DESKTOPS: u32 = u32::MAX;

    struct Screen {
        connection: RustConnection,
        root: Window,
        atoms: Atoms,
    }

    pub fn front_window_at(x: i32, y: i32, except: Option<isize>) -> Option<Option<isize>> {
        static SCREEN: OnceLock<Option<Screen>> = OnceLock::new();
        let screen = SCREEN.get_or_init(Screen::connect).as_ref()?;
        let windows = screen
            .windows()
            .ok()
            .filter(|windows| !windows.is_empty())?;
        let desktop = screen.current_desktop().ok().flatten();
        let front = windows.into_iter().rev().find(|&window| {
            Some(window as isize) != except
                && screen.shows_at(window, x, y, desktop).unwrap_or(false)
        });
        Some(front.map(|window| window as isize))
    }

    impl Screen {
        fn connect() -> Option<Self> {
            use x11rb::connection::Connection as _;
            let (connection, number) = x11rb::connect(None).ok()?;
            let root = connection.setup().roots.get(number)?.root;
            let atoms = Atoms::new(&connection).ok()?.reply().ok()?;
            Some(Self {
                connection,
                root,
                atoms,
            })
        }

        fn ask(
            &self,
            window: Window,
            property: Atom,
        ) -> Result<Cookie<'_, RustConnection, GetPropertyReply>, ConnectionError> {
            let any = AtomEnum::ANY;
            self.connection
                .get_property(false, window, property, any, 0, u32::MAX)
        }

        fn windows(&self) -> Result<Vec<Window>, ReplyError> {
            let list = self.ask(self.root, self.atoms._NET_CLIENT_LIST_STACKING)?;
            Ok(numbers(&list.reply()?))
        }

        fn current_desktop(&self) -> Result<Option<u32>, ReplyError> {
            let desktop = self.ask(self.root, self.atoms._NET_CURRENT_DESKTOP)?;
            Ok(numbers(&desktop.reply()?).first().copied())
        }

        fn shows_at(
            &self,
            window: Window,
            x: i32,
            y: i32,
            current_desktop: Option<u32>,
        ) -> Result<bool, ReplyError> {
            let attributes = self.connection.get_window_attributes(window)?;
            let size = self.connection.get_geometry(window)?;
            let place = self
                .connection
                .translate_coordinates(window, self.root, 0, 0)?;
            let state = self.ask(window, self.atoms._NET_WM_STATE)?;
            let desktop = self.ask(window, self.atoms._NET_WM_DESKTOP)?;
            let frame = self.ask(window, self.atoms._NET_FRAME_EXTENTS)?;
            let shadow = self.ask(window, self.atoms._GTK_FRAME_EXTENTS)?;

            let mapped = attributes.reply()?.map_state == MapState::VIEWABLE;
            let (size, place) = (size.reply()?, place.reply()?);
            let minimised = numbers(&state.reply()?).contains(&self.atoms._NET_WM_STATE_HIDDEN);
            let desktop = numbers(&desktop.reply()?).first().copied();
            let (frame, shadow) = (extents(&frame.reply()?), extents(&shadow.reply()?));

            let elsewhere = desktop
                .zip(current_desktop)
                .is_some_and(|(own, current)| own != ALL_DESKTOPS && own != current);
            let [left, right, top, bottom] = [0, 1, 2, 3].map(|side| frame[side] - shadow[side]);
            let (at_x, at_y) = (i32::from(place.dst_x), i32::from(place.dst_y));
            let across = at_x - left..at_x + i32::from(size.width) + right;
            let down = at_y - top..at_y + i32::from(size.height) + bottom;
            Ok(mapped && !minimised && !elsewhere && across.contains(&x) && down.contains(&y))
        }
    }

    fn numbers(reply: &GetPropertyReply) -> Vec<u32> {
        reply.value32().into_iter().flatten().collect()
    }

    /// Left, right, top and bottom, as window managers and GTK give them.
    fn extents(reply: &GetPropertyReply) -> [i32; 4] {
        let sides = numbers(reply);
        [0, 1, 2, 3].map(|side| sides.get(side).map_or(0, |&width| width as i32))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    pub fn front_window_at(_x: i32, _y: i32, _except: Option<isize>) -> Option<Option<isize>> {
        None
    }
}
