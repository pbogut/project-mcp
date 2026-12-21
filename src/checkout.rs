use std::process::Command;

use anyhow::{Context, Result, ensure};

pub struct Checkout {
    pub remote: String,
    pub branch: String,
    pub root: String,
}

impl Checkout {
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
        let remote = git(
            &["remote", "get-url", "origin"],
            "Configure a Git remote named origin",
        )?;
        ensure!(
            safe_remote(&remote),
            "Use an origin URL without embedded credentials or query parameters"
        );
        Ok(Self {
            remote,
            branch: branch.to_owned(),
            root,
        })
    }
}

fn git(args: &[&str], error: &str) -> Result<String> {
    let output = Command::new("git")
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
