use std::env;
use std::path::Path;

use crate::engine::{GitEngine, NO_CONFIG_MATCH, TimeLimit, check_output, svec};
use crate::error::{VcsFailure, VcsProblem};

const NAME: &str = "user.name";
const EMAIL: &str = "user.email";
const UNNAMED: [&str; 4] = [
    "Please tell me who you are",
    "empty ident name",
    "auto-detection is disabled",
    "consists only of disallowed characters",
];

/// The name and e-mail that Git writes into the user's commits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committer {
    pub name: String,
    pub email: String,
}

impl Committer {
    /// Whether Git takes both, and the e-mail looks like one.
    pub fn is_complete(&self) -> bool {
        let is_allowed = |text: &str| !text.contains(|c: char| c.is_control() || "<>".contains(c));
        let says_something = |c: char| !c.is_whitespace() && !".,:;\"\\'".contains(c);
        let is_address = self.email.split_once('@').is_some_and(|(user, site)| {
            !user.is_empty() && !site.is_empty() && !self.email.contains(char::is_whitespace)
        });
        is_allowed(&self.name)
            && self.name.contains(says_something)
            && is_allowed(&self.email)
            && is_address
    }
}

pub(crate) fn says_unnamed(why: &str) -> bool {
    UNNAMED.iter().any(|text| why.contains(text))
}

pub(crate) fn unnamed() -> VcsFailure {
    VcsFailure::new(
        VcsProblem::NoCommitter,
        "Git doesn't know who is committing. The user can commit once in the Source control panel, which asks for the name and e-mail, or set user.name and user.email in Git.",
    )
}

impl GitEngine {
    /// What Git knows of the committer when a commit in `repo` still lacks a name or an e-mail, and
    /// `None` when it lacks nothing. What Git would make up from the computer's name doesn't count.
    pub fn missing_committer(&self, repo: &Path) -> Result<Option<Committer>, VcsFailure> {
        let only_given = ["-c", "user.useConfigOnly=true"];
        let settings: &[&str] = match env::var_os("EMAIL") {
            Some(email) if !email.is_empty() => &[],
            _ => &only_given,
        };
        if self.knows_committer(repo, settings)? {
            return Ok(None);
        }
        Ok(Some(Committer {
            name: self.setting(repo, NAME)?,
            email: self.setting(repo, EMAIL)?,
        }))
    }

    /// Keeps `committer` in the user's own Git settings, for every repository without its own.
    pub fn set_committer(&self, repo: &Path, committer: &Committer) -> Result<(), VcsFailure> {
        for (key, value) in [(NAME, &committer.name), (EMAIL, &committer.email)] {
            if self.setting(repo, key)? != *value {
                let args = svec(&["config", "--global", "--replace-all", key, value]);
                self.write(repo, &args)?;
            }
        }
        Ok(())
    }

    /// Whether the current branch has commits that a pull would merge or rebase.
    pub fn pull_may_commit(&self, repo: &Path) -> Result<bool, VcsFailure> {
        if self.has_no_commit(repo)? {
            return Ok(false);
        }
        let args = svec(&["rev-list", "--count", "@{upstream}..HEAD"]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        Ok(out.exit_code != 0 || out.stdout.trim_ascii() != b"0")
    }

    /// Without a committer, Git would stop a rebase half way and leave it open.
    pub(crate) fn check_committer(&self, repo: &Path) -> Result<(), VcsFailure> {
        if self.knows_committer(repo, &[])? {
            Ok(())
        } else {
            Err(unnamed())
        }
    }

    fn knows_committer(&self, repo: &Path, settings: &[&str]) -> Result<bool, VcsFailure> {
        for who in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
            let mut args = svec(settings);
            args.extend(svec(&["var", who]));
            let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
            let answer = check_output(&out, repo);
            if answer.is_err_and(|failure| failure.problem == VcsProblem::NoCommitter) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn setting(&self, repo: &Path, key: &str) -> Result<String, VcsFailure> {
        let args = svec(&["config", "--get", key]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        if out.exit_code == NO_CONFIG_MATCH {
            return Ok(String::new());
        }
        check_output(&out, repo)?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }
}
