#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    EditsText,
    Separator,
    Other,
}

fn kept_with_inner_separators(entries: &[Entry]) -> Vec<bool> {
    let mut kept = vec![false; entries.len()];
    let mut separator = None;
    let mut group_above = false;
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            Entry::EditsText => {
                if let Some(separator) = separator.take() {
                    kept[separator] = true;
                }
                kept[index] = true;
                group_above = true;
            }
            Entry::Separator if group_above => separator = Some(index),
            Entry::Separator | Entry::Other => {}
        }
    }
    kept
}

#[cfg(target_os = "linux")]
pub(crate) fn install(view: &webkit2gtk::WebView) {
    use webkit2gtk::{
        ContextMenuAction, ContextMenuExt as _, ContextMenuItemExt as _, HitTestResultExt as _,
        WebViewExt as _,
    };

    view.connect_context_menu(|_, menu, _, target| {
        if !target.context_is_editable() {
            return true;
        }
        let items = menu.items();
        let entries: Vec<Entry> = items
            .iter()
            .map(|item| match item.stock_action() {
                _ if item.is_separator() => Entry::Separator,
                ContextMenuAction::Cut
                | ContextMenuAction::Copy
                | ContextMenuAction::Paste
                | ContextMenuAction::Delete
                | ContextMenuAction::SelectAll => Entry::EditsText,
                _ => Entry::Other,
            })
            .collect();
        for (item, keep) in items.iter().zip(kept_with_inner_separators(&entries)) {
            if !keep {
                menu.remove(item);
            }
        }
        false
    });
}

#[cfg(target_os = "windows")]
pub(crate) fn install(webview: &wry::WebView) -> Result<(), String> {
    use webview2_com::ContextMenuRequestedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_11;
    use windows::core::Interface as _;
    use wry::WebViewExtWindows as _;

    let core: ICoreWebView2_11 = webview.webview().cast().map_err(|e| e.to_string())?;
    let handler = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let commands_left = leave_text_commands(&args);
        if let Ok(true) = commands_left {
            return Ok(());
        }
        // SAFETY: `args` is the live event WebView2 passed to this handler.
        unsafe { args.SetHandled(true) }
    }));
    let mut token = 0;
    // SAFETY: `core` is the live web view, which keeps its own reference to `handler`.
    unsafe { core.add_ContextMenuRequested(&handler, &mut token) }.map_err(|e| e.to_string())
}

#[cfg(target_os = "windows")]
fn leave_text_commands(
    args: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ContextMenuRequestedEventArgs,
) -> windows::core::Result<bool> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
    };
    use webview2_com::take_pwstr;
    use windows::core::{BOOL, PWSTR};

    let mut editable = BOOL::default();
    // SAFETY: `args` is a live event, and `editable` outlives the call.
    unsafe { args.ContextMenuTarget()?.IsEditable(&mut editable)? };
    if !editable.as_bool() {
        return Ok(false);
    }
    let mut count = 0;
    // SAFETY: `args` is a live event, and `count` outlives the call.
    let items = unsafe {
        let items = args.MenuItems()?;
        items.Count(&mut count)?;
        items
    };
    let mut entries = Vec::new();
    for index in 0..count {
        let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default();
        let mut name = PWSTR::null();
        // SAFETY: `index` is below `Count`, and both values outlive the calls.
        unsafe {
            let item = items.GetValueAtIndex(index)?;
            item.Kind(&mut kind)?;
            item.Name(&mut name)?;
        }
        let name = take_pwstr(name);
        entries.push(match name.as_str() {
            _ if kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR => Entry::Separator,
            "undo" | "redo" | "cut" | "copy" | "paste" | "delete" | "selectAll" => Entry::EditsText,
            _ => Entry::Other,
        });
    }
    for (index, keep) in (0..count).zip(kept_with_inner_separators(&entries)).rev() {
        if !keep {
            // SAFETY: entries go from last to first, so `index` is still valid.
            unsafe { items.RemoveValueAtIndex(index)? };
        }
    }
    Ok(entries.contains(&Entry::EditsText))
}
