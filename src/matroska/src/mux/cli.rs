use std::path::PathBuf;

use super::MuxError;

const MOST_JOBS: usize = 4;

/// The arguments of `hikarisub mux`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxCli {
    pub task: MuxCliTask,
    pub output: Option<PathBuf>,
    pub video: Option<PathBuf>,
    pub preset: Option<String>,
    pub jobs: usize,
    pub force: bool,
    pub dry_run: bool,
    pub trust: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxCliTask {
    Help,
    File(PathBuf),
    /// Every episode of the Project in this folder, or in the current one.
    All(Option<PathBuf>),
    Changed(Option<PathBuf>),
    ExportRecipe(PathBuf),
    /// Makes a recipe, the output, of a MKVToolNix GUI settings file.
    ImportMtxcfg(PathBuf),
}

impl MuxCli {
    /// Reads the arguments after `mux`.
    pub fn parse(args: &[String]) -> Result<Self, MuxError> {
        let mut cli = Self {
            task: MuxCliTask::Help,
            output: None,
            video: None,
            preset: None,
            jobs: 1,
            force: false,
            dry_run: false,
            trust: false,
        };
        let mut kind = None;
        let mut paths = Vec::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next().ok_or_else(|| MuxError::MissingArgument {
                    after: arg.to_owned(),
                })
            };
            match arg.as_str() {
                "-h" | "--help" => return Ok(cli),
                "--all" | "--changed" | "--export-recipe" | "--import-mtxcfg" => {
                    if kind.replace(arg.as_str()).is_some() {
                        return Err(bad_argument(arg));
                    }
                }
                "--force" => cli.force = true,
                "--dry-run" => cli.dry_run = true,
                "--trust" => cli.trust = true,
                "-o" | "--output" => cli.output = Some(value()?.into()),
                "--video" => cli.video = Some(value()?.into()),
                "--preset" => cli.preset = Some(value()?.to_owned()),
                "--jobs" => {
                    let jobs = value()?;
                    let number = jobs.parse().ok();
                    let number = number.filter(|jobs| (1..=MOST_JOBS).contains(jobs));
                    cli.jobs = number.ok_or_else(|| MuxError::BadJobs {
                        value: jobs.clone(),
                        max: MOST_JOBS,
                    })?;
                }
                other if other.starts_with('-') => return Err(bad_argument(other)),
                _ => paths.push(arg),
            }
        }
        if let Some(extra) = paths.get(1) {
            return Err(bad_argument(extra));
        }
        let path = paths.first().map(PathBuf::from);
        let missing = |after: &str| MuxError::MissingArgument {
            after: after.to_owned(),
        };
        cli.task = match (kind, path) {
            (Some("--all"), folder) => MuxCliTask::All(folder),
            (Some("--changed"), folder) => MuxCliTask::Changed(folder),
            (kind, None) => return Err(missing(kind.unwrap_or("mux"))),
            (Some("--export-recipe"), Some(file)) => MuxCliTask::ExportRecipe(file),
            (Some(import), Some(file)) => {
                if cli.output.is_none() {
                    return Err(missing(import));
                }
                MuxCliTask::ImportMtxcfg(file)
            }
            (None, Some(file)) => MuxCliTask::File(file),
        };
        let (names_output, names_video, writes_recipe) = match &cli.task {
            MuxCliTask::All(_) | MuxCliTask::Changed(_) => (false, false, false),
            MuxCliTask::ExportRecipe(_) => (true, true, true),
            MuxCliTask::ImportMtxcfg(_) => (true, false, true),
            MuxCliTask::File(_) | MuxCliTask::Help => (true, true, false),
        };
        for (argument, is_bad) in [
            ("--output", cli.output.is_some() && !names_output),
            ("--video", cli.video.is_some() && !names_video),
            ("--dry-run", cli.dry_run && writes_recipe),
        ] {
            if is_bad {
                return Err(bad_argument(argument));
            }
        }
        Ok(cli)
    }
}

fn bad_argument(argument: &str) -> MuxError {
    MuxError::BadArgument {
        argument: argument.to_owned(),
    }
}
