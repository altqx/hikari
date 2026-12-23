use std::cell::Cell;
use std::rc::Rc;

use gpui::App;
use hikari_plugin_protocol::manifest::FormatContribution;
use hikari_plugin_runtime::process::Ask;
use serde_json::Value;

use crate::processes::{CommandDone, ask_plugin};
use crate::runtime::PluginRuntimeGlobal;

/// A file format that a plugin which is on reads or writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginFormat {
    /// `plugin:<plugin id>/<format id>`.
    pub id: String,
    pub plugin: String,
    pub plugin_name: String,
    pub format: FormatContribution,
}

impl PluginFormat {
    pub fn has_extension(&self, extension: &str) -> bool {
        let mut known = self.format.extensions.iter();
        known.any(|known| known.eq_ignore_ascii_case(extension))
    }

    /// The extension a new file of this format gets.
    pub fn extension(&self) -> &str {
        self.format.extensions.first().map_or("", String::as_str)
    }
}

/// The formats of the plugins that are on, in the order the plugins were installed.
pub fn plugin_formats(cx: &App) -> Vec<PluginFormat> {
    let Some(runtime) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    runtime.with_state(|state| {
        let mut plugins: Vec<_> = state
            .plugins
            .values()
            .filter(|p| p.shows_content())
            .collect();
        plugins.sort_by_key(|plugin| plugin.installed);
        let formats = plugins.into_iter().flat_map(|plugin| {
            plugin.manifest.formats.iter().map(|format| PluginFormat {
                id: format!("plugin:{}/{}", plugin.id, format.id),
                plugin: plugin.id.clone(),
                plugin_name: plugin.name.clone(),
                format: format.clone(),
            })
        });
        formats.collect()
    })
}

pub(crate) fn format_title(plugin: &str, format: &str, cx: &App) -> String {
    let mut known = plugin_formats(cx).into_iter();
    known
        .find(|known| known.plugin == plugin && known.format.id == format)
        .map_or_else(|| format.to_owned(), |known| known.format.title)
}

/// Why a plugin gave no file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatProblem {
    NotRunning,
    Failed(String),
}

type FormatDone<T> = Box<dyn FnOnce(Result<T, FormatProblem>, &mut App)>;

fn ask<T: 'static>(
    format: &PluginFormat,
    ask: Ask,
    read: fn(Value) -> Option<T>,
    done: FormatDone<T>,
    cx: &mut App,
) {
    let done = Rc::new(Cell::new(Some(done)));
    let refused = Rc::clone(&done);
    let answered: CommandDone = Box::new(move |result, cx| {
        let result = result.map_err(FormatProblem::Failed).and_then(|value| {
            let unreadable = || FormatProblem::Failed("its answer can't be read".to_owned());
            read(value).ok_or_else(unreadable)
        });
        if let Some(done) = done.take() {
            done(result, cx);
        }
    });
    if ask_plugin(&format.plugin, ask, answered, cx).is_err()
        && let Some(done) = refused.take()
    {
        done(Err(FormatProblem::NotRunning), cx);
    }
}

/// Has the plugin write `snapshot`, a Document as `lines.list` and its siblings give it.
pub fn export_through_plugin(
    format: &PluginFormat,
    snapshot: Value,
    options: Value,
    done: FormatDone<Vec<u8>>,
    cx: &mut App,
) {
    let export = Ask::Export {
        format: format.format.id.clone(),
        snapshot,
        options,
    };
    let bytes = |answer: Value| hikari_base64::decode(answer["bytes_b64"].as_str()?.as_bytes());
    ask(format, export, bytes, done, cx);
}

/// Has the plugin read a file; the answer holds its lines, styles and script info.
pub fn import_through_plugin(
    format: &PluginFormat,
    bytes: Vec<u8>,
    file_name: String,
    done: FormatDone<Value>,
    cx: &mut App,
) {
    let import = Ask::Import {
        format: format.format.id.clone(),
        bytes,
        file_name,
    };
    ask(format, import, Some, done, cx);
}
