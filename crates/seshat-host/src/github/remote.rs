//! Which GitHub repository a folder is a copy of, from its git remotes. Only the owner and the name are taken from an
//! address: a user or a password written in it is never kept, shown or sent.

use std::path::Path;

use reqwest::Url;
use serde::Serialize;

use crate::project::pull_request::git;

/// A git remote that points at a GitHub repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct GitHubRemote {
    /// The remote's name (`origin`).
    pub name: String,
    /// The account or organization that owns the repository.
    pub owner: String,
    /// The repository's name.
    pub repo: String,
}

/// Whether `text` can be an owner or a repository's name: it then enters an API path as it is.
pub(super) fn plain(text: &str, dots: bool) -> bool {
    !text.is_empty()
        && text.len() <= 100
        && text != "."
        && text != ".."
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || (dots && c == '.'))
}

/// The owner and name in the address of a remote, when it is a repository of github.com: `https://`, `ssh://`,
/// `git://` or the `user@host:path` form. A host that only looks like GitHub's is refused.
fn repository_of(address: &str) -> Option<(String, String)> {
    let address = address.trim();
    let (host, path, ssh) = if address.contains("://") {
        let url = Url::parse(address).ok()?;
        if !matches!(url.scheme(), "https" | "http" | "ssh" | "git" | "git+ssh") {
            return None;
        }
        let ssh = url.scheme().ends_with("ssh");
        (url.host_str()?.to_owned(), url.path().to_owned(), ssh)
    } else {
        let (login, path) = address.split_once(':')?;
        if login.contains(['/', '\\']) {
            return None;
        }
        let host = login.rsplit('@').next()?;
        (host.to_owned(), path.to_owned(), true)
    };
    let host = host.to_ascii_lowercase();
    // GitHub's SSH also answers on its own host, over the HTTPS port.
    if host != "github.com" && !(ssh && host == "ssh.github.com") {
        return None;
    }
    let path = path.trim_matches('/');
    let (owner, repo) = path.split_once('/')?;
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    (plain(owner, false) && plain(repo, true)).then(|| (owner.to_owned(), repo.to_owned()))
}

/// The GitHub remotes in the lines of `git remote -v` (their fetch addresses).
fn parse(listed: &str) -> Vec<GitHubRemote> {
    listed
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('\t')?;
            let address = rest.strip_suffix(" (fetch)").or_else(|| {
                // A partial clone adds its filter after the direction.
                rest.split_once(" (fetch) ").map(|(address, _)| address)
            })?;
            let (owner, repo) = repository_of(address)?;
            Some(GitHubRemote {
                name: name.to_owned(),
                owner,
                repo,
            })
        })
        .collect()
}

/// The GitHub remotes of the repository `dir` is in, as git reads them (its rewrites of addresses applied).
///
/// # Errors
/// What git said: the folder is not in a repository, or git could not run.
pub(super) async fn read(dir: &Path) -> Result<Vec<GitHubRemote>, String> {
    Ok(parse(&git(dir, &["remote", "-v"]).await?))
}

/// The remote to read: `origin` when it is GitHub's, else the only GitHub remote; and the others.
pub(super) fn choose(mut remotes: Vec<GitHubRemote>) -> (Option<GitHubRemote>, Vec<GitHubRemote>) {
    let chosen = remotes
        .iter()
        .position(|remote| remote.name == "origin")
        .or_else(|| (remotes.len() == 1).then_some(0))
        .map(|index| remotes.remove(index));
    (chosen, remotes)
}

#[cfg(test)]
mod tests {
    use super::{GitHubRemote, choose, parse, repository_of};

    #[test]
    fn the_forms_of_a_github_address_give_the_owner_and_the_name() {
        for address in [
            "https://github.com/Owner/my.repo.git",
            "https://github.com/Owner/my.repo",
            "https://github.com/Owner/my.repo/",
            "https://user:ghp_secret@github.com/Owner/my.repo.git",
            "http://GitHub.com/Owner/my.repo",
            "git://github.com/Owner/my.repo.git",
            "ssh://git@github.com/Owner/my.repo.git",
            "ssh://git@ssh.github.com:443/Owner/my.repo.git",
            "git@github.com:Owner/my.repo.git",
            "github.com:Owner/my.repo",
        ] {
            assert_eq!(
                repository_of(address),
                Some(("Owner".to_owned(), "my.repo".to_owned())),
                "{address}"
            );
        }
    }

    #[test]
    fn an_address_that_is_not_a_repository_of_github_is_refused() {
        for address in [
            "https://gitlab.com/o/r.git",
            "https://github.com.evil.example/o/r",
            "https://evil.example/github.com/o/r",
            "https://github.com@evil.example/o/r",
            "git@github.com.evil.example:o/r",
            "github.com@evil.example:o/r",
            "https://ssh.github.com/o/r",
            "ftp://github.com/o/r",
            "https://github.com/o",
            "https://github.com/o/r/pull/1",
            "https://github.com/o/%2e%2e%2f",
            "git@github.com:../r",
            "git@github.com:o/r?x=1",
            "git@github-work:o/r",
            r"C:\Users\me\repo",
            "../repo",
            "",
        ] {
            assert_eq!(repository_of(address), None, "{address}");
        }
    }

    #[test]
    fn origin_is_chosen_else_the_only_github_remote() {
        let listed = "backup\t/srv/backup.git (fetch)\n\
                      origin\thttps://x:ghp_secret@github.com/me/fork.git (fetch)\n\
                      origin\thttps://github.com/me/fork.git (push)\n\
                      upstream\tgit@github.com:them/project.git (fetch) [blob:none]\n\
                      upstream\tgit@github.com:them/project.git (push)";
        let remotes = parse(listed);
        assert_eq!(remotes.len(), 2, "{remotes:?}");
        assert!(!format!("{remotes:?}").contains("ghp_secret"));
        let (chosen, others) = choose(remotes);
        assert_eq!(chosen.map(|remote| remote.repo), Some("fork".to_owned()));
        assert_eq!(others.len(), 1);

        let one = |name: &str| GitHubRemote {
            name: name.to_owned(),
            owner: "o".to_owned(),
            repo: "r".to_owned(),
        };
        assert_eq!(choose(vec![one("upstream")]).0, Some(one("upstream")));
        let (chosen, others) = choose(vec![one("a"), one("b")]);
        assert_eq!(
            (chosen, others.len()),
            (None, 2),
            "several and no origin: none is guessed"
        );
        assert_eq!(choose(Vec::new()).0, None);
    }
}
