#[cfg(target_os = "linux")]
pub(crate) use linux::{PageWindow, follow_focus};
#[cfg(target_os = "windows")]
pub(crate) use win::{PageWindow, container_of, cut_out, follow_focus};

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;
    use std::error::Error;
    use std::rc::{Rc, Weak};

    use gtk::gdk;
    use gtk::prelude::*;
    use hikari_webview_core::LogicalRect;
    use webkit2gtk::WebView;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{
        ChangeWindowAttributesAux, ClipOrdering, ConnectionExt as _, EventMask, InputFocus,
        NotifyDetail, NotifyMode, Rectangle, Window,
    };
    use x11rb::rust_connection::RustConnection;

    use crate::keyboard::{KeyboardMemory, Owner};

    thread_local! {
        static PAGES: RefCell<Vec<Weak<PageWindow>>> = const { RefCell::new(Vec::new()) };
    }

    /// X11 sends keys to the window under the pointer if it asks for keys, even while the app's window
    /// has the focus. So the page's window asks for them only while it has the focus itself.
    pub(crate) struct PageWindow {
        connection: RustConnection,
        page: gdk::Window,
        page_id: Window,
        container_id: Window,
        app_id: Window,
        keyboard: KeyboardMemory,
    }

    impl PageWindow {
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
            for window in [page_id, app_id] {
                connection
                    .change_window_attributes(window, &focus_changes)?
                    .check()?;
            }
            let mut container_id = page_id;
            loop {
                let parent = connection.query_tree(container_id)?.reply()?.parent;
                if parent == app_id {
                    break;
                }
                if parent == x11rb::NONE {
                    return Err("the web view isn't in the app's window".into());
                }
                container_id = parent;
            }
            let window = Rc::new(Self {
                connection,
                page,
                page_id,
                container_id,
                app_id,
                keyboard: KeyboardMemory::default(),
            });
            window.ask_for_keys(false);
            PAGES.with_borrow_mut(|pages| pages.push(Rc::downgrade(&window)));
            let clicked = Rc::downgrade(&window);
            view.connect_button_press_event(move |_, _| {
                if let Some(window) = clicked.upgrade() {
                    let _ = window.give_keyboard_to_page();
                }
                gtk::glib::Propagation::Proceed
            });
            Ok(window)
        }

        pub(crate) fn give_keyboard_to_page(&self) -> Result<(), Box<dyn Error>> {
            self.ask_for_keys(true);
            self.focus(self.page_id)
        }

        pub(crate) fn give_keyboard_to_app(&self) -> Result<(), Box<dyn Error>> {
            self.keyboard.forget();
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

        pub(crate) fn cut_out(
            &self,
            places: &[LogicalRect],
            page_width: f32,
        ) -> Result<(), Box<dyn Error>> {
            self.page.display().sync();
            if places.is_empty() {
                self.connection
                    .shape_mask(SO::SET, SK::BOUNDING, self.container_id, 0, 0, x11rb::NONE)?
                    .check()?;
                return Ok(());
            }
            let size = self.connection.get_geometry(self.container_id)?.reply()?;
            let scale = f32::from(size.width) / page_width.max(1.0);
            let everything = Rectangle {
                x: 0,
                y: 0,
                width: u16::MAX,
                height: u16::MAX,
            };
            let places: Vec<Rectangle> = places
                .iter()
                .map(|place| {
                    let left = (place.x * scale).floor();
                    let top = (place.y * scale).floor();
                    let right = ((place.x + place.width) * scale).ceil();
                    let bottom = ((place.y + place.height) * scale).ceil();
                    Rectangle {
                        x: left as i16,
                        y: top as i16,
                        width: (right - left) as u16,
                        height: (bottom - top) as u16,
                    }
                })
                .collect();
            for (operation, places) in [(SO::SET, &[everything][..]), (SO::SUBTRACT, &places[..])] {
                self.connection
                    .shape_rectangles(
                        operation,
                        SK::BOUNDING,
                        ClipOrdering::UNSORTED,
                        self.container_id,
                        0,
                        0,
                        places,
                    )?
                    .check()?;
            }
            Ok(())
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
                if is_grab || change.detail == NotifyDetail::POINTER {
                    continue;
                }
                let owner = if change.event == self.page_id {
                    self.ask_for_keys(has_focus);
                    match (has_focus, change.detail) {
                        (true, _) => Owner::Page,
                        (false, NotifyDetail::ANCESTOR) => Owner::App,
                        (false, _) => Owner::AnotherWindow,
                    }
                } else if has_focus && !is_for_a_window_inside(change.detail) {
                    Owner::App
                } else {
                    continue;
                };
                if owner == Owner::Page {
                    self.forget_the_other_pages();
                }
                if self.keyboard.belongs_back_on_page(owner) {
                    let _ = self.give_keyboard_to_page();
                }
            }
        }

        fn forget_the_other_pages(&self) {
            for page in open_pages() {
                if page.app_id == self.app_id && page.page_id != self.page_id {
                    page.keyboard.forget();
                }
            }
        }
    }

    fn is_for_a_window_inside(detail: NotifyDetail) -> bool {
        matches!(
            detail,
            NotifyDetail::VIRTUAL | NotifyDetail::NONLINEAR_VIRTUAL
        )
    }

    fn open_pages() -> Vec<Rc<PageWindow>> {
        PAGES.with_borrow_mut(|pages| {
            pages.retain(|page| page.strong_count() > 0);
            pages.iter().filter_map(Weak::upgrade).collect()
        })
    }

    pub(crate) fn follow_focus() {
        for page in open_pages() {
            page.follow_focus();
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use hikari_webview_core::LogicalRect;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, ICoreWebView2Controller,
    };
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetForegroundWindow, IsChild};
    use wry::WebViewExtWindows as _;

    use crate::keyboard::{KeyboardMemory, Owner};

    thread_local! {
        static PAGES: RefCell<Vec<Weak<PageWindow>>> = const { RefCell::new(Vec::new()) };
    }

    pub(crate) struct PageWindow {
        controller: ICoreWebView2Controller,
        container: HWND,
        app: HWND,
        keyboard: KeyboardMemory,
    }

    impl PageWindow {
        pub(crate) fn of(webview: &wry::WebView, app: HWND) -> windows::core::Result<Rc<Self>> {
            let controller = webview.controller();
            let container = container_of(&controller)?;
            let window = Rc::new(Self {
                controller,
                container,
                app,
                keyboard: KeyboardMemory::default(),
            });
            PAGES.with_borrow_mut(|pages| pages.push(Rc::downgrade(&window)));
            Ok(window)
        }

        pub(crate) fn give_keyboard_to_app(&self) -> windows::core::Result<()> {
            self.keyboard.forget();
            // SAFETY: these calls take window handles by value and accept ones that are no longer valid.
            unsafe {
                let focus = GetFocus();
                let page_has_focus = IsChild(self.app, focus).as_bool();
                let nobody_has_focus = focus.is_invalid() && GetForegroundWindow() == self.app;
                if page_has_focus || nobody_has_focus {
                    SetFocus(Some(self.app))?;
                }
            }
            Ok(())
        }

        fn keyboard_owner(&self) -> Option<Owner> {
            // SAFETY: these calls take window handles by value and accept ones that are no longer valid.
            unsafe {
                if GetForegroundWindow() != self.app {
                    return Some(Owner::AnotherWindow);
                }
                let focus = GetFocus();
                if focus == self.app {
                    Some(Owner::App)
                } else if IsChild(self.container, focus).as_bool() {
                    Some(Owner::Page)
                } else {
                    None
                }
            }
        }

        fn follow_focus(&self) {
            let Some(owner) = self.keyboard_owner() else {
                return;
            };
            if owner == Owner::Page {
                self.forget_the_other_pages();
            }
            if self.keyboard.belongs_back_on_page(owner) {
                // SAFETY: the controller is a live COM object. It answers with an error once it is closed.
                let _ = unsafe {
                    self.controller
                        .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                };
            }
        }

        fn forget_the_other_pages(&self) {
            for page in open_pages() {
                if page.app == self.app && page.container != self.container {
                    page.keyboard.forget();
                }
            }
        }
    }

    pub(crate) fn container_of(
        controller: &ICoreWebView2Controller,
    ) -> windows::core::Result<HWND> {
        let mut container = HWND::default();
        // SAFETY: the controller is a live COM object, and `container` outlives the call.
        unsafe { controller.ParentWindow(&mut container)? };
        Ok(container)
    }

    fn open_pages() -> Vec<Rc<PageWindow>> {
        PAGES.with_borrow_mut(|pages| {
            pages.retain(|page| page.strong_count() > 0);
            pages.iter().filter_map(Weak::upgrade).collect()
        })
    }

    pub(crate) fn follow_focus() {
        for page in open_pages() {
            page.follow_focus();
        }
    }

    pub(crate) fn cut_out(
        webview: &wry::WebView,
        places: &[LogicalRect],
        page_width: f32,
    ) -> windows::core::Result<()> {
        const EVERYTHING: i32 = i16::MAX as i32;
        let container = container_of(&webview.controller())?;
        let mut size = RECT::default();
        // SAFETY: `size` outlives the call.
        unsafe { GetClientRect(container, &mut size)? };
        if places.is_empty() {
            // SAFETY: `container` is the web view's own live window.
            unsafe { SetWindowRgn(container, None, true) };
            return Ok(());
        }
        let scale = size.right as f32 / page_width.max(1.0);
        // SAFETY: every region is made here. Windows owns `rest` once it is set, the others are deleted.
        unsafe {
            let rest = CreateRectRgn(0, 0, EVERYTHING, EVERYTHING);
            for place in places {
                let place = CreateRectRgn(
                    (place.x * scale).floor() as i32,
                    (place.y * scale).floor() as i32,
                    ((place.x + place.width) * scale).ceil() as i32,
                    ((place.y + place.height) * scale).ceil() as i32,
                );
                CombineRgn(Some(rest), Some(rest), Some(place), RGN_DIFF);
                let _ = DeleteObject(place.into());
            }
            if SetWindowRgn(container, Some(rest), true) == 0 {
                let error = windows::core::Error::from_thread();
                let _ = DeleteObject(rest.into());
                return Err(error);
            }
        }
        Ok(())
    }
}
