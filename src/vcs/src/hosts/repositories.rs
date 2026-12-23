use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::client::RestHostClient;
use crate::hosts::read::text;
use crate::hosts::{HostKind, HttpTransport, SignInMethod, percent_encode, validate_path_segment};

const MOST_PAGES: usize = 10;

/// A repository that the user can reach at a site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteRepository {
    /// Its owner and name, as the site writes them.
    pub name: String,
    pub description: String,
    /// What Git clones, over HTTPS.
    pub address: String,
}

/// Who can own a new repository: the user, or one of the user's organisations or groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    /// `None` for the user.
    group: Option<Group>,
}

impl Owner {
    /// Whether it is an organisation or a group, whose members may see its private repositories.
    pub fn is_shared(&self) -> bool {
        self.group.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Group {
    Named,
    /// GitLab wants the number.
    Numbered(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRepository {
    pub owner: Owner,
    pub name: String,
    pub description: String,
    pub is_private: bool,
}

impl<T: HttpTransport> RestHostClient<T> {
    fn read_repository(&self, value: &Value) -> Option<SiteRepository> {
        let (name, address) = match self.instance().kind {
            HostKind::GitHub | HostKind::Forgejo => ("full_name", "clone_url"),
            HostKind::GitLab => ("path_with_namespace", "http_url_to_repo"),
        };
        let repository = SiteRepository {
            name: text(value, name),
            description: text(value, "description"),
            address: text(value, address),
        };
        let is_there = self.instance().is_at(&repository.address);
        (is_there && !repository.name.is_empty()).then_some(repository)
    }

    /// The repositories the user works in, the latest changed first where the site can sort.
    pub fn list_repositories(&self) -> Result<Vec<SiteRepository>, VcsFailure> {
        let (path, page_size) = match self.instance().kind {
            HostKind::GitHub => ("/user/repos?sort=pushed&per_page=100&page=", 100),
            HostKind::GitLab => (
                "/projects?membership=true&archived=false&simple=true\
                 &order_by=last_activity_at&per_page=100&page=",
                100,
            ),
            HostKind::Forgejo => ("/user/repos?limit=50&page=", 50),
        };
        let url = format!("{}{path}", self.base_url()?);
        let found = self.pages(&url, page_size, MOST_PAGES)?;
        Ok(found
            .iter()
            .filter_map(|value| self.read_repository(value))
            .collect())
    }

    /// `user` and the organisations or groups the user may add repositories to.
    pub fn list_owners(&self, user: &str) -> Result<Vec<Owner>, VcsFailure> {
        let (path, page_size) = match self.instance().kind {
            HostKind::GitHub => ("/user/orgs?per_page=100&page=", 100),
            HostKind::GitLab => ("/groups?min_access_level=30&per_page=100&page=", 100),
            HostKind::Forgejo => ("/user/orgs?limit=50&page=", 50),
        };
        let url = format!("{}{path}", self.base_url()?);
        let groups = self.pages(&url, page_size, MOST_PAGES)?;
        let groups = groups.iter().filter_map(|value| {
            let (name, group) = match self.instance().kind {
                HostKind::GitHub => (text(value, "login"), Group::Named),
                HostKind::Forgejo => (text(value, "username"), Group::Named),
                HostKind::GitLab => {
                    let id = value["id"].as_u64()?;
                    (text(value, "full_path"), Group::Numbered(id))
                }
            };
            let group = Some(group);
            (!name.is_empty()).then_some(Owner { name, group })
        });
        let user = Owner {
            name: user.to_owned(),
            group: None,
        };
        Ok(std::iter::once(user).chain(groups).collect())
    }

    /// Whether the user's sign-in may ask for new repositories. Forgejo's browser sign-in doesn't
    /// ask for that right, because it also lets HikariSub change the account.
    pub fn may_create_repositories(&self) -> Result<bool, VcsFailure> {
        let is_forgejo = self.instance().kind == HostKind::Forgejo;
        Ok(!is_forgejo || self.sign_in()?.method == SignInMethod::Token)
    }

    /// Creates an empty repository.
    pub fn create_repository(&self, new: &NewRepository) -> Result<SiteRepository, VcsFailure> {
        let base = self.base_url()?;
        let name = validate_path_segment("repository name", &new.name)?;
        let by_name = json!({
            "name": name,
            "description": new.description,
            "private": new.is_private,
        });
        let (url, body) = match (self.instance().kind, &new.owner.group) {
            (HostKind::GitLab, group) => {
                let visibility = if new.is_private { "private" } else { "public" };
                let mut body = json!({
                    "name": name,
                    "path": name,
                    "description": new.description,
                    "visibility": visibility,
                });
                if let Some(Group::Numbered(id)) = group {
                    body["namespace_id"] = json!(id);
                }
                (format!("{base}/projects"), body)
            }
            (_, None) => (format!("{base}/user/repos"), by_name),
            (_, Some(_)) => {
                let owner = validate_path_segment("repository owner", &new.owner.name)?;
                let owner = percent_encode(owner);
                (format!("{base}/orgs/{owner}/repos"), by_name)
            }
        };
        let made = self.request_json("POST", url, Some(body))?;
        self.read_repository(&made).ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::Failed,
                "The site made the repository but didn't say where it is.",
            )
        })
    }
}
