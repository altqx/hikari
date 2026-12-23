use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use gpui::App;
use hikari_shell::builtin_theme_title;
use hikari_theme::{
    BuiltinTheme, ColourTheme, HikariTheme, ThemeName, colour_themes, complete, write,
};
use serde_json::json;

use crate::installing::{install_dev_folder, no_user_folder, plugin_installer, tell_not_installed};
use crate::wiring::tr;

/// Writes the theme on screen as a new plugin in a folder under `parent`, and offers to load it.
pub(crate) fn save_theme_copy(parent: PathBuf, cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        return tell_not_installed(Some(no_user_folder(cx)), cx);
    };
    let theme = theme_on_screen(cx);
    let title = match &theme.name {
        ThemeName::BuiltIn(theme) => tr(cx, builtin_theme_title(*theme), &[]),
        ThemeName::Plugin { title, .. } => title.clone(),
    };
    let title = tr(cx, "plugins-copy-192718eb", &[("arg1", title)]);
    let written = cx.background_executor().spawn(async move {
        let installed = installer.registry().unwrap_or_default();
        write_theme_plugin(&theme, &title, &author(), &parent, |id| {
            installed.contains_key(id)
        })
    });
    cx.spawn(async move |cx| {
        let written = written.await;
        cx.update(|cx| match written {
            Ok(folder) => install_dev_folder(folder, cx),
            Err(folder) => {
                let folder = folder.display().to_string();
                let why = tr(cx, "plugins-can-t-write-the-theme", &[("arg1", folder)]);
                tell_not_installed(Some(why), cx);
            }
        });
    })
    .detach();
}

fn theme_on_screen(cx: &App) -> ColourTheme {
    let shown = HikariTheme::try_global(cx).map(|theme| theme.id.as_str());
    colour_themes(cx)
        .into_iter()
        .find(|theme| Some(theme.id.as_str()) == shown)
        .unwrap_or_else(|| BuiltinTheme::default().into())
}

fn author() -> String {
    ["USER", "USERNAME"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|user| !user.is_empty())
        .or_else(|| {
            let home = std::env::home_dir()?;
            Some(home.file_name()?.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "HikariSub".to_owned())
}

fn slug_of(theme_id: &str) -> String {
    let name = theme_id.rsplit('/').next().unwrap_or(theme_id);
    let mut slug = String::new();
    for c in name.chars() {
        let starts_word = c.is_uppercase() || !c.is_ascii_alphanumeric();
        if starts_word && !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "theme" } else { slug }.to_owned()
}

/// Writes `theme` with every colour filled in as a data-only plugin whose id isn't `taken`. Gives
/// its folder, or the folder that couldn't be written.
pub(crate) fn write_theme_plugin(
    theme: &ColourTheme,
    title: &str,
    author: &str,
    parent: &Path,
    taken: impl Fn(&str) -> bool,
) -> Result<PathBuf, PathBuf> {
    let slug = slug_of(&theme.id);
    let names = std::iter::once(format!("{slug}-copy"))
        .chain((2_u32..).map(|n| format!("{slug}-copy-{n}")));
    let mut free = names
        .map(|name| (format!("local.{name}"), parent.join(name)))
        .filter(|(id, folder)| !taken(id) && folder.symlink_metadata().is_err());
    let Some((id, folder)) = free.next() else {
        return Err(parent.to_owned());
    };
    let theme_file = format!("themes/{slug}.json");
    let manifest = json!({
        "id": id,
        "name": title,
        "version": "1.0.0",
        "api": 1,
        "authors": [author],
        "contributes": {
            "themes": [{
                "id": slug,
                "title": title,
                "type": theme.file.theme_type.name(),
                "path": theme_file,
            }],
        },
    });
    let write_all = || {
        fs::create_dir_all(folder.join("themes"))?;
        write_new(
            &folder.join("hikari-plugin.json"),
            &format!("{manifest:#}\n"),
        )?;
        write_new(&folder.join(&theme_file), &write(&complete(&theme.file)))
    };
    match write_all() {
        Ok(()) => Ok(folder),
        Err(_) => Err(folder),
    }
}

fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(text.as_bytes())
}
