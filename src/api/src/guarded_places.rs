use std::path::{Path, PathBuf};

use crate::folder::weakly_canonical;

const PROJECT_PLACES: [&str; 5] = [
    ".hikari/project.toml",
    ".hikari/project.local.toml",
    ".hikari/credentials.toml",
    ".hikari/automation",
    ".hikari/skills",
];
const GIT_NAMES: [&str; 2] = [".git", ".gitconfig"];
const LUA_APPROVAL_ENDING: &str = ".lua-asks";
const GIT_FOLDER_PARTS: [&str; 3] = ["HEAD", "objects", "refs"];

/// Where the app keeps its settings, the code it runs and the instructions the AI follows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppPlaces {
    /// Folders and files only the app and the user change, with everything in them.
    pub own: Vec<PathBuf>,
    /// Folders inside `own` that plugins may write.
    pub plugin_data: Vec<PathBuf>,
    /// The user's own graphs, whose Lua runs without asking.
    pub graph_library: Option<PathBuf>,
    /// The roots of the open Projects.
    pub projects: Vec<PathBuf>,
}

fn resolved(path: &Path) -> PathBuf {
    weakly_canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

fn without_case(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_uppercase().to_lowercase())
}

fn in_git_folder(real: &Path) -> bool {
    without_case(real)
        .iter()
        .any(|part| GIT_NAMES.iter().any(|name| part == *name))
        || real.ancestors().skip(1).any(|folder| {
            GIT_FOLDER_PARTS
                .iter()
                .all(|part| folder.join(part).exists())
        })
}

pub(crate) struct GuardedPath {
    pub(crate) real: String,
    /// A file here can make Lua run without asking, so not even a reviewed write reaches it.
    pub(crate) trusts_lua: bool,
}

/// `target` when the app reads settings or runs code from it: in its own folders,
/// in a Project open or above the file, in a Git folder, or a record of approved Lua.
pub(crate) fn guarded_path(target: &Path, places: &AppPlaces) -> Option<GuardedPath> {
    let real = resolved(target);
    let folded = without_case(&real);
    let within = |place: &Path| folded.starts_with(without_case(&resolved(place)));
    let in_app = places.own.iter().any(|own| within(own))
        && !places.plugin_data.iter().any(|data| within(data));
    let in_project = || {
        places
            .projects
            .iter()
            .map(PathBuf::as_path)
            .chain(real.ancestors().skip(1))
            .any(|root| PROJECT_PLACES.iter().any(|place| within(&root.join(place))))
    };
    let trusts_lua = folded.to_string_lossy().ends_with(LUA_APPROVAL_ENDING)
        || places.graph_library.iter().any(|folder| within(folder));
    (in_app || trusts_lua || in_git_folder(&real) || in_project()).then(|| GuardedPath {
        real: real.to_string_lossy().into_owned(),
        trusts_lua,
    })
}
