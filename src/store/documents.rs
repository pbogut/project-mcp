use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Checkout, DEFAULT};

pub const DECISIONS: &str = "decisions";

// A viewer must distinguish a recreated task from a new edit to the old one.
// The CLI sees this marker. MCP clients use the document revision instead.
#[derive(Serialize)]
pub struct View<T> {
    pub archive_revision: i64,
    #[serde(flatten)]
    pub data: T,
}

#[derive(Serialize, JsonSchema)]
pub struct Summary {
    pub key: String,
    pub revision: i64,
    pub overview: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Index {
    pub remote: String,
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub documents: Vec<Summary>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Read {
    /// Document key within this task, e.g. implementation-report.
    pub key: String,
    /// Inspect a named task without changing the session selection.
    pub name: Option<String>,
    /// Read this exact saved revision. Omit for the latest.
    pub revision: Option<i64>,
    /// Include the full Markdown.
    #[serde(default)]
    pub details: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Document {
    pub remote: String,
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub key: String,
    pub revision: i64,
    pub overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

fn check_key(key: &str) -> Result<()> {
    ensure!(key != "plan", "The document key plan is reserved.");
    ensure!(
        key != DECISIONS,
        "Decisions are append-only. Use decisions_read or decisions_append."
    );
    super::check_key(key)
}

fn last_archive(db: &Connection, checkout: &Checkout, name: Option<&str>) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce(max(revision), 0) FROM document_revisions
         WHERE remote_url=?1 AND branch=?2 AND name=?3 AND key=''",
        [&checkout.remote, &checkout.branch, name.unwrap_or(DEFAULT)],
        |r| r.get(0),
    )?)
}

fn lookup(
    db: &Connection,
    checkout: &Checkout,
    name: Option<&str>,
    key: &str,
    requested: Option<i64>,
    details: bool,
) -> Result<View<Document>> {
    let archived = last_archive(db, checkout, name)?;
    let row = db
        .query_row(
            "SELECT revision, overview, CASE WHEN ?6 THEN details END FROM document_revisions
             WHERE remote_url=?1 AND branch=?2 AND name=?3 AND key=?4
               AND revision > ?7 AND (?5 IS NULL OR revision=?5)
             ORDER BY revision DESC LIMIT 1",
            params![
                checkout.remote,
                checkout.branch,
                name.unwrap_or(DEFAULT),
                key,
                requested,
                details,
                archived
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    ensure!(
        requested.is_none() || row.is_some(),
        "No such document revision in this task"
    );
    let (revision, overview, details) = row.unwrap_or((archived, None, None));
    Ok(View {
        archive_revision: archived,
        data: Document {
            remote: checkout.remote.clone(),
            branch: checkout.branch.clone(),
            name: name.map(str::to_owned),
            key: key.to_owned(),
            revision,
            overview,
            details,
        },
    })
}

pub fn read(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: Read,
) -> Result<View<Document>> {
    check_key(&input.key)?;
    super::with_task(db, checkout, session, input.name.as_deref(), |db, name| {
        lookup(
            db,
            checkout,
            name,
            &input.key,
            input.revision,
            input.details,
        )
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadDecisions {
    /// Inspect a named task without changing the session selection.
    pub name: Option<String>,
    /// Read this exact saved revision. Omit for the latest.
    pub revision: Option<i64>,
    /// Include the full Markdown by default. Pass false for metadata only.
    pub details: Option<bool>,
}

pub fn read_decisions(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: ReadDecisions,
) -> Result<View<Document>> {
    super::with_task(db, checkout, session, input.name.as_deref(), |db, name| {
        lookup(
            db,
            checkout,
            name,
            DECISIONS,
            input.revision,
            input.details.unwrap_or(true),
        )
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub remote: String,
    pub branch: String,
    pub name: Option<String>,
    pub key: String,
    /// Copy the current document revision even when overview is null.
    pub revision: i64,
    /// Nonempty summary, up to 2,000 characters.
    pub overview: String,
    /// Complete replacement Markdown.
    pub details: String,
}

pub fn update(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: Update,
) -> Result<Document> {
    check_key(&input.key)?;
    super::check_overview(Some(&input.overview))?;
    let name = input.name.as_deref();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    super::check_write(&tx, checkout, session, &input.remote, &input.branch, name)?;
    let mut doc = lookup(&tx, checkout, name, &input.key, None, false)?.data;
    ensure!(
        input.revision == doc.revision,
        "Revision conflict. Call document_read and reconcile changes before retrying."
    );
    doc.overview = Some(input.overview);
    save(tx, checkout, session, doc, input.details)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Append {
    /// Pin the expected checkout and task when known. Defaults to the current origin.
    pub remote: Option<String>,
    /// Defaults to the current branch.
    pub branch: Option<String>,
    /// Omit all three identity fields to use the selected task. With remote or
    /// branch supplied, an omitted name identifies the unnamed task.
    pub name: Option<String>,
    pub key: String,
    /// Any known revision of this document in the current task. Required after archival.
    #[serde(default)]
    pub revision: i64,
    /// Required for creation only. Existing overviews are preserved.
    pub overview: Option<String>,
    /// New Markdown only. The server separates entries with a blank line.
    pub details: String,
}

pub fn append(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: Append,
) -> Result<Document> {
    check_key(&input.key)?;
    append_entry(db, checkout, session, input)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppendDecisions {
    /// Optional expected origin.
    pub remote: Option<String>,
    /// Optional expected branch.
    pub branch: Option<String>,
    /// Omit all three identity fields to use the selected task. With remote or
    /// branch supplied, an omitted name identifies the unnamed task.
    pub name: Option<String>,
    /// Any decisions revision in the current task. Required after archival.
    #[serde(default)]
    pub revision: i64,
    /// New Markdown only. The server separates entries with a blank line.
    pub details: String,
}

pub fn append_decisions(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: AppendDecisions,
) -> Result<Document> {
    let entry = Append {
        remote: input.remote,
        branch: input.branch,
        name: input.name,
        key: DECISIONS.into(),
        revision: input.revision,
        overview: Some("Task decisions".into()),
        details: input.details,
    };
    append_entry(db, checkout, session, entry)
}

fn append_entry(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    input: Append,
) -> Result<Document> {
    ensure!(
        !input.details.trim().is_empty(),
        "Provide Markdown to append."
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let name = if input.remote.is_none() && input.branch.is_none() && input.name.is_none() {
        super::task_name(&tx, checkout, session, None)?
    } else {
        // An unnamed document response pins the unnamed task even if selection changed.
        super::check_write(
            &tx,
            checkout,
            session,
            input.remote.as_deref().unwrap_or(&checkout.remote),
            input.branch.as_deref().unwrap_or(&checkout.branch),
            input.name.as_deref(),
        )?;
        input.name
    };
    let view = lookup(&tx, checkout, name.as_deref(), &input.key, None, true)?;
    let mut doc = view.data;
    // Concurrent appends can share a base revision, but an archived task cannot.
    ensure!(
        (view.archive_revision..=doc.revision).contains(&input.revision),
        "Revision outside this task. Confirm the task and call {} with details:false.",
        if input.key == DECISIONS {
            "decisions_read"
        } else {
            "document_read"
        }
    );
    if doc.overview.is_none() {
        super::check_overview(input.overview.as_deref())?;
        doc.overview = input.overview;
    }
    let mut details = doc.details.take().unwrap_or_default();
    if !details.is_empty() {
        // Count existing LF and CRLF breaks on both sides without trimming Markdown.
        let newline = |c: &u8| matches!(c, b'\r' | b'\n');
        let breaks = details
            .bytes()
            .rev()
            .take_while(newline)
            .chain(input.details.bytes().take_while(newline))
            .filter(|&c| c == b'\n')
            .take(2)
            .count();
        for _ in breaks..2 {
            details.push('\n');
        }
    }
    details.push_str(&input.details);
    save(tx, checkout, session, doc, details)
}

fn save(
    tx: Transaction<'_>,
    checkout: &Checkout,
    session: Option<&str>,
    mut doc: Document,
    details: String,
) -> Result<Document> {
    let name = doc.name.as_deref();
    doc.revision += 1;
    tx.execute(
        "INSERT INTO document_revisions (remote_url, branch, name, key, revision, overview, details)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![doc.remote, doc.branch, name.unwrap_or(DEFAULT), doc.key, doc.revision, doc.overview, details],
    )?;
    super::remember_task(&tx, checkout, session, name)?;
    tx.commit()?;
    Ok(doc)
}

pub(super) fn summaries(
    db: &Connection,
    checkout: &Checkout,
    name: Option<&str>,
) -> Result<Vec<Summary>> {
    summaries_since(db, checkout, name, last_archive(db, checkout, name)?)
}

fn summaries_since(
    db: &Connection,
    checkout: &Checkout,
    name: Option<&str>,
    archived: i64,
) -> Result<Vec<Summary>> {
    // With a single max(), SQLite takes overview from the row with that revision.
    let mut query = db.prepare(
        "SELECT key, max(revision), overview FROM document_revisions
         WHERE remote_url=?1 AND branch=?2 AND name=?3 AND revision > ?4
         GROUP BY key ORDER BY key = ?5 DESC, key",
    )?;
    let rows = query.query_map(
        params![
            checkout.remote,
            checkout.branch,
            name.unwrap_or(DEFAULT),
            archived,
            DECISIONS
        ],
        |r| {
            Ok(Summary {
                key: r.get(0)?,
                revision: r.get(1)?,
                overview: r.get(2)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn list(
    db: &mut Connection,
    checkout: &Checkout,
    session: Option<&str>,
    name: Option<&str>,
) -> Result<View<Index>> {
    super::with_task(db, checkout, session, name, |db, name| {
        let archive_revision = last_archive(db, checkout, name)?;
        Ok(View {
            archive_revision,
            data: Index {
                remote: checkout.remote.clone(),
                branch: checkout.branch.clone(),
                name: name.map(str::to_owned),
                documents: summaries_since(db, checkout, name, archive_revision)?,
            },
        })
    })
}
