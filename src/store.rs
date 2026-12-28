use std::{collections::BTreeMap, io::ErrorKind, path::Path, time::Duration};

use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::checkout::Checkout;

pub mod config;
pub mod documents;

fn check_key(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty()
            && key == key.trim()
            && key.chars().count() <= 128
            && !key.chars().any(char::is_control),
        "Use a nonempty key of at most 128 characters without control characters or surrounding whitespace."
    );
    Ok(())
}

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

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    /// Copy the current remote, branch, name if present and revision from plan_read.
    pub remote: String,
    pub branch: String,
    pub name: Option<String>,
    pub revision: i64,
    /// If this task has documents, map each key to its revision from document_list.
    #[serde(default)]
    pub documents: BTreeMap<String, i64>,
}

// Existing branch plans keep their history under this name after the upgrade.
const DEFAULT: &str = "default";

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode = WAL;")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(version <= 4, "This database needs a newer project-mcp");
    if version == 0 {
        tx.execute_batch(
            "CREATE TABLE plan_revisions (
             remote_url TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL,
             revision INTEGER NOT NULL,
             overview TEXT, details TEXT, archived_at INTEGER,
             PRIMARY KEY (remote_url, branch, name, revision),
             CHECK ((overview IS NULL) = (archived_at IS NOT NULL))
         );
         CREATE TABLE plan_worktrees (
             remote_url TEXT NOT NULL, branch TEXT NOT NULL, name TEXT NOT NULL, root TEXT NOT NULL,
             PRIMARY KEY (remote_url, branch, name, root)
         );",
        )?;
        if tx.table_exists(None, "revisions")? {
            tx.execute_batch(
                "INSERT INTO plan_revisions
                 SELECT remote, branch, 'default', revision, overview, details, archived_at FROM revisions;
                 INSERT INTO plan_worktrees SELECT remote, branch, 'default', root FROM worktrees;
                 DROP TABLE revisions;
                 DROP TABLE worktrees;",
            )?;
        }
    } else if version == 1 {
        tx.execute_batch(
            "ALTER TABLE revisions RENAME TO plan_revisions;
             ALTER TABLE worktrees RENAME TO plan_worktrees;",
        )?;
    }
    if version < 2 {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS selections (
                 remote_url TEXT NOT NULL, branch TEXT NOT NULL, session TEXT NOT NULL, name TEXT NOT NULL,
                 PRIMARY KEY (remote_url, branch, session)
             );",
        )?;
        tx.execute_batch(include_str!("legacy.sql"))?;
    }
    if version < 3 {
        tx.execute_batch(include_str!("documents.sql"))?;
    }
    if version < 4 {
        tx.execute_batch(
            "CREATE TABLE project_config (
                remote_url TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL,
                PRIMARY KEY (remote_url, key)
            );",
        )?;
        tx.pragma_update(None, "user_version", 4)?;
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
            "SELECT revision, overview, CASE WHEN ?4 THEN details END FROM plan_revisions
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

fn active(db: &Connection, remote: &str, branch: &str, name: Option<&str>) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM plan_worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3)",
        [remote, branch, name.unwrap_or(DEFAULT)],
        |r| r.get(0),
    )?)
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
            "{branch} needs a named plan. Use plan_list, then plan_select with a matching or new descriptive name. Without session metadata, pass name on every call."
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
            name == DEFAULT || active(db, &checkout.remote, branch, Some(name))?,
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
        "SELECT DISTINCT name FROM plan_worktrees WHERE remote_url = ?1 AND branch = ?2 ORDER BY name",
    )?;
    let mut plans = Vec::new();
    for row in query.query_map([&checkout.remote, branch], |r| r.get::<_, String>(0))? {
        let name = row?;
        plans.push(latest(db, &checkout.remote, branch, Some(&name), details)?);
    }
    if !requires_name
        && let [only] = plans.as_mut_slice()
        && only.name.as_deref() == Some(DEFAULT)
    {
        only.name = None;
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
    if name.is_none() {
        let choices = list(db, checkout, branch, false)?;
        if choices.requires_name || choices.plans.iter().any(|plan| plan.name.is_some()) {
            return Ok(Parent {
                parent: None,
                choices: Some(choices),
            });
        }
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
        // Only active tasks have registered roots. Match branch names literally,
        // including '%' and '_' which would be wildcards in SQL LIKE.
        let mut query = tx.prepare(
            "SELECT DISTINCT branch FROM plan_worktrees WHERE remote_url = ?1 ORDER BY branch",
        )?;
        let branches = query.query_map([&checkout.remote], |r| r.get::<_, String>(0))?;
        for branch in branches {
            let branch = branch?;
            if parent_of(&branch) == Some(&checkout.branch) {
                children.extend(list(&tx, checkout, &branch, false)?.plans);
            }
        }
    }
    children.retain(|plan| plan.overview.is_some());
    Ok(children)
}

fn selected(db: &Connection, checkout: &Checkout, session: Option<&str>) -> Result<Option<String>> {
    let Some(session) = session else {
        return Ok(None);
    };
    // Ignore unsaved drafts if this branch stopped being the default.
    Ok(db
        .query_row(
            "SELECT name FROM selections WHERE remote_url=?1 AND branch=?2 AND session=?3
             AND (?4 OR name IN (SELECT name FROM plan_worktrees WHERE remote_url=?1 AND branch=?2))",
            params![
                checkout.remote,
                checkout.branch,
                session,
                checkout.requires_name(&checkout.branch)
            ],
            |r| r.get(0),
        )
        .optional()?)
}

fn remember_selection(
    db: &Connection,
    checkout: &Checkout,
    session: &str,
    name: &str,
) -> Result<()> {
    db.execute(
        "INSERT INTO selections (remote_url, branch, session, name) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (remote_url, branch, session) DO UPDATE SET name=excluded.name",
        params![checkout.remote, checkout.branch, session, name],
    )?;
    Ok(())
}

pub fn select(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: &str,
) -> Result<Plan> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_name(&tx, checkout, &checkout.branch, Some(name))?;
    let plan = latest(&tx, &checkout.remote, &checkout.branch, Some(name), false)?;
    if let Some(session) = session {
        remember_selection(&tx, checkout, session, name)?;
    }
    if active(&tx, &checkout.remote, &checkout.branch, Some(name))? {
        remember_root(&tx, checkout, Some(name))?;
    }
    tx.commit()?;
    Ok(plan)
}

pub fn read(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
    details: bool,
) -> Result<Plan> {
    Ok(snapshot(db, checkout, session, name, details, false)?.plan)
}

#[derive(Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    plan: Plan,
    #[serde(skip_serializing_if = "Option::is_none")]
    documents: Option<Vec<documents::Summary>>,
}

// Resolve the session once so compaction never joins different tasks' notes.
pub fn snapshot(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
    details: bool,
    documents: bool,
) -> Result<Snapshot> {
    with_task(db, checkout, session, name, |db, name| {
        Ok(Snapshot {
            plan: latest(db, &checkout.remote, &checkout.branch, name, details)?,
            documents: documents
                .then(|| documents::summaries(db, checkout, name))
                .transpose()?,
        })
    })
}

fn task_name(
    db: &Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
) -> Result<Option<String>> {
    let name = match name {
        Some(name) => Some(name.to_owned()),
        None => selected(db, checkout, session)?
            .filter(|s| s != DEFAULT || checkout.requires_name(&checkout.branch)),
    };
    check_name(db, checkout, &checkout.branch, name.as_deref())?;
    Ok(name)
}

fn with_task<T>(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
    read: impl FnOnce(&Connection, Option<&str>) -> Result<T>,
) -> Result<T> {
    let tx = db.transaction()?;
    let name = task_name(&tx, checkout, session, name)?;
    let name = name.as_deref();
    let known: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM plan_worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3 AND root=?4)",
        params![checkout.remote, checkout.branch, name.unwrap_or(DEFAULT), checkout.root],
        |r| r.get(0),
    )?;
    if known {
        return read(&tx, name);
    }
    drop(tx);

    // Only the first read in a new checkout needs to register the folder.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = read(&tx, name)?;
    if active(&tx, &checkout.remote, &checkout.branch, name)? {
        remember_root(&tx, checkout, name)?;
    }
    tx.commit()?;
    Ok(result)
}

fn check_write(
    db: &Connection,
    checkout: &Checkout,
    session: Option<&str>,
    remote: &str,
    branch: &str,
    name: Option<&str>,
) -> Result<()> {
    ensure!(
        remote == checkout.remote && branch == checkout.branch,
        "Checkout changed. Reread the task in the current worktree."
    );
    check_name(db, checkout, branch, name)?;
    if let Some(current) = selected(db, checkout, session)? {
        ensure!(
            name.unwrap_or(DEFAULT) == current,
            "This session selected a different task. Switch with plan_select."
        );
    }
    Ok(())
}

fn load_for_write(
    db: &Connection,
    checkout: &Checkout,
    session: Option<&str>,
    remote: &str,
    branch: &str,
    name: Option<&str>,
    revision: i64,
) -> Result<Plan> {
    check_write(db, checkout, session, remote, branch, name)?;
    let plan = latest(db, remote, branch, name, true)?;
    ensure!(
        plan.revision == revision,
        "Revision conflict. Call plan_read and reconcile changes before retrying."
    );
    Ok(plan)
}

fn check_overview(overview: Option<&str>) -> Result<()> {
    ensure!(
        overview.is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= 2000),
        "Provide a nonempty overview of at most 2000 characters"
    );
    Ok(())
}

pub fn update(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    changes: Plan,
) -> Result<Plan> {
    ensure!(
        changes.overview.is_some() || changes.details.is_some(),
        "Provide overview or details"
    );
    let name = changes.name.as_deref();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut plan = load_for_write(
        &tx,
        checkout,
        session,
        &changes.remote,
        &changes.branch,
        name,
        changes.revision,
    )?;
    plan.overview = changes.overview.or(plan.overview);
    check_overview(plan.overview.as_deref())?;
    plan.details = changes.details.or(plan.details);
    plan.revision += 1;
    tx.execute(
        "INSERT INTO plan_revisions (remote_url, branch, name, revision, overview, details) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![plan.remote, plan.branch, name.unwrap_or(DEFAULT), plan.revision, plan.overview, plan.details],
    )?;
    remember_task(&tx, checkout, session, name)?;
    tx.commit()?;
    plan.details = None;
    Ok(plan)
}

fn remember_task(
    db: &Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
) -> Result<()> {
    remember_root(db, checkout, name)?;
    if let (Some(session), Some(name)) = (session, name) {
        remember_selection(db, checkout, session, name)?;
    }
    Ok(())
}

fn remember_root(db: &Connection, checkout: &Checkout, name: Option<&str>) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO plan_worktrees (remote_url, branch, name, root) VALUES (?1, ?2, ?3, ?4)",
        params![
            checkout.remote,
            checkout.branch,
            name.unwrap_or(DEFAULT),
            checkout.root
        ],
    )?;
    Ok(())
}

pub fn archive(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    target: Archive,
) -> Result<Plan> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let name = target.name.as_deref();
    let plan = load_for_write(
        &tx,
        checkout,
        session,
        &target.remote,
        &target.branch,
        name,
        target.revision,
    )?;
    ensure!(
        active(&tx, &plan.remote, &plan.branch, name)?,
        "There is no active task to archive"
    );
    let documents = documents::summaries(&tx, checkout, name)?;
    ensure!(
        target.documents.len() == documents.len()
            && documents
                .iter()
                .all(|d| target.documents.get(&d.key) == Some(&d.revision)),
        "Document conflict. Call document_list and include each key and revision in documents."
    );
    archive_active(&tx, [&plan.remote, &plan.branch, name.unwrap_or(DEFAULT)])?;
    let archived = latest(&tx, &plan.remote, &plan.branch, name, false)?;
    tx.commit()?;
    Ok(archived)
}

fn archive_active(db: &Connection, key: [&str; 3]) -> Result<()> {
    // An empty revision hides the old contents and invalidates outstanding edits.
    db.execute(
        "INSERT INTO plan_revisions (remote_url, branch, name, revision, archived_at)
         SELECT ?1, ?2, ?3, coalesce(max(revision), 0) + 1, unixepoch() FROM plan_revisions
         WHERE remote_url=?1 AND branch=?2 AND name=?3",
        key,
    )?;
    db.execute(
        "DELETE FROM plan_worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3",
        key,
    )?;
    db.execute(
        "DELETE FROM selections WHERE remote_url=?1 AND branch=?2 AND name=?3",
        key,
    )?;
    Ok(())
}

pub fn archive_missing(db: &mut Connection, dry_run: bool) -> Result<()> {
    let keys = db
        .prepare("SELECT DISTINCT remote_url, branch, name FROM plan_worktrees")?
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
        let key = [remote.as_str(), branch.as_str(), name.as_str()];
        // A deferred transaction leaves writers free during filesystem checks. SQLite
        // refuses the archive if another process changed the snapshot in the meantime.
        let tx = db.transaction()?;
        let roots = tx
            .prepare(
                "SELECT root FROM plan_worktrees WHERE remote_url=?1 AND branch=?2 AND name=?3",
            )?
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
        archive_active(&tx, key)?;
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
        let plan = latest(&db, "repo", "master", Some(DEFAULT), true)?;
        assert_eq!(plan.revision, 2);
        assert_eq!(plan.details.as_deref(), Some("checks"));
        let archived = latest(&db, "repo", "feature", None, true)?;
        assert_eq!(archived.revision, 2);
        assert!(archived.overview.is_none());
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM plan_revisions", [], |r| r
                .get::<_, i64>(0))?,
            4
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM plan_worktrees WHERE name='default'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        // A running 0.1.0 server can operate only on the migrated branch plan.
        db.execute_batch(
            "INSERT INTO plan_revisions VALUES ('repo','master','editor',7,'editor',NULL,NULL);
             INSERT INTO plan_worktrees VALUES ('repo','master','editor','/first');
             INSERT INTO selections VALUES ('repo','master','a','default'), ('repo','master','b','editor');",
        )?;
        assert_eq!(
            legacy.query_row(
                "SELECT overview FROM revisions WHERE remote=?1 AND branch=?2 ORDER BY revision DESC LIMIT 1",
                ["repo", "master"], |r| r.get::<_, String>(0)
            )?, "ready"
        );
        legacy.execute_batch(
            "INSERT INTO revisions (remote, branch, revision, overview) VALUES ('repo','master',3,'done');
             INSERT OR IGNORE INTO worktrees VALUES ('repo','master','/third');",
        )?;
        assert_eq!(
            latest(&db, "repo", "master", Some(DEFAULT), false)?.revision,
            3
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM plan_worktrees WHERE name='default'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            3
        );
        legacy.execute_batch(
            "INSERT INTO revisions (remote, branch, revision, archived_at)
             SELECT remote, branch, revision+1, unixepoch() FROM revisions
             WHERE remote='repo' AND branch='master' ORDER BY revision DESC LIMIT 1;
             DELETE FROM worktrees WHERE remote='repo' AND branch='master';",
        )?;
        let archived = latest(&db, "repo", "master", Some(DEFAULT), false)?;
        assert_eq!(archived.revision, 4);
        assert!(archived.overview.is_none());
        assert_eq!(
            latest(&db, "repo", "master", Some("editor"), false)?.revision,
            7
        );
        for table in ["plan_worktrees", "selections"] {
            assert_eq!(
                db.query_row(
                    &format!("SELECT group_concat(name) FROM {table}"),
                    [],
                    |r| r.get::<_, String>(0)
                )?,
                "editor"
            );
        }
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
        let mut first = read(&mut a, &checkout, None, None, false)?;
        first.overview = Some("Draft".into());
        first.details = Some("Why".into());
        let mut stale = update(&mut a, &checkout, None, first)?;
        let mut next = read(&mut b, &checkout, None, None, false)?;
        next.overview = Some("Ready".into());
        update(&mut b, &checkout, None, next)?;
        stale.overview = Some("Old".into());
        assert!(update(&mut a, &checkout, None, stale).is_err());
        let current = read(&mut a, &checkout, None, None, true)?;
        assert_eq!(current.overview.as_deref(), Some("Ready"));
        assert_eq!(current.details.as_deref(), Some("Why"));
        assert_eq!(current.revision, 2);
        Ok(())
    }
}
