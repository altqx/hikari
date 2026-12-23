use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use crate::engine::GitEngine;
use crate::error::VcsFailure;
use crate::hosts::client::RestHostClient;
use crate::hosts::sign_in::HostSignIns;
use crate::hosts::{HostInstance, HttpTransport, RemoteRepoRef, SignInMethod, parse_remote_url};
use crate::prompts::SignInPrompt;

/// The sites HikariSub knows and the user's sign-ins there, for every window and Git job.
#[derive(Clone)]
pub struct Hosts {
    transport: Arc<dyn HttpTransport>,
    sign_ins: Arc<HostSignIns>,
    instances: Arc<RwLock<Vec<HostInstance>>>,
}

impl Hosts {
    pub fn new(transport: Arc<dyn HttpTransport>, sign_ins: Arc<HostSignIns>) -> Self {
        Self {
            transport,
            sign_ins,
            instances: Arc::new(RwLock::new(HostInstance::built_in().into())),
        }
    }

    pub fn transport(&self) -> &dyn HttpTransport {
        &*self.transport
    }

    pub fn sign_ins(&self) -> &HostSignIns {
        &self.sign_ins
    }

    pub fn instances(&self) -> Vec<HostInstance> {
        let instances = self.instances.read();
        instances.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Takes over the sites the user added. One can't stand in for a site known from the start.
    pub fn set_saved(&self, saved: impl IntoIterator<Item = HostInstance>) {
        let mut instances: Vec<HostInstance> = HostInstance::built_in().into();
        for instance in saved {
            if !instances.iter().any(|known| known.host == instance.host) {
                instances.push(instance);
            }
        }
        *self
            .instances
            .write()
            .unwrap_or_else(PoisonError::into_inner) = instances;
    }

    pub fn instance(&self, host: &str) -> Option<HostInstance> {
        let mut instances = self.instances().into_iter();
        instances.find(|known| known.host.eq_ignore_ascii_case(host))
    }

    /// The repository that a remote's URL names, and its site if HikariSub knows it.
    pub fn find(&self, remote_url: &str) -> Option<(RemoteRepoRef, Option<HostInstance>)> {
        let repo = parse_remote_url(remote_url)?;
        let instance = self.instance(&repo.host);
        Some((repo, instance))
    }

    pub fn client(&self, instance: HostInstance) -> RestHostClient<Arc<dyn HttpTransport>> {
        RestHostClient::new(
            instance,
            Arc::clone(&self.transport),
            Arc::clone(&self.sign_ins),
        )
    }

    /// Lets `git` use the sign-ins for those of `addresses` that the user's own credential helpers
    /// have none for. Git then keeps the token from these helpers too, which may write it to a
    /// plain file.
    pub fn answer_for(
        &self,
        git: &mut GitEngine,
        folder: &Path,
        addresses: &[String],
    ) -> AnsweredSites {
        let mut answered = AnsweredSites {
            hosts: self.clone(),
            sites: Vec::new(),
        };
        for instance in self.instances() {
            let is_used = addresses.iter().any(|address| instance.is_at(address));
            let is_signed_in = || matches!(self.sign_ins.read(&instance.host), Ok(Some(_)));
            if is_used && is_signed_in() && !git.has_own_sign_in(folder, instance.web_url()) {
                git.leave_out_credential_helpers(instance.web_url());
                answered.sites.push(instance);
            }
        }
        answered
    }

    /// The site that a push to `address` can't go to yet: neither an account here nor the user's
    /// own credential helpers have a sign-in for it.
    pub fn lacks_sign_in(
        &self,
        git: &GitEngine,
        folder: &Path,
        address: &str,
    ) -> Option<HostInstance> {
        let instances = self.instances().into_iter();
        let site = { instances }.find(|instance| instance.is_at(address))?;
        let is_signed_out = matches!(self.sign_ins.read(&site.host), Ok(None));
        (is_signed_out && !git.has_own_sign_in(folder, site.web_url())).then_some(site)
    }
}

/// The sites whose prompts one Git job gets answered without asking the user.
pub struct AnsweredSites {
    hosts: Hosts,
    sites: Vec<HostInstance>,
}

impl AnsweredSites {
    /// `None` when the user has to answer.
    pub fn answer(&self, prompt: &SignInPrompt) -> Option<String> {
        let (address, asked_user) = match prompt {
            SignInPrompt::UserName { address } => (address, None),
            SignInPrompt::Password { address, user } => (address, Some(user)),
            _ => return None,
        };
        let site = self.sites.iter().find(|site| site.is_at(address))?;
        let current = self.hosts.sign_ins.current(self.hosts.transport(), site);
        let sign_in = current.ok().flatten()?;
        let (user, token) = sign_in.for_git(site.kind);
        match asked_user {
            None => Some(user.to_owned()),
            Some(asked) => (asked == user).then(|| token.to_owned()),
        }
    }
}

/// What the user can do at one site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountState {
    SignedOut,
    SignedIn {
        username: String,
        method: SignInMethod,
        /// Empty when the site didn't name them.
        scopes: Vec<String>,
        /// The sign-in is lost when HikariSub closes.
        is_only_in_memory: bool,
    },
    CannotRead(VcsFailure),
}

impl Hosts {
    pub fn account(&self, instance: &HostInstance) -> AccountState {
        match self.sign_ins.read(&instance.host) {
            Ok(None) => AccountState::SignedOut,
            Ok(Some(sign_in)) => AccountState::SignedIn {
                username: sign_in.username,
                method: sign_in.method,
                scopes: sign_in.scopes,
                is_only_in_memory: self.sign_ins.is_only_in_memory(&instance.host),
            },
            Err(failure) => AccountState::CannotRead(failure),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::{env, fs, process};

    use hikari_seams::NoopCredentialStore;

    use super::*;
    use crate::engine::{TimeLimit, svec};
    use crate::hosts::accounts::TokenGrant;
    use crate::hosts::sign_in::{HostSignIn, Keep};
    use crate::hosts::{HostKind, HttpRequest, HttpResponse};
    use crate::types::TrustMode;

    struct NoNetwork;

    impl HttpTransport for NoNetwork {
        fn send(&self, _: HttpRequest) -> Result<HttpResponse, VcsFailure> {
            unreachable!("a pasted token isn't renewed")
        }
    }

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_saved_site_keeps_its_own_app_and_a_sign_in_made_there() {
        let saved = "gitlab https://git.example.org/api/v4 8f2a.app-id";
        let site = HostInstance::read_saved(saved).unwrap();
        assert_eq!(site.client_id.as_deref(), Some("8f2a.app-id"));
        assert_eq!(site.saved(), saved);
        assert_eq!(HostInstance::read_saved(&format!("{saved} more")), None);

        let at = |kind, api_url, client_id| HostInstance::at(kind, api_url, client_id).unwrap();
        let (api_url, app) = (&*site.api_url, Some("8f2a.app-id"));
        let without_app = at(HostKind::GitLab, api_url, Some(" "));
        assert_eq!(without_app.client_id, None);
        assert_eq!(
            HostInstance::at(HostKind::GitLab, api_url, Some("a b")),
            None
        );
        assert!(site.keeps_sign_in_of(&without_app));
        for changed in [
            without_app,
            at(HostKind::GitLab, api_url, Some("other")),
            at(HostKind::GitLab, "https://git.example.org/v4", app),
            at(HostKind::Forgejo, api_url, app),
        ] {
            assert!(!changed.keeps_sign_in_of(&site), "{changed:?}");
        }
    }

    #[test]
    fn a_token_goes_to_its_own_site_and_never_to_the_users_credential_helper() {
        let list_separator = if cfg!(windows) { ';' } else { ':' };
        let name = format!("hikari-hosts{list_separator}{}", process::id());
        let folder = Folder(env::temp_dir().join(name));
        let root = &folder.0;
        fs::create_dir_all(root).unwrap();
        let mut git = GitEngine::new();
        git.set_trust(TrustMode::Trusted);
        git.set_home_override(Some(root.clone()));
        git.init(root, "main").unwrap();

        let sign_ins = HostSignIns::new(Arc::new(NoopCredentialStore), root.join("locks"));
        let grant = TokenGrant::pasted("secret-token");
        let saved = "gitlab https://git.example.org:8443/api/v4";
        let site = HostInstance::read_saved(saved).unwrap();
        assert_eq!(
            (&*site.host, site.saved()),
            ("git.example.org", saved.to_owned())
        );
        let ana = HostSignIn::new("ana".to_owned(), SignInMethod::Token, grant);
        sign_ins
            .save("github.com", &ana, Keep::UntilClosed)
            .unwrap();
        let hosts = Hosts::new(Arc::new(NoNetwork), Arc::new(sign_ins));
        let remotes = ["https://github.com/fansub/show.git".to_owned()];
        let user_name = |address: &str| SignInPrompt::UserName {
            address: address.to_owned(),
        };
        let password = |user: &str| SignInPrompt::Password {
            address: "https://github.com".to_owned(),
            user: user.to_owned(),
        };

        let helper = "!f() { cat > \"$1.txt\"; }; f";
        git.config_set_local(root, "credential.helper", helper)
            .unwrap();
        let mut for_job = git.clone();
        let answered = hosts.answer_for(&mut for_job, root, &remotes);
        let answer = |prompt: SignInPrompt| answered.answer(&prompt);
        assert_eq!(
            answer(user_name("https://github.com")).as_deref(),
            Some("ana")
        );
        assert_eq!(answer(password("ana")).as_deref(), Some("secret-token"));
        assert_eq!(answer(password("ben")), None);
        for other in [
            "http://github.com",
            "https://github.com:8443",
            "https://github.com.evil.example",
        ] {
            assert_eq!(answer(user_name(other)), None, "{other}");
        }
        let kept = b"protocol=https\nhost=github.com\nusername=ana\npassword=secret-token\n\n";
        let approve = svec(&["credential", "approve"]);
        for_job
            .run_trusted(root, &approve, kept, TimeLimit::Write)
            .unwrap();
        assert!(root.join("get.txt").exists() && !root.join("store.txt").exists());

        fs::remove_file(root.join("get.txt")).unwrap();
        let clone = root.join("clone");
        let mut for_clone = git.begin_clone(&clone).unwrap();
        let answered = hosts.answer_for(&mut for_clone, &clone, &remotes);
        let asked = answered.answer(&user_name("https://github.com"));
        assert_eq!(asked.as_deref(), Some("ana"));
        assert!(!root.join("get.txt").exists() && !clone.join("get.txt").exists());

        let helper = "!f() { echo username=ben; echo password=own; }; f";
        git.config_set_local(root, "credential.helper", helper)
            .unwrap();
        let answered = hosts.answer_for(&mut git, root, &remotes);
        assert_eq!(answered.answer(&user_name("https://github.com")), None);
    }
}
