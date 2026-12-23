use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};

use hikari_webview_core::WebViewStart;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Controller, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler,
};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Globalization::{
    GetUserDefaultUILanguage, LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES, MAX_LOCALE_NAME,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{HWND_MESSAGE, PostQuitMessage};
use windows::core::{HSTRING, PCWSTR};

thread_local! {
    static ENGINE: RefCell<Weak<Engine>> = const { RefCell::new(Weak::new()) };
}

/// WebView2's browser, shared by every open web view and closed after the last one.
pub(crate) struct Engine {
    progress: RefCell<Progress>,
}

enum Progress {
    Starting,
    Running {
        environment: ICoreWebView2Environment,
        spare_view: Option<ICoreWebView2Controller>,
    },
    Failed(String),
}

pub(crate) struct Start(Rc<Engine>);

impl Start {
    pub(crate) fn begin(data_folder: &Path) -> Self {
        let started = ENGINE.with_borrow(Weak::upgrade);
        if let Some(engine) = started.filter(|engine| engine.failure().is_none()) {
            return Self(engine);
        }
        let engine = Rc::new(Engine {
            progress: RefCell::new(Progress::Starting),
        });
        ENGINE.set(Rc::downgrade(&engine));
        if let Err(error) = request_environment(&engine, data_folder) {
            engine.fail(&error);
        }
        Self(engine)
    }
}

impl WebViewStart for Start {
    fn poll(&mut self) -> Result<bool, String> {
        match self.0.failure() {
            Some(reason) => Err(reason),
            None => Ok(self.0.environment().is_some()),
        }
    }
}

pub(crate) fn running() -> Option<Rc<Engine>> {
    ENGINE
        .with_borrow(Weak::upgrade)
        .filter(|engine| engine.environment().is_some())
}

pub(crate) fn forget() {
    ENGINE.set(Weak::new());
}

/// webview2-com's wait takes the app's quit message off the queue and only reports it.
pub(crate) fn pass_on_quit(error: &wry::Error) {
    if let wry::Error::WebView2Error(webview2_com::Error::TaskCanceled) = error {
        // SAFETY: posts to the calling thread's own message queue.
        unsafe { PostQuitMessage(0) };
    }
}

impl Engine {
    pub(crate) fn environment(&self) -> Option<ICoreWebView2Environment> {
        match &*self.progress.borrow() {
            Progress::Running { environment, .. } => Some(environment.clone()),
            Progress::Starting | Progress::Failed(_) => None,
        }
    }

    pub(crate) fn close_spare_view(&self) {
        let spare_view = match &mut *self.progress.borrow_mut() {
            Progress::Running { spare_view, .. } => spare_view.take(),
            Progress::Starting | Progress::Failed(_) => None,
        };
        if let Some(view) = spare_view {
            close(&view);
        }
    }

    fn failure(&self) -> Option<String> {
        match &*self.progress.borrow() {
            Progress::Failed(reason) => Some(reason.clone()),
            Progress::Starting | Progress::Running { .. } => None,
        }
    }

    fn fail(&self, error: &windows::core::Error) {
        self.progress.replace(Progress::Failed(format!(
            "WebView2 couldn't start: {error}"
        )));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close_spare_view();
    }
}

fn close(view: &ICoreWebView2Controller) {
    // SAFETY: `view` is a live controller on the thread that created it.
    let _ = unsafe { view.Close() };
}

fn request_environment(engine: &Rc<Engine>, data_folder: &Path) -> windows::core::Result<()> {
    std::fs::create_dir_all(data_folder)?;
    let data_folder = HSTRING::from(std::path::absolute(data_folder)?.as_path());
    let engine = Rc::downgrade(engine);
    let ready = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            let Some(engine) = engine.upgrade() else {
                return Ok(());
            };
            let started = result
                .and_then(|()| environment.ok_or_else(|| E_POINTER.into()))
                .and_then(|environment| request_spare_view(&engine, environment));
            if let Err(error) = started {
                engine.fail(&error);
            }
            Ok(())
        },
    ));
    let options = CoreWebView2EnvironmentOptions::default();
    let mut language = [0; MAX_LOCALE_NAME as usize];
    // SAFETY: the options aren't shared yet, and every buffer and handler outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        options.set_additional_browser_arguments(crate::windows_browser_args());
        let system = u32::from(GetUserDefaultUILanguage());
        let written = LCIDToLocaleName(system, Some(&mut language), LOCALE_ALLOW_NEUTRAL_NAMES);
        let length = usize::try_from(written).unwrap_or_default();
        options.set_language(String::from_utf16_lossy(
            &language[..length.saturating_sub(1)],
        ));
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &data_folder,
            &ICoreWebView2EnvironmentOptions::from(options),
            &ready,
        )
    }
}

/// WebView2 starts its browser with the first view, not with the environment.
fn request_spare_view(
    engine: &Rc<Engine>,
    environment: ICoreWebView2Environment,
) -> windows::core::Result<()> {
    let engine = Rc::downgrade(engine);
    let used_by_view = environment.clone();
    let ready =
        CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, view| {
            let view = result.and_then(|()| view.ok_or_else(|| E_POINTER.into()));
            match (engine.upgrade(), view) {
                (Some(engine), Ok(view)) => {
                    engine.progress.replace(Progress::Running {
                        environment,
                        spare_view: Some(view),
                    });
                }
                (Some(engine), Err(error)) => engine.fail(&error),
                (None, Ok(view)) => close(&view),
                (None, Err(_)) => {}
            }
            Ok(())
        }));
    // SAFETY: WebView2 accepts HWND_MESSAGE as a parent, and keeps its own reference to `ready`.
    unsafe { used_by_view.CreateCoreWebView2Controller(HWND_MESSAGE, &ready) }
}
