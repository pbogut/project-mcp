use std::process::Command;

use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema)]
pub struct LocalGit {
    pub child_tip: String,
    pub parent_tip: String,
    /// True if the local parent contains this commit. Excludes uncommitted changes.
    pub tip_in_parent: bool,
}

pub struct Checkout {
    pub remote: String,
    pub branch: String,
    pub root: String,
    pub default_branch: Option<String>,
}

// Personal settings need only the repository identity, even with a detached HEAD.
pub fn origin() -> Result<String> {
    let remote = git(
        &["remote", "get-url", "origin"],
        "Configure a Git remote named origin",
    )?;
    ensure!(
        safe_remote(&remote),
        "Use an origin URL without embedded credentials or query parameters"
    );
    Ok(remote)
}

impl Checkout {
    pub fn requires_name(&self, branch: &str) -> bool {
        matches!(branch, "main" | "master") || self.default_branch.as_deref() == Some(branch)
    }

    pub fn current() -> Result<Self> {
        let root = git(
            &["rev-parse", "--show-toplevel"],
            "Run inside a Git worktree",
        )?;
        let head = git(
            &["symbolic-ref", "--quiet", "HEAD"],
            "Check out a named branch",
        )?;
        let branch = head
            .strip_prefix("refs/heads/")
            .context("Expected a local branch")?;
        let remote = origin()?;
        // Use the local symbolic ref. Some bare clones don't have one.
        let default_branch = git(
            &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
            "No recorded default branch",
        )
        .ok()
        .and_then(|head| head.strip_prefix("refs/remotes/origin/").map(str::to_owned));
        Ok(Self {
            remote,
            branch: branch.to_owned(),
            root,
            default_branch,
        })
    }

    pub fn compare_child(&self, child: &str) -> Option<LocalGit> {
        let tips = git(
            &[
                "show-ref",
                "--verify",
                "--hash",
                &format!("refs/heads/{child}"),
                &format!("refs/heads/{}", self.branch),
            ],
            "Missing local branch",
        )
        .ok()?;
        let (child_tip, parent_tip) = tips.split_once('\n')?;
        let status = Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["merge-base", "--is-ancestor", child_tip, parent_tip])
            .output()
            .ok()?
            .status;
        let tip_in_parent = match status.code()? {
            0 => true,
            // A shallow boundary can hide an ancestor even if both tips exist.
            1 if git(
                &["rev-parse", "--is-shallow-repository"],
                "Unknown history depth",
            )
            .ok()?
                == "false" =>
            {
                false
            }
            _ => return None,
        };
        Some(LocalGit {
            child_tip: child_tip.into(),
            parent_tip: parent_tip.into(),
            tip_in_parent,
        })
    }
}

fn git(args: &[&str], error: &str) -> Result<String> {
    let output = Command::new("git")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(args)
        .output()
        .context("Cannot run Git")?;
    ensure!(output.status.success(), "{error}");
    let mut value = String::from_utf8(output.stdout).context("Expected UTF-8 output from Git")?;
    if value.ends_with('\n') {
        value.pop();
    }
    ensure!(!value.is_empty(), "{error}");
    Ok(value)
}

// Keep credentials out of both the database and tool results.
fn safe_remote(remote: &str) -> bool {
    if remote.contains(['\n', '\r', '?', '#']) {
        return false;
    }
    let Some((scheme, rest)) = remote.split_once("://") else {
        return true;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    match authority.rsplit_once('@') {
        Some((user, _)) => scheme.eq_ignore_ascii_case("ssh") && !user.contains([':', '@']),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_urls() {
        assert!(safe_remote("git@host:team/repo.git"));
        assert!(safe_remote("ssh://git@host:2222/team/repo.git"));
        assert!(safe_remote("https://host/team/repo.git"));
        assert!(!safe_remote("https://token@host/team/repo.git"));
        assert!(!safe_remote("ssh://user:password@host/repo"));
        assert!(!safe_remote("https://host/repo?token=abc"));
    }
}
