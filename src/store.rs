use std::{io::ErrorKind, path::Path, time::Duration};

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::checkout::Checkout;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// Copy remote, branch and revision from plan_read. They must match this checkout.
    pub remote: String,
    pub branch: String,
    pub revision: i64,
    /// Brief goal, progress, blockers and next action. Required for a new plan.
    pub overview: Option<String>,
    /// Markdown steps, decisions and verification notes. Omit to keep existing details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

pub fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS revisions (
             remote TEXT NOT NULL, branch TEXT NOT NULL, revision INTEGER NOT NULL,
             overview TEXT, details TEXT, archived_at INTEGER,
             PRIMARY KEY (remote, branch, revision),
             CHECK ((overview IS NULL) = (archived_at IS NOT NULL))
         );
         CREATE TABLE IF NOT EXISTS worktrees (
             remote TEXT NOT NULL, branch TEXT NOT NULL, root TEXT NOT NULL,
             PRIMARY KEY (remote, branch, root)
         );",
    )?;
    Ok(db)
}

fn latest(db: &Connection, remote: &str, branch: &str, with_details: bool) -> Result<Plan> {
    let (revision, overview, details) = db
        .query_row(
            "SELECT revision, overview, CASE WHEN ?3 THEN details END FROM revisions
             WHERE remote = ?1 AND branch = ?2 ORDER BY revision DESC LIMIT 1",
            params![remote, branch, with_details],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or_default();
    Ok(Plan {
        remote: remote.into(),
        branch: branch.into(),
        revision,
        overview,
        details,
    })
}

fn parent_of(branch: &str) -> Option<&str> {
    let (parent, suffix) = branch.split_once("--")?;
    (!parent.is_empty() && !suffix.is_empty() && !suffix.contains("--")).then_some(parent)
}

#[derive(Serialize, JsonSchema)]
pub struct Parent {
    pub parent: Option<Plan>,
}

pub fn parent(db: &Connection, checkout: &Checkout, details: bool) -> Result<Parent> {
    let parent = parent_of(&checkout.branch)
        .map(|branch| latest(db, &checkout.remote, branch, details))
        .transpose()?;
    Ok(Parent { parent })
}

#[derive(Serialize, JsonSchema)]
pub struct Children {
    pub children: Vec<Plan>,
}

pub fn children(
    db: &mut Connection,
    checkout: &Checkout,
    branch: Option<&str>,
) -> Result<Children> {
    let tx = db.transaction()?;
    let mut children = Vec::new();
    if let Some(branch) = branch {
        ensure!(
            parent_of(branch) == Some(&checkout.branch),
            "Expected a direct child branch"
        );
        let plan = latest(&tx, &checkout.remote, branch, true)?;
        if plan.overview.is_some() {
            children.push(plan);
        }
    } else {
        // Only active plans have registered roots. Match branch names literally,
        // including '%' and '_' which would be wildcards in SQL LIKE.
        let mut query =
            tx.prepare("SELECT DISTINCT branch FROM worktrees WHERE remote = ?1 ORDER BY branch")?;
        let branches = query.query_map([&checkout.remote], |r| r.get::<_, String>(0))?;
        for branch in branches {
            let branch = branch?;
            if parent_of(&branch) == Some(&checkout.branch) {
                children.push(latest(&tx, &checkout.remote, &branch, false)?);
            }
        }
    }
    Ok(Children { children })
}

pub fn read(db: &mut Connection, checkout: &Checkout, details: bool) -> Result<Plan> {
    let tx = db.transaction()?;
    let known: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM worktrees WHERE remote=?1 AND branch=?2 AND root=?3)",
        [&checkout.remote, &checkout.branch, &checkout.root],
        |r| r.get(0),
    )?;
    if known {
        return latest(&tx, &checkout.remote, &checkout.branch, details);
    }
    drop(tx);

    // Only the first read in a new checkout needs to register the folder.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = latest(&tx, &checkout.remote, &checkout.branch, details)?;
    if plan.overview.is_some() {
        remember_root(&tx, checkout)?;
    }
    tx.commit()?;
    Ok(plan)
}

pub fn update(db: &mut Connection, checkout: &Checkout, changes: Plan) -> Result<Plan> {
    ensure!(
        changes.remote == checkout.remote && changes.branch == checkout.branch,
        "Checkout changed. Call plan_read in the current worktree."
    );
    ensure!(
        changes.overview.is_some() || changes.details.is_some(),
        "Provide overview or details"
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut plan = latest(&tx, &checkout.remote, &checkout.branch, true)?;
    ensure!(
        plan.revision == changes.revision,
        "Revision conflict. Call plan_read and reconcile changes before retrying."
    );
    plan.overview = changes.overview.or(plan.overview);
    ensure!(
        plan.overview
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= 2000),
        "Provide a nonempty overview of at most 2000 characters"
    );
    plan.details = changes.details.or(plan.details);
    plan.revision += 1;
    tx.execute(
        "INSERT INTO revisions (remote, branch, revision, overview, details) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![plan.remote, plan.branch, plan.revision, plan.overview, plan.details],
    )?;
    remember_root(&tx, checkout)?;
    tx.commit()?;
    plan.details = None;
    Ok(plan)
}

fn remember_root(db: &Connection, checkout: &Checkout) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO worktrees (remote, branch, root) VALUES (?1, ?2, ?3)",
        [&checkout.remote, &checkout.branch, &checkout.root],
    )?;
    Ok(())
}

pub fn archive_missing(db: &mut Connection, dry_run: bool) -> Result<()> {
    let keys = db
        .prepare("SELECT DISTINCT remote, branch FROM worktrees")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut skipped = false;
    'plans: for (remote, branch) in keys {
        let key = [&remote, &branch];
        // A deferred transaction leaves writers free during filesystem checks. SQLite
        // refuses the archive if another process changed the snapshot in the meantime.
        let tx = db.transaction()?;
        let roots = tx
            .prepare("SELECT root FROM worktrees WHERE remote=?1 AND branch=?2")?
            .query_map(key, |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if roots.is_empty() {
            continue;
        }
        for root in roots {
            match std::fs::metadata(&root) {
                Ok(meta) if meta.is_dir() => continue 'plans,
                Ok(_) => (),
                Err(error) if error.kind() == ErrorKind::NotFound => (),
                Err(error) => {
                    eprintln!("Skipping {branch}: cannot check {root}: {error}");
                    skipped = true;
                    continue 'plans;
                }
            }
        }
        if dry_run {
            println!("Would archive {remote} {branch}");
            continue;
        }
        // An empty revision hides the old contents and invalidates outstanding edits.
        tx.execute(
            "INSERT INTO revisions (remote, branch, revision, archived_at)
             SELECT remote, branch, revision + 1, unixepoch() FROM revisions
             WHERE remote=?1 AND branch=?2 ORDER BY revision DESC LIMIT 1",
            key,
        )?;
        tx.execute("DELETE FROM worktrees WHERE remote=?1 AND branch=?2", key)?;
        tx.commit()?;
        println!("Archived {remote} {branch}");
    }
    ensure!(!skipped, "Some folders could not be checked");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_connections_preserve_notes_and_reject_stale_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("plans.db");
        let mut a = open(&path)?;
        let mut b = open(&path)?;
        let checkout = Checkout {
            remote: "origin-url".into(),
            branch: "feature".into(),
            root: "/repo".into(),
        };
        let mut first = read(&mut a, &checkout, false)?;
        first.overview = Some("Draft".into());
        first.details = Some("Why".into());
        let mut stale = update(&mut a, &checkout, first)?;
        let mut next = read(&mut b, &checkout, false)?;
        next.overview = Some("Ready".into());
        update(&mut b, &checkout, next)?;
        stale.overview = Some("Old".into());
        assert!(update(&mut a, &checkout, stale).is_err());
        let current = read(&mut a, &checkout, true)?;
        assert_eq!(current.overview.as_deref(), Some("Ready"));
        assert_eq!(current.details.as_deref(), Some("Why"));
        assert_eq!(current.revision, 2);
        Ok(())
    }
}
