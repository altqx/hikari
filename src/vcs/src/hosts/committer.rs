use serde_json::Value;

use crate::committer::Committer;
use crate::error::VcsFailure;
use crate::hosts::client::RestHostClient;
use crate::hosts::read::text;
use crate::hosts::shared::Hosts;
use crate::hosts::{HostInstance, HostKind, HttpTransport, parse_remote_url};

impl Hosts {
    /// Who the user is at a site they are signed in to, one of the remotes' `addresses` first.
    pub fn committer(&self, addresses: &[String]) -> Option<Committer> {
        let used: Vec<String> = addresses
            .iter()
            .filter_map(|address| Some(parse_remote_url(address)?.host))
            .collect();
        let mut sites = self.instances();
        sites.sort_by_key(|site| {
            !used
                .iter()
                .any(|host| host.eq_ignore_ascii_case(&site.host))
        });
        sites
            .into_iter()
            .filter(|site| matches!(self.sign_ins().read(&site.host), Ok(Some(_))))
            .find_map(|site| self.client(site).committer().ok())
    }
}

impl<T: HttpTransport> RestHostClient<T> {
    fn committer(&self) -> Result<Committer, VcsFailure> {
        let user = format!("{}/user", self.base_url()?);
        let hides_email = self.instance().kind == HostKind::Forgejo && {
            let settings = self.request_json("GET", format!("{user}/settings"), None);
            settings.map_or(true, |it| it["hide_email"].as_bool() != Some(false))
        };
        let user = self.request_json("GET", user, None)?;
        Ok(committer_of(self.instance(), &user, hides_email))
    }
}

fn committer_of(site: &HostInstance, user: &Value, hides_email: bool) -> Committer {
    let (login, name, email) = match site.kind {
        HostKind::GitHub => ("login", "name", "email"),
        HostKind::GitLab => ("username", "name", "public_email"),
        HostKind::Forgejo => ("login", "full_name", "email"),
    };
    let login = text(user, login);
    let host = &site.host;
    let no_reply = match (site.kind, user["id"].as_u64()) {
        (HostKind::GitHub, Some(id)) => format!("{id}+{login}@users.noreply.{host}"),
        (HostKind::GitLab, Some(id)) => format!("{id}-{login}@users.noreply.{host}"),
        (HostKind::GitHub | HostKind::GitLab, None) => String::new(),
        (HostKind::Forgejo, _) => format!("{login}@noreply.{host}"),
    };
    let given = |name: &str| Some(text(user, name).trim().to_owned()).filter(|it| !it.is_empty());
    Committer {
        name: given(name).unwrap_or(login),
        email: given(email).filter(|_| !hides_email).unwrap_or(no_reply),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_hidden_address_is_never_suggested() {
        let [github, gitlab, codeberg] = HostInstance::built_in();
        let hidden = json!({ "id": 17, "login": "ana", "name": null, "email": null });
        let public =
            json!({ "id": 17, "login": "ana", "name": "Ana B", "email": "ana@example.com" });
        let on_gitlab = json!({
            "id": 17, "username": "ana", "name": "Ana B",
            "email": "private@example.com", "public_email": "",
        });
        let on_codeberg =
            json!({ "id": 17, "login": "ana", "full_name": "", "email": "ana@example.com" });
        for (site, user, hides, name, email) in [
            (
                &github,
                &hidden,
                false,
                "ana",
                "17+ana@users.noreply.github.com",
            ),
            (&github, &public, false, "Ana B", "ana@example.com"),
            (
                &gitlab,
                &on_gitlab,
                false,
                "Ana B",
                "17-ana@users.noreply.gitlab.com",
            ),
            (
                &codeberg,
                &on_codeberg,
                true,
                "ana",
                "ana@noreply.codeberg.org",
            ),
            (&codeberg, &on_codeberg, false, "ana", "ana@example.com"),
        ] {
            let found = committer_of(site, user, hides);
            assert_eq!((&*found.name, &*found.email), (name, email));
        }
    }
}
