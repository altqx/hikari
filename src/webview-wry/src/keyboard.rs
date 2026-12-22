#[cfg(target_os = "linux")]
pub(crate) use linux::{Keyboard, follow_focus};

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;
    use std::error::Error;
    use std::rc::{Rc, Weak};

    use gtk::gdk;
    use gtk::prelude::*;
    use webkit2gtk::WebView;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        ChangeWindowAttributesAux, ConnectionExt as _, EventMask, InputFocus, NotifyDetail,
        NotifyMode, Window,
    };
    use x11rb::rust_connection::RustConnection;

    thread_local! {
        static KEYBOARDS: RefCell<Vec<Weak<Keyboard>>> = const { RefCell::new(Vec::new()) };
    }

    /// X11 sends keys to the window under the pointer if it asks for keys, even while the app's window
    /// has the focus. So the page's window asks for them only while it has the focus itself.
    pub(crate) struct Keyboard {
        connection: RustConnection,
        page: gdk::Window,
        page_id: Window,
        app_id: Window,
    }

    impl Keyboard {
        pub(crate) fn of(view: &WebView, app_id: Window) -> Result<Rc<Self>, Box<dyn Error>> {
            let page = view.window().ok_or("the web view has no window")?;
            let page_id = page
                .downcast_ref::<gdkx11::X11Window>()
                .ok_or("the web view isn't on X11")?
                .xid()
                .try_into()?;
            let (connection, _) = x11rb::connect(None)?;
            let focus_changes =
                ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE);
            page.display().sync();
            connection
                .change_window_attributes(page_id, &focus_changes)?
                .check()?;
            let keyboard = Rc::new(Self {
                connection,
                page,
                page_id,
                app_id,
            });
            keyboard.ask_for_keys(false);
            KEYBOARDS.with_borrow_mut(|all| all.push(Rc::downgrade(&keyboard)));
            let clicked = Rc::downgrade(&keyboard);
            view.connect_button_press_event(move |_, _| {
                if let Some(keyboard) = clicked.upgrade() {
                    let _ = keyboard.give_to_page();
                }
                gtk::glib::Propagation::Proceed
            });
            Ok(keyboard)
        }

        pub(crate) fn give_to_page(&self) -> Result<(), Box<dyn Error>> {
            self.ask_for_keys(true);
            self.focus(self.page_id)
        }

        pub(crate) fn give_to_app(&self) -> Result<(), Box<dyn Error>> {
            self.ask_for_keys(false);
            if self.page_has_focus()? {
                self.focus(self.app_id)?;
            }
            Ok(())
        }

        fn focus(&self, window: Window) -> Result<(), Box<dyn Error>> {
            self.connection
                .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)?
                .check()?;
            Ok(())
        }

        fn page_has_focus(&self) -> Result<bool, Box<dyn Error>> {
            let mut window = self.connection.get_input_focus()?.reply()?.focus;
            if window == self.app_id {
                return Ok(false);
            }
            while window > u32::from(InputFocus::POINTER_ROOT) {
                window = self.connection.query_tree(window)?.reply()?.parent;
                if window == self.app_id {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        fn ask_for_keys(&self, wanted: bool) {
            let keys = gdk::EventMask::KEY_PRESS_MASK | gdk::EventMask::KEY_RELEASE_MASK;
            let mut events = self.page.events();
            if events.contains(keys) != wanted {
                events.set(keys, wanted);
                self.page.set_events(events);
                self.page.display().sync();
            }
        }

        fn follow_focus(&self) {
            while let Ok(Some(event)) = self.connection.poll_for_event() {
                let (change, has_focus) = match event {
                    Event::FocusIn(change) => (change, true),
                    Event::FocusOut(change) => (change, false),
                    _ => continue,
                };
                let is_grab = matches!(change.mode, NotifyMode::GRAB | NotifyMode::UNGRAB);
                if !is_grab && change.detail != NotifyDetail::POINTER {
                    self.ask_for_keys(has_focus);
                }
            }
        }
    }

    pub(crate) fn follow_focus() {
        let keyboards = KEYBOARDS.with_borrow_mut(|all| {
            all.retain(|keyboard| keyboard.strong_count() > 0);
            all.clone()
        });
        for keyboard in keyboards.iter().filter_map(Weak::upgrade) {
            keyboard.follow_focus();
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn give_to_app(app: windows::Win32::Foundation::HWND) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsChild};

    // SAFETY: these calls take window handles by value and accept ones that are no longer valid.
    unsafe {
        let focus = GetFocus();
        let page_has_focus = IsChild(app, focus).as_bool();
        let nobody_has_focus = focus.is_invalid() && GetForegroundWindow() == app;
        if page_has_focus || nobody_has_focus {
            SetFocus(Some(app)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
