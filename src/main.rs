mod checkout;
mod store;

use std::{
    env, fs,
    io::{ErrorKind, Read as _},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use rmcp::{
    Json, ServerHandler, ServiceExt, handler::server::wrapper::Parameters,
    model::RequestMetaObject, tool, tool_handler, tool_router,
};
use rusqlite::{Connection, MAIN_DB, OpenFlags, backup::NO_PROGRESS};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use checkout::{Checkout, LocalGit};
use store::{Archive, Parent, Plan, Plans, config, documents};

/// Run the MCP server for personal project settings, plans and task documents.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print this repository's settings as JSON, or change one key.
    Config {
        /// Include the origin and separate JSON strings for the interactive viewer.
        #[arg(long)]
        entries: bool,
        /// Require the origin shown when the editor opened.
        #[arg(long, conflicts_with = "entries")]
        origin: Option<String>,
        #[command(subcommand)]
        command: Option<ConfigCommand>,
    },
    /// Print the current branch's plan as JSON.
    Read {
        /// Read the plan selected by this OpenCode session.
        #[arg(long)]
        session_id: Option<String>,
        /// Inspect a named plan without changing the session's selection.
        #[arg(long)]
        name: Option<String>,
        /// Include the full Markdown notes.
        #[arg(long)]
        details: bool,
        /// Include the selected task's document index, without document bodies.
        #[arg(long)]
        documents: bool,
    },
    /// List task documents as JSON, or read one with its full Markdown.
    Documents {
        /// Use the task selected by this OpenCode session.
        #[arg(long)]
        session_id: Option<String>,
        /// Inspect a named task without changing the session's selection.
        #[arg(long)]
        name: Option<String>,
        /// Read this document instead of listing summaries.
        #[arg(long)]
        key: Option<String>,
        /// Read this exact saved revision. Defaults to the latest.
        #[arg(long, requires = "key")]
        revision: Option<i64>,
    },
    /// Archive tasks whose known worktree folders have all disappeared.
    ArchiveMissing {
        /// List matching tasks without archiving them.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Store a JSON value or plain text.
    Set {
        /// Read the value from standard input.
        #[arg(long, conflicts_with = "value")]
        stdin: bool,
        key: String,
        #[arg(required_unless_present = "stdin", allow_hyphen_values = true)]
        value: Option<String>,
    },
    /// Remove one setting.
    Unset { key: String },
}

fn run_config(
    db: &Connection,
    command: Option<ConfigCommand>,
    entries: bool,
    origin: Option<String>,
) -> Result<()> {
    let remote = checkout::origin()?;
    ensure!(origin.is_none_or(|o| o == remote), "Repository changed");
    ensure!(
        !entries || command.is_none(),
        "Use --entries without a subcommand"
    );
    match command {
        None => {
            let values = config::list(db, &remote)?;
            if entries {
                // Keep numbers as JSON text across the JavaScript RPC boundary.
                let mut entries = Vec::new();
                for (key, value) in values {
                    entries.push(serde_json::json!({"key":key, "json":serde_json::to_string_pretty(&value)?}));
                }
                println!(
                    "{}",
                    serde_json::json!({"remote":remote, "entries":entries})
                );
            } else {
                println!("{}", serde_json::to_string_pretty(&values)?);
            }
        }
        Some(ConfigCommand::Set { key, value, .. }) => {
            let text = match value {
                Some(text) => text,
                None => {
                    let mut text = String::new();
                    std::io::stdin().read_to_string(&mut text)?;
                    text
                }
            };
            let value = match serde_json::from_str(&text) {
                Ok(value) => value,
                Err(e) if text.trim_start().starts_with(['{', '[', '"']) => {
                    return Err(e).context("Invalid JSON");
                }
                Err(_) => serde_json::Value::String(text),
            };
            config::set(db, &remote, config::Set { key, value })?;
        }
        Some(ConfigCommand::Unset { key }) => {
            config::unset(db, &remote, key)?;
        }
    }
    Ok(())
}

fn open_database() -> Result<Connection> {
    let state = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".local/state")))
        .context("Set XDG_STATE_HOME or HOME to a local directory")?;
    let dir = state.join("project-mcp");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(&dir)?;
    let path = dir.join("project.db");
    if !path.try_exists()? {
        for legacy in ["document-mcp/documents.db", "plan-mcp/plans.db"] {
            let source = state.join(legacy);
            if source.try_exists()? {
                // Include committed WAL entries. Concurrent first starts must never
                // see a partial copy or replace a database another process opened.
                let old = Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                let copy = tempfile::NamedTempFile::new_in(&dir)?.into_temp_path();
                old.backup(MAIN_DB, &copy, NO_PROGRESS)
                    .with_context(|| format!("Cannot migrate {}", source.display()))?;
                if let Err(e) = copy.persist_noclobber(&path)
                    && e.error.kind() != ErrorKind::AlreadyExists
                {
                    return Err(e.into());
                }
                break;
            }
        }
    }
    store::open(&path)
}

struct Server {
    db: Arc<Mutex<Connection>>,
}

fn session_id(meta: &RequestMetaObject) -> Option<&str> {
    meta.get("ai.opencode/sessionID")?
        .as_str()
        .filter(|id| !id.trim().is_empty())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Select {
    /// Existing task name or a new descriptive name, such as waybar-clock.
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListDocuments {
    /// Inspect a named task without changing the session selection.
    name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Read {
    /// Plan name on main, master or the default branch. Omit on other branches.
    name: Option<String>,
    /// Include the full Markdown notes. Defaults to the short overview.
    #[serde(default)]
    details: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadChildren {
    /// Full child branch from the list. Omit for short overviews of all direct children.
    branch: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Child {
    #[serde(flatten)]
    plan: Plan,
    /// Local commit ancestry only. Null when either tip or its history is unavailable.
    local_git: Option<LocalGit>,
}

#[derive(Serialize, JsonSchema)]
struct Children {
    children: Vec<Child>,
}

#[tool_handler(
    name = "project-mcp",
    instructions = "Use plan_read when starting or resuming feature work, including after compaction. \
    On main, master or the default branch, use plan_list and plan_select if no plan is selected \
    or the task changes. Resume matching work or choose a new descriptive name from the assignment \
    without asking the user. Copy the name into updates. Other branches use one unnamed task. \
    config_get, config_set and config_unset access one JSON value by literal key. \
    Local worktrees and clones with the same origin share these settings. \
    In Plan or Build, use decisions_read and decisions_append for the task's append-only decision log. \
    Send just the new Markdown in details. Record corrections as new entries. \
    Tasks can have temporary Markdown documents even without a plan. Use document_list for the index. \
    For other notes, use document_read and document_append. Read full details before replacing with document_update. \
    To present a saved version, read that exact revision with details. \
    Saving or presenting a document grants no approval. \
    In Plan mode, use plan_update to create and revise local planning notes. Stay in Plan mode for this. \
    Saving a plan never edits the checkout or authorizes implementation. Keep the overview current \
    after decisions, completed steps and verification. Read details before replacing them. \
    On parent--suffix branches, use plan_parent for context and keep a separate plan for your assignment. \
    In the parent, use plan_children to review progress. Related plans are read-only. \
    Distinguish implemented work from integrated commits. After verified integration, record what \
    landed and the commit in the current branch's notes. In the parent, reconcile deliveries with its plan."
)]
impl ServerHandler for Server {}

#[tool_router]
impl Server {
    async fn run<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Connection, &Checkout) -> Result<T> + Send + 'static,
    ) -> Result<Json<T>, String> {
        self.run_with(Checkout::current, action).await
    }

    async fn run_with<C: 'static, T: Send + 'static>(
        &self,
        context: fn() -> Result<C>,
        action: impl FnOnce(&mut Connection, &C) -> Result<T> + Send + 'static,
    ) -> Result<Json<T>, String> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let context = context()?;
            let mut db = db
                .lock()
                .map_err(|_| anyhow::anyhow!("Database unavailable"))?;
            action(&mut db, &context)
        })
        .await
        .map_err(|e| e.to_string())?
        .map(Json)
        .map_err(|e| e.to_string())
    }

    /// Read one personal setting for this origin. An unset key has no value field.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn config_get(
        &self,
        Parameters(input): Parameters<config::Key>,
    ) -> Result<Json<config::Setting>, String> {
        self.run_with(checkout::origin, move |db, remote| {
            config::get(db, remote, input.key)
        })
        .await
    }

    /// Set or replace a personal JSON setting for all local worktrees with this origin.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn config_set(
        &self,
        Parameters(input): Parameters<config::Set>,
    ) -> Result<Json<config::Setting>, String> {
        self.run_with(checkout::origin, move |db, remote| {
            config::set(db, remote, input)
        })
        .await
    }

    /// Remove one personal setting for this origin. Already unset keys stay unset.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = true,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn config_unset(
        &self,
        Parameters(input): Parameters<config::Key>,
    ) -> Result<Json<config::Setting>, String> {
        self.run_with(checkout::origin, move |db, remote| {
            config::unset(db, remote, input.key)
        })
        .await
    }

    /// List active tasks and whether a name is required. A null overview means documents only.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn plan_list(&self) -> Result<Json<Plans>, String> {
        self.run(|db, checkout| store::list(db, checkout, &checkout.branch, false))
            .await
    }

    /// Select a named task for this session. A plan or document update saves a new task.
    /// Clients without session metadata must pass name on each read and update.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn plan_select(
        &self,
        Parameters(input): Parameters<Select>,
        meta: RequestMetaObject,
    ) -> Result<Json<Plan>, String> {
        self.run(move |db, checkout| store::select(db, checkout, session_id(&meta), &input.name))
            .await
    }

    /// Read this session's plan, or inspect a plan by name. A null overview means no active plan.
    /// Records this worktree folder for archive checks without changing the plan.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn plan_read(
        &self,
        Parameters(input): Parameters<Read>,
        meta: RequestMetaObject,
    ) -> Result<Json<Plan>, String> {
        self.run(move |db, checkout| {
            store::read(
                db,
                checkout,
                session_id(&meta),
                input.name.as_deref(),
                input.details,
            )
        })
        .await
    }

    /// List this task's document keys, revisions and overviews, including decisions but excluding its plan.
    /// Like plan_read, records this worktree for archive checks.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn document_list(
        &self,
        Parameters(input): Parameters<ListDocuments>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Index>, String> {
        self.run(move |db, checkout| {
            Ok(documents::list(db, checkout, session_id(&meta), input.name.as_deref())?.data)
        })
        .await
    }

    /// Read a task document. Use decisions_read for decisions. Null overview means absent.
    /// For presentation request an exact revision and details:true. Like plan_read,
    /// records this worktree for archive checks.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn document_read(
        &self,
        Parameters(input): Parameters<documents::Read>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Document>, String> {
        self.run(move |db, checkout| {
            Ok(documents::read(db, checkout, session_id(&meta), input)?.data)
        })
        .await
    }

    /// Save a full local Markdown document in Plan or Build. The keys plan and decisions are reserved.
    /// Copy remote, branch, name if present, key and revision from document_read.
    /// Leaves the plan, checkout and Git untouched. Returns the new revision and overview.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn document_update(
        &self,
        Parameters(input): Parameters<documents::Update>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Document>, String> {
        self.run(move |db, checkout| documents::update(db, checkout, session_id(&meta), input))
            .await
    }

    /// Append new Markdown to a task document. Use decisions_append for decisions.
    /// Include overview to create it. Reuse the returned identity and revision to guard
    /// against task changes. Returns metadata only. Retrying can duplicate an entry.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    async fn document_append(
        &self,
        Parameters(input): Parameters<documents::Append>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Document>, String> {
        self.run(move |db, checkout| documents::append(db, checkout, session_id(&meta), input))
            .await
    }

    /// Read this task's decision log, including Markdown by default. Null overview means no entries.
    /// Like plan_read, records this worktree for archive checks.
    #[tool(annotations(
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn decisions_read(
        &self,
        Parameters(input): Parameters<documents::ReadDecisions>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Document>, String> {
        self.run(move |db, checkout| {
            Ok(documents::read_decisions(db, checkout, session_id(&meta), input)?.data)
        })
        .await
    }

    /// Append Markdown to this task's decision log, creating it on first use. Returns metadata only.
    /// To guard against task changes, copy remote, branch, name if present and revision from decisions_read.
    /// Retrying can duplicate an entry.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = false,
        open_world_hint = false
    ))]
    async fn decisions_append(
        &self,
        Parameters(input): Parameters<documents::AppendDecisions>,
        meta: RequestMetaObject,
    ) -> Result<Json<documents::Document>, String> {
        self.run(move |db, checkout| {
            documents::append_decisions(db, checkout, session_id(&meta), input)
        })
        .await
    }

    /// Read the parent of this parent--suffix branch. For named plans, omit name
    /// to see choices, then pass the matching name. A null overview means no active plan.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn plan_parent(
        &self,
        Parameters(input): Parameters<Read>,
    ) -> Result<Json<Parent>, String> {
        self.run(move |db, checkout| {
            store::parent(db, checkout, input.name.as_deref(), input.details)
        })
        .await
    }

    /// List active child plan overviews, or pass a full child branch to read its Markdown too.
    /// local_git compares current local tips. Check the notes for uncommitted work and verification.
    #[tool(annotations(read_only_hint = true, open_world_hint = false))]
    async fn plan_children(
        &self,
        Parameters(input): Parameters<ReadChildren>,
    ) -> Result<Json<Children>, String> {
        self.run(move |db, checkout| {
            let plans = store::children(db, checkout, input.branch.as_deref())?;
            let children = plans
                .into_iter()
                .map(|plan| Child {
                    local_git: checkout.compare_child(&plan.branch),
                    plan,
                })
                .collect();
            Ok(Children { children })
        })
        .await
    }

    /// Save a new local plan revision. Use in Plan mode without switching to Build.
    /// Copy remote, branch, name if present and revision from plan_read. Supply only the fields to change.
    /// This keeps previous revisions and leaves project files and Git untouched.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn plan_update(
        &self,
        Parameters(changes): Parameters<Plan>,
        meta: RequestMetaObject,
    ) -> Result<Json<Plan>, String> {
        self.run(move |db, checkout| store::update(db, checkout, session_id(&meta), changes))
            .await
    }

    /// Archive a task, its plan and all documents. Copy remote, branch, name if present
    /// and revision from plan_read. Include document revisions from document_list if any.
    /// Keeps history and clears this task's session selections.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = true,
        open_world_hint = false
    ))]
    async fn plan_archive(
        &self,
        Parameters(target): Parameters<Archive>,
        meta: RequestMetaObject,
    ) -> Result<Json<Plan>, String> {
        self.run(move |db, checkout| store::archive(db, checkout, session_id(&meta), target))
            .await
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut db = open_database()?;
    match cli.command {
        Some(Command::Config {
            command,
            entries,
            origin,
        }) => return run_config(&db, command, entries, origin),
        Some(Command::Read {
            session_id,
            name,
            details,
            documents,
        }) => {
            let plan = store::snapshot(
                &mut db,
                &Checkout::current()?,
                session_id.as_deref(),
                name.as_deref(),
                details,
                documents,
            )?;
            println!("{}", serde_json::to_string(&plan)?);
            return Ok(());
        }
        Some(Command::Documents {
            session_id,
            name,
            key,
            revision,
        }) => {
            let checkout = Checkout::current()?;
            let session = session_id.as_deref();
            if key.as_deref() == Some(documents::DECISIONS) {
                let input = documents::ReadDecisions {
                    name,
                    revision,
                    details: Some(true),
                };
                let doc = documents::read_decisions(&mut db, &checkout, session, input)?;
                println!("{}", serde_json::to_string(&doc)?);
            } else if let Some(key) = key {
                let input = documents::Read {
                    key,
                    name,
                    revision,
                    details: true,
                };
                let doc = documents::read(&mut db, &checkout, session, input)?;
                println!("{}", serde_json::to_string(&doc)?);
            } else {
                let index = documents::list(&mut db, &checkout, session, name.as_deref())?;
                println!("{}", serde_json::to_string(&index)?);
            }
            return Ok(());
        }
        Some(Command::ArchiveMissing { dry_run }) => {
            return store::archive_missing(&mut db, dry_run);
        }
        None => (),
    }
    let server = Server {
        db: Arc::new(Mutex::new(db)),
    };
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
