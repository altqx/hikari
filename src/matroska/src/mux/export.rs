use std::fs;
use std::path::Path;

use crate::mux::error::not_writable;
use crate::mux::input_hash::tags_xml;
use crate::mux::queue::keep_files;
use crate::mux::recipes::{bad_recipe, build_mkvmerge_options, format_command_line};
use crate::mux::tool::path_argument;
use crate::mux::{MkvToolNixTools, MuxError, MuxPlan};

const INPUT_HASH_FILE: &str = "input-hash.xml";

/// A mux that runs without HikariSub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedMux {
    /// What mkvmerge reads from `@options.json`.
    pub options_json: String,
    pub command_line: String,
}

/// Copies the files of `plan` that are inside `from` to `into`, for options that mux the copies to
/// the same file as `plan`.
pub fn export_mux(
    mut plan: MuxPlan,
    from: &Path,
    into: &Path,
    tools: &MkvToolNixTools,
) -> Result<ExportedMux, MuxError> {
    build_mkvmerge_options(&plan, tools.version)?;
    fs::create_dir_all(into).map_err(not_writable(into))?;
    keep_files(&mut plan, from, into)?;
    let mut options = build_mkvmerge_options(&plan, tools.version)?;
    if let Some(hash) = &plan.input_hash {
        let tags = into.join(INPUT_HASH_FILE);
        fs::write(&tags, tags_xml(hash)).map_err(not_writable(&tags))?;
        options.extend(["--global-tags".to_owned(), path_argument(&tags)]);
    }
    Ok(ExportedMux {
        options_json: serde_json::to_string_pretty(&options).map_err(bad_recipe)?,
        command_line: format_command_line(&tools.mkvmerge.to_string_lossy(), &options),
    })
}
