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
        let (mut all, mut changed) = (false, false);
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
                "--all" => all = true,
                "--changed" => changed = true,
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
                    cli.jobs = number.ok_or_else(|| bad_argument(jobs))?;
                }
                other if other.starts_with('-') => return Err(bad_argument(other)),
                _ => paths.push(arg),
            }
        }
        if let Some(extra) = paths.get(1) {
            return Err(bad_argument(extra));
        }
        let path = paths.first().map(PathBuf::from);
        cli.task = match (all, changed, path) {
            (true, true, _) => return Err(bad_argument("--changed")),
            (true, false, folder) => MuxCliTask::All(folder),
            (false, true, folder) => MuxCliTask::Changed(folder),
            (false, false, Some(file)) => MuxCliTask::File(file),
            (false, false, None) => {
                return Err(MuxError::MissingArgument {
                    after: "mux".to_owned(),
                });
            }
        };
        let is_batch = !matches!(cli.task, MuxCliTask::File(_));
        for (argument, is_given) in [
            ("--output", cli.output.is_some()),
            ("--video", cli.video.is_some()),
        ] {
            if is_batch && is_given {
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
