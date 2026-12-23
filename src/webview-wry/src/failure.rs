use hikari_webview_core::{IpcCallback, VIEW_FAILED_MESSAGE};

#[cfg(target_os = "linux")]
pub(crate) fn report(webview: &wry::WebView, on_failure: IpcCallback) {
    use webkit2gtk::WebViewExt as _;
    use wry::WebViewExtUnix as _;

    webview
        .webview()
        .connect_web_process_terminated(move |_, _| on_failure(VIEW_FAILED_MESSAGE.to_owned()));
}

#[cfg(target_os = "windows")]
pub(crate) fn report(webview: &wry::WebView, on_failure: IpcCallback) -> Result<(), String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    };
    use webview2_com::ProcessFailedEventHandler;
    use wry::WebViewExtWindows as _;

    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        // SAFETY: `args` is a live event, and `kind` outlives the call.
        unsafe { args.ProcessFailedKind(&mut kind)? };
        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
            || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
        {
            on_failure(VIEW_FAILED_MESSAGE.to_owned());
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: the live web view keeps its own reference to `handler`.
    unsafe { webview.webview().add_ProcessFailed(&handler, &mut token) }.map_err(|e| e.to_string())
}
