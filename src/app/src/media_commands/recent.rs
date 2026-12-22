use gpui::App;
use hikari_settings::WindowId;
use hikari_shell::SettingsHandle;
use hikari_workspace::RecentFiles;

pub(crate) fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', std::path::MAIN_SEPARATOR_STR)
    } else {
        path.to_owned()
    }
}

pub(crate) fn remember_recent(id: &str, path: &str, cx: &mut App) {
    let path = native_separators(path);
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let mut recent = RecentFiles::new();
        recent.set(settings.list(id, WindowId(0)));
        recent.add(path, None);
        let _ = settings.set(id, recent.entries().to_vec(), cx);
    });
}

pub(crate) fn forget_recent(id: &str, path: &str, cx: &mut App) {
    let path = native_separators(path);
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let mut recent = RecentFiles::new();
        recent.set(settings.list(id, WindowId(0)));
        if recent.remove(&path) {
            let _ = settings.set(id, recent.entries().to_vec(), cx);
        }
    });
}
