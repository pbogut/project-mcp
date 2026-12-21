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
    /// Copy the name when present. Omit for a single-plan branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub revision: i64,
    /// Brief goal, progress, blockers and next action. Required for a new plan.
    pub overview: Option<String>,
    /// Markdown steps, decisions and verification notes. Omit to keep existing details.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

// Existing branch plans keep their history under this name after the upgrade.
const DEFAULT: &str = "default";

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode = WAL;")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(version <= 1, "This database needs a newer plan-mcp");
    if version == 0 {
        let legacy = tx.table_exists(None, "revisions")?;
        if legacy {
            tx.execute_batch(
                "ALTER TABLE revisions RENAME TO old_revisions;
                 ALTER TABLE worktrees RENAME TO old_worktrees;",
            )?;
        }
        // Change the column name too: a running pre-upgrade server must fail its
        // old unscoped queries rather than return or archive another plan.
        tx.execute_batch(
            "CREATE TABLE revisions (
             remote_url TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL,
             revision INTEGER NOT NULL,
             overview TEXT, details TEXT, archived_at INTEGER,
             PRIMARY KEY (remote_url, branch, name, revision),
             CHECK ((overview IS NULL) = (archived_at IS NOT NULL))
         );
         CREATE TABLE worktrees (
             remote_url TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL, root TEXT NOT NULL,
             PRIMARY KEY (remote_url, branch, name, root)
         );",
        )?;
        if legacy {
            tx.execute_batch(
                "INSERT INTO revisions
                 SELECT remote, branch, 'default', revision, overview, details, archived_at FROM old_revisions;
                 INSERT INTO worktrees SELECT remote, branch, 'default', root FROM old_worktrees;
                 DROP TABLE old_revisions;
                 DROP TABLE old_worktrees;",
            )?;
        }
        tx.pragma_update(None, "user_version", 1)?;
    }
    tx.commit()?;
    Ok(db)
}

fn latest(
    db: &Connection,
    remote: &str,
    branch: &str,
    name: Option<&str>,
    with_details: bool,
) -> Result<Plan> {
    let (revision, overview, details) = db
        .query_row(
            "SELECT revision, overview, CASE WHEN ?4 THEN details END FROM revisions
             WHERE remote_url = ?1 AND branch = ?2 AND name = ?3 ORDER BY revision DESC LIMIT 1",
            params![remote, branch, name.unwrap_or(DEFAULT), with_details],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or_default();
    Ok(Plan {
        remote: remote.into(),
        branch: branch.into(),
        name: name.map(str::to_owned),
        revision,
        overview,
        details,
    })
}

fn check_name(
    db: &Connection,
    checkout: &Checkout,
    branch: &str,
    name: Option<&str>,
) -> Result<()> {
    let Some(name) = name else {
        ensure!(
            !checkout.requires_name(branch),
            "{branch} needs a named plan. Call plan_list and choose a descriptive name for this task."
        );
        return Ok(());
    };
    ensure!(
        !name.is_empty() && name == name.trim() && !name.chars().any(char::is_control),
        "Use a nonempty plan name without control characters or surrounding whitespace"
    );
    if !checkout.requires_name(branch) {
        // A former default branch can still have open, explicitly named tasks.
        ensure!(
            name != DEFAULT
                && latest(db, &checkout.remote, branch, Some(name), false)?
                    .overview
                    .is_some(),
            "This branch uses a single plan. Omit name."
        );
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct Plans {
    pub remote: String,
    pub branch: String,
    pub requires_name: bool,
    pub plans: Vec<Plan>,
}

pub fn list(db: &Connection, checkout: &Checkout, branch: &str, details: bool) -> Result<Plans> {
    let requires_name = checkout.requires_name(branch);
    let mut query = db.prepare(
        "SELECT DISTINCT name FROM worktrees WHERE remote_url = ?1 AND branch = ?2 ORDER BY name",
    )?;
    let mut plans = Vec::new();
    for row in query.query_map([&checkout.remote, branch], |r| r.get::<_, String>(0))? {
        let name = row?;
        let name = (requires_name || name != DEFAULT).then_some(name.as_str());
        plans.push(latest(db, &checkout.remote, branch, name, details)?);
    }
    Ok(Plans {
        remote: checkout.remote.clone(),
        branch: branch.into(),
        requires_name,
        plans,
    })
}

fn parent_of(branch: &str) -> Option<&str> {
    let (parent, suffix) = branch.split_once("--")?;
    (!parent.is_empty() && !suffix.is_empty() && !suffix.contains("--")).then_some(parent)
}

#[derive(Serialize, JsonSchema)]
pub struct Parent {
    pub parent: Option<Plan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choices: Option<Plans>,
}

pub fn parent(
    db: &Connection,
    checkout: &Checkout,
    name: Option<&str>,
    details: bool,
) -> Result<Parent> {
    let Some(branch) = parent_of(&checkout.branch) else {
        return Ok(Parent {
            parent: None,
            choices: None,
        });
    };
    if checkout.requires_name(branch) && name.is_none() {
        return Ok(Parent {
            parent: None,
            choices: Some(list(db, checkout, branch, false)?),
        });
    }
    check_name(db, checkout, branch, name)?;
    Ok(Parent {
        parent: Some(latest(db, &checkout.remote, branch, name, details)?),
        choices: None,
    })
}

pub fn children(
    db: &mut Connection,
    checkout: &Checkout,
    branch: Option<&str>,
) -> Result<Vec<Plan>> {
    let tx = db.transaction()?;
    let mut children = Vec::new();
    if let Some(branch) = branch {
        ensure!(
            parent_of(branch) == Some(&checkout.branch),
            "Expected a direct child branch"
        );
        children = list(&tx, checkout, branch, true)?.plans;
    } else {
        // Only active plans have registered roots. Match branch names literally,
        // including '%' and '_' which would be wildcards in SQL LIKE.
        let mut query = tx.prepare(
            "SELECT DISTINCT branch FROM worktrees WHERE remote_url = ?1 ORDER BY branch",
        )?;
        let branches = query.query_map([&checkout.remote], |r| r.get::<_, String>(0))?;
        for branch in branches {
            let branch = branch?;
            if parent_of(&branch) == Some(&checkout.branch) {
                children.extend(list(&tx, checkout, &branch, false)?.plans);
            }
        }
    }
    Ok(children)
}

pub fn read(
    db: &mut Connection,
    checkout: &Checkout,
    name: Option<&str>,
    details: bool,
) -> Result<Plan> {
    check_name(db, checkout, &checkout.branch, name)?;
    let tx = db.transaction()?;
    let known: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3 AND root=?4)",
        params![checkout.remote, checkout.branch, name.unwrap_or(DEFAULT), checkout.root],
        |r| r.get(0),
    )?;
    if known {
        return latest(&tx, &checkout.remote, &checkout.branch, name, details);
    }
    drop(tx);

    // Only the first read in a new checkout needs to register the folder.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = latest(&tx, &checkout.remote, &checkout.branch, name, details)?;
    if plan.overview.is_some() {
        remember_root(&tx, checkout, name)?;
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
    let name = changes.name.as_deref();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_name(&tx, checkout, &checkout.branch, name)?;
    let mut plan = latest(&tx, &checkout.remote, &checkout.branch, name, true)?;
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
        "INSERT INTO revisions (remote_url, branch, name, revision, overview, details) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![plan.remote, plan.branch, name.unwrap_or(DEFAULT), plan.revision, plan.overview, plan.details],
    )?;
    remember_root(&tx, checkout, name)?;
    tx.commit()?;
    plan.details = None;
    Ok(plan)
}

fn remember_root(db: &Connection, checkout: &Checkout, name: Option<&str>) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO worktrees (remote_url, branch, name, root) VALUES (?1, ?2, ?3, ?4)",
        params![
            checkout.remote,
            checkout.branch,
            name.unwrap_or(DEFAULT),
            checkout.root
        ],
    )?;
    Ok(())
}

pub fn archive_missing(db: &mut Connection, dry_run: bool) -> Result<()> {
    let keys = db
        .prepare("SELECT DISTINCT remote_url, branch, name FROM worktrees")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut skipped = false;
    'plans: for (remote, branch, name) in keys {
        let key = [&remote, &branch, &name];
        // A deferred transaction leaves writers free during filesystem checks. SQLite
        // refuses the archive if another process changed the snapshot in the meantime.
        let tx = db.transaction()?;
        let roots = tx
            .prepare("SELECT root FROM worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3")?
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
        let label = if name == DEFAULT {
            branch.clone()
        } else {
            format!("{branch} {name}")
        };
        if dry_run {
            println!("Would archive {remote} {label}");
            continue;
        }
        // An empty revision hides the old contents and invalidates outstanding edits.
        tx.execute(
            "INSERT INTO revisions (remote_url, branch, name, revision, archived_at)
             SELECT remote_url, branch, name, revision + 1, unixepoch() FROM revisions
             WHERE remote_url=?1 AND branch=?2 AND name=?3 ORDER BY revision DESC LIMIT 1",
            key,
        )?;
        tx.execute(
            "DELETE FROM worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3",
            key,
        )?;
        tx.commit()?;
        println!("Archived {remote} {label}");
    }
    ensure!(!skipped, "Some folders could not be checked");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_preserves_history_and_all_known_roots() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("plans.db");
        let legacy = Connection::open(&path)?;
        legacy.execute_batch(
            "CREATE TABLE revisions (remote, branch, revision, overview, details, archived_at,
                PRIMARY KEY (remote, branch, revision));
             CREATE TABLE worktrees (remote, branch, root, PRIMARY KEY (remote, branch, root));
             INSERT INTO revisions VALUES
                ('repo', 'master', 1, 'draft', 'why', NULL),
                ('repo', 'master', 2, 'ready', 'checks', NULL),
                ('repo', 'feature', 1, 'old', NULL, NULL),
                ('repo', 'feature', 2, NULL, NULL, 123);
             INSERT INTO worktrees VALUES ('repo', 'master', '/first'), ('repo', 'master', '/second');",
        )?;
        drop(open(&path)?);
        let db = open(&path)?;
        // Old processes can't silently read mixed revisions or remove all plans' folders.
        assert!(
            legacy
                .query_row(
                    "SELECT overview FROM revisions WHERE remote=?1 AND branch=?2",
                    ["repo", "master"],
                    |r| r.get::<_, String>(0)
                )
                .is_err()
        );
        assert!(
            legacy
                .execute(
                    "DELETE FROM worktrees WHERE remote=?1 AND branch=?2",
                    ["repo", "master"]
                )
                .is_err()
        );
        let plan = latest(&db, "repo", "master", Some(DEFAULT), true)?;
        assert_eq!(plan.revision, 2);
        assert_eq!(plan.details.as_deref(), Some("checks"));
        let archived = latest(&db, "repo", "feature", None, true)?;
        assert_eq!(archived.revision, 2);
        assert!(archived.overview.is_none());
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM revisions", [], |r| r.get::<_, i64>(0))?,
            4
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM worktrees WHERE name='default'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        Ok(())
    }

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
            default_branch: None,
        };
        let mut first = read(&mut a, &checkout, None, false)?;
        first.overview = Some("Draft".into());
        first.details = Some("Why".into());
        let mut stale = update(&mut a, &checkout, first)?;
        let mut next = read(&mut b, &checkout, None, false)?;
        next.overview = Some("Ready".into());
        update(&mut b, &checkout, next)?;
        stale.overview = Some("Old".into());
        assert!(update(&mut a, &checkout, stale).is_err());
        let current = read(&mut a, &checkout, None, true)?;
        assert_eq!(current.overview.as_deref(), Some("Ready"));
        assert_eq!(current.details.as_deref(), Some("Why"));
        assert_eq!(current.revision, 2);
        Ok(())
    }
}
