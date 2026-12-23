#[cfg(target_os = "linux")]
pub(crate) use linux::{install, run};
#[cfg(target_os = "windows")]
pub(crate) use windows_view::{AskedMenu, finish, install};

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CStr;
    use std::ptr;
    use std::sync::Arc;

    use gtk::prelude::WidgetExt as _;
    use hikari_webview_core::{PageTextCommand, PageTextMenu, TextMenuCallback};
    use webkit2gtk::gio::{self, GioFutureResult};
    use webkit2gtk::glib::{self, object::ObjectType as _};
    use webkit2gtk::{HitTestResultExt as _, WebView, WebViewExt as _, ffi};

    const FIELD_PLACE: &str = "(() => { \
        const field = document.activeElement.getBoundingClientRect(); \
        return `${field.left / innerWidth} ${field.bottom / innerHeight}`; \
    })()";

    pub(crate) fn install(view: &WebView, on_menu: TextMenuCallback) {
        view.connect_context_menu(move |view, _, event, target| {
            if target.context_is_editable() {
                let pointer = event.coords().map(|(x, y)| {
                    let size = [view.allocated_width(), view.allocated_height()];
                    let [width, height] = size.map(|length| f64::from(length.max(1)));
                    ((x / width) as f32, (y / height) as f32)
                });
                let asked = ask(view.clone(), pointer, Arc::clone(&on_menu));
                glib::MainContext::default().spawn_local(asked);
            }
            true
        });
    }

    async fn ask(view: WebView, pointer: Option<(f32, f32)>, on_menu: TextMenuCallback) {
        let at = match pointer {
            Some(at) => at,
            None => field_place(&view).await.unwrap_or_default(),
        };
        on_menu(PageTextMenu {
            at,
            can_undo: can(&view, c"Undo").await,
            can_redo: can(&view, c"Redo").await,
            can_copy: can(&view, c"Copy").await,
            can_paste: can(&view, c"Paste").await,
        });
    }

    async fn field_place(view: &WebView) -> Option<(f32, f32)> {
        let place = view
            .evaluate_javascript_future(FIELD_PLACE, None, None)
            .await
            .ok()?;
        let place = place.to_string();
        let (x, y) = place.split_once(' ')?;
        let part = |text: &str| text.parse().ok().filter(|part: &f32| part.is_finite());
        Some((part(x)?, part(y)?))
    }

    /// webkit2gtk's own function drops WebKit's answer.
    async fn can(view: &WebView, command: &'static CStr) -> bool {
        gio::GioFuture::new(view, move |view, cancellable, answer| {
            let answer = Box::into_raw(Box::new(answer));
            // SAFETY: WebKit keeps the view for the request, `command` is static, and `answered` gets `answer` once.
            unsafe {
                ffi::webkit_web_view_can_execute_editing_command(
                    view.as_ptr(),
                    command.as_ptr(),
                    cancellable.as_ptr(),
                    Some(answered),
                    answer.cast(),
                );
            }
        })
        .await
    }

    unsafe extern "C" fn answered(
        view: *mut glib::gobject_ffi::GObject,
        result: *mut gio::ffi::GAsyncResult,
        answer: glib::ffi::gpointer,
    ) {
        // SAFETY: WebKit passes the view and result of the request, and the box `can` made for it.
        let (can, answer) = unsafe {
            let can = ffi::webkit_web_view_can_execute_editing_command_finish(
                view.cast(),
                result,
                ptr::null_mut(),
            );
            (can, Box::from_raw(answer.cast::<GioFutureResult<bool>>()))
        };
        answer.resolve(can != 0);
    }

    pub(crate) fn run(view: &WebView, command: PageTextCommand) {
        view.execute_editing_command(match command {
            PageTextCommand::Undo => "Undo",
            PageTextCommand::Redo => "Redo",
            PageTextCommand::Cut => "Cut",
            PageTextCommand::Copy => "Copy",
            PageTextCommand::Paste => "Paste",
            PageTextCommand::Delete => "Delete",
            PageTextCommand::SelectAll => "SelectAll",
        });
    }
}

#[cfg(target_os = "windows")]
mod windows_view {
    use std::cell::RefCell;
    use std::rc::Rc;

    use hikari_webview_core::{PageTextCommand, PageTextMenu, TextMenuCallback};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_11, ICoreWebView2ContextMenuRequestedEventArgs, ICoreWebView2Deferral,
    };
    use webview2_com::{ContextMenuRequestedEventHandler, take_pwstr};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    use windows::core::{BOOL, Interface as _, PWSTR};
    use wry::WebViewExtWindows as _;

    use crate::page_window::container_of;

    struct Offered {
        command: PageTextCommand,
        id: i32,
        enabled: bool,
    }

    /// The menu the page waits for. WebView2 goes on once this is dropped.
    pub(crate) struct AskedMenu {
        request: ICoreWebView2ContextMenuRequestedEventArgs,
        waiting: ICoreWebView2Deferral,
        offered: Vec<Offered>,
    }

    impl Drop for AskedMenu {
        fn drop(&mut self) {
            // SAFETY: the deferral belongs to this request and is completed only here.
            let _ = unsafe { self.waiting.Complete() };
        }
    }

    pub(crate) fn install(
        webview: &wry::WebView,
        on_menu: TextMenuCallback,
    ) -> Result<Rc<RefCell<Option<AskedMenu>>>, String> {
        let core: ICoreWebView2_11 = webview.webview().cast().map_err(|e| e.to_string())?;
        let page = container_of(&webview.controller()).map_err(|e| e.to_string())?;
        let asked = Rc::new(RefCell::new(None));
        let handler = ContextMenuRequestedEventHandler::create(Box::new({
            let asked = Rc::clone(&asked);
            move |_, request| {
                let Some(request) = request else {
                    return Ok(());
                };
                // SAFETY: `request` is the live event WebView2 passed to this handler.
                unsafe { request.SetHandled(true)? };
                if let Some((menu, place)) = read(request, page)? {
                    let shown = |command| {
                        let mut offered = menu.offered.iter();
                        offered.any(|entry| entry.command == command && entry.enabled)
                    };
                    let wanted = PageTextMenu {
                        at: place,
                        can_undo: shown(PageTextCommand::Undo),
                        can_redo: shown(PageTextCommand::Redo),
                        can_copy: shown(PageTextCommand::Copy),
                        can_paste: shown(PageTextCommand::Paste),
                    };
                    asked.replace(Some(menu));
                    on_menu(wanted);
                }
                Ok(())
            }
        }));
        let mut token = 0;
        // SAFETY: `core` is the live web view, which keeps its own reference to `handler`.
        unsafe { core.add_ContextMenuRequested(&handler, &mut token) }
            .map_err(|e| e.to_string())?;
        Ok(asked)
    }

    fn read(
        request: ICoreWebView2ContextMenuRequestedEventArgs,
        page: HWND,
    ) -> windows::core::Result<Option<(AskedMenu, (f32, f32))>> {
        let mut is_editable = BOOL::default();
        // SAFETY: `request` is a live event, and `is_editable` outlives the call.
        unsafe { request.ContextMenuTarget()?.IsEditable(&mut is_editable)? };
        if !is_editable.as_bool() {
            return Ok(None);
        }
        let mut at = POINT::default();
        let mut size = RECT::default();
        let mut count = 0;
        // SAFETY: `request` is a live event, `page` the web view's own window, and every value outlives the calls.
        let entries = unsafe {
            request.Location(&mut at)?;
            GetClientRect(page, &mut size)?;
            let entries = request.MenuItems()?;
            entries.Count(&mut count)?;
            entries
        };
        let mut offered = Vec::new();
        for index in 0..count {
            let (mut name, mut id, mut enabled) = (PWSTR::null(), 0, BOOL::default());
            // SAFETY: `index` is below `Count`, and every value outlives the calls.
            unsafe {
                let entry = entries.GetValueAtIndex(index)?;
                entry.Name(&mut name)?;
                entry.CommandId(&mut id)?;
                entry.IsEnabled(&mut enabled)?;
            }
            let command = match take_pwstr(name).as_str() {
                "undo" => PageTextCommand::Undo,
                "redo" => PageTextCommand::Redo,
                "cut" => PageTextCommand::Cut,
                "copy" => PageTextCommand::Copy,
                "paste" => PageTextCommand::Paste,
                "delete" => PageTextCommand::Delete,
                "selectAll" => PageTextCommand::SelectAll,
                _ => continue,
            };
            offered.push(Offered {
                command,
                id,
                enabled: enabled.as_bool(),
            });
        }
        // SAFETY: `request` is a live event.
        let waiting = unsafe { request.GetDeferral()? };
        let place = (
            at.x as f32 / size.right.max(1) as f32,
            at.y as f32 / size.bottom.max(1) as f32,
        );
        let menu = AskedMenu {
            request,
            waiting,
            offered,
        };
        Ok(Some((menu, place)))
    }

    pub(crate) fn finish(
        asked: &RefCell<Option<AskedMenu>>,
        chosen: Option<PageTextCommand>,
    ) -> windows::core::Result<()> {
        let Some(menu) = asked.take() else {
            return Ok(());
        };
        let entry = menu
            .offered
            .iter()
            .find(|entry| Some(entry.command) == chosen);
        if let Some(entry) = entry {
            // SAFETY: the request waits for its deferral, which `menu` completes when it is dropped.
            unsafe { menu.request.SetSelectedCommandId(entry.id)? };
        }
        Ok(())
    }
}
