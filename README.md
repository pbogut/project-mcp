# document-mcp

Keep plans and temporary Markdown documents across sessions and context
compaction. Each task uses the exact
`git remote get-url origin` output, full local branch name and, on default
branches, a task name. Its plan and documents stay on this machine,
outside the checkout. Each has its own revision history.

## Run

With Rust and Git installed, run `cargo install --locked --path .` in this
repository. Configure your MCP client to launch `document-mcp` over stdio in the
worktree. For OpenCode V2, add this server to `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "document": { "type": "local", "command": ["document-mcp"] }
    }
  }
}
```

Keep the default per-directory connection. Each call checks Git in the
server's working directory. Use a named branch and an `origin` URL without
embedded credentials. Different URL spellings, including SSH and HTTPS,
produce separate plans.

## Parallel tasks on a default branch

On `main`, `master` and the branch pointed to by the local `origin/HEAD`,
each task needs a name. Git doesn't contact the remote. When `origin/HEAD`
is missing, only `main` and `master` require names.

Use `plan_list` to see active tasks on this branch. Call `plan_select` with
`{"name": "waybar-clock"}` to resume that task or start a new one. The
agent picks a descriptive name from its assignment. The first `plan_update`
or `document_update` saves the task. An entry with `overview: null` in
`plan_list` has documents only. Existing plans from 0.1.0
on these branches appear as `default`.

OpenCode passes `ai.opencode/sessionID` in request metadata. The server
remembers the selection in SQLite per session, remote and branch. Calling
`plan_read` after compaction or a restart returns the selected task.
An explicit `plan_read` with a different name only inspects that plan.
Use `plan_select` to switch before editing it. Clients without a session ID
must pass `name` on every read and update.

Other branches have one unnamed task. Omit the name. If the default branch
changes, existing named tasks on the former default remain accessible by name.

## Temporary task documents

Use the `document` server in Plan or Build to keep working notes such as an
implementation report, even when there is no plan. The skill writing the
document decides what goes in it. The server stores Markdown and a short
overview. `plan_update` remains a Plan mode tool.

1. `document_list` returns the selected task's document keys, revisions and
   overviews. Pass `name` to inspect another task without switching.
2. `document_read` with `{"key":"implementation-report","details":true}`
   reads the full report. A null overview means the key is available.
   Copy the returned revision even when the document is absent.
3. `document_update` takes the identity from that read, a nonempty overview
   of up to 2,000 characters and the **complete** replacement Markdown:

   ```json
   {
     "remote": "git@example.org:shop.git",
     "branch": "main",
     "name": "shipping",
     "key": "implementation-report",
     "revision": 0,
     "overview": "Tracking now uses the courier driver.",
     "details": "## Issues found\nTracking called the client directly. Fixed and tested."
   }
   ```

   The response includes the new revision and omits the body. If the task
   or revision changed, reread and reconcile before saving. Keys are at most
   128 characters, with no control characters or surrounding whitespace.
   The key `plan` is reserved for the existing plan tools.

Saving opens no viewer. When ready to present the report, request the
exact revision with `document_read`, for example
`{"name":"shipping","key":"implementation-report","revision":1,"details":true}`.
Check the returned identity and show that Markdown in chat. An unavailable
revision returns an error. Presentation grants no approval to implement or
commit.

## Read plans and documents from the command line

Run `document-mcp read` in a worktree to print the same JSON as `plan_read`.
On a default branch, use `document-mcp read --name waybar-clock` or pass
`--session-id <id>` to read that OpenCode session's selection. An explicit
name takes precedence and leaves the selection unchanged. Add `--details`
to include the plan's Markdown notes. `--documents` adds the document index
for the same task, even when the plan overview is null.

Use `document-mcp documents` to list only document summaries. Add `--key`
to read one document with its full Markdown, and `--revision` to request
an exact revision. The JSON includes `archive_revision` so viewers can
detect a new task under a reused name. The same `--name` and `--session-id`
options apply:

```sh
document-mcp documents --name shipping
document-mcp documents --name shipping --key implementation-report --revision 2
```

## OpenCode integration

The optional plugin restores the session's plan on the first model step
after automatic compaction or `/compact`. It adds the branch, task name
when present, revision and overview to history as a hidden message. With
permission to run `document_document_list` without a prompt, the message also
previews up to 12 documents, including their keys, revisions and short
summaries. A task with just documents can resume this way. The
agent compares the notes with the conversation and can use `plan_update`
to record missing decisions or progress. The plugin never writes revisions.

In an OpenCode session, type `/plan` and press `Enter` while **Show branch
plan** is highlighted, or click **Plan** in the sidebar. Both open the
panel locally. If you dismiss the suggestions with `Esc` or a space first,
`Enter` sends `/plan` to the model as a message.

Type `/documents` and select **Show task documents** to browse the current
task, even when it has no plan. Type to filter by key or overview. Use the
arrow keys and `Enter`, or click a document, to open the listed revision.
`Esc` returns to the list and `q` closes the viewer. Browsing stays local
and sends no message to the model.

Both viewers show the branch, revision, overview and full Markdown notes.
Scroll with the arrow keys or `j` and `k`. Press `f` to toggle full screen
and `q` to close. Narrow terminals always use full screen.

The sidebar shows the revision and a four-line preview. Both views show
the selected task name when present. They refresh after `plan_select`,
`plan_update` and `plan_archive` in OpenCode and when you change branches
or worktrees. While open, they check every 15 seconds for edits from other
clients. The preview disappears when the session has no active plan or
loses read access. The panel distinguishes an empty plan from an
unavailable one. The document list and open document also refresh after
`document_update` and check for external edits every 15 seconds.

Install the current binary as above. Keep the local MCP server named `document`
and add the plugin to `plugins` in the same `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "plugins": ["github:pbogut/document-mcp#master::path:opencode"]
}
```

OpenCode tracks the `master` branch. To update both components from GitHub
without a local checkout, run:

```sh
cargo install --locked --git https://github.com/pbogut/document-mcp.git
opencode plugin update 'github:pbogut/document-mcp#master::path:opencode'
```

The plugin runs the CLI in the session directory. Automatic reads require
permission without a prompt: `document_plan_read` for plans,
`document_document_list` for summaries and `document_document_read` for
the selected document. Explicit tool calls still follow the usual
permission rules. Keep `document-mcp` on the OpenCode
server's `PATH` and use the same `XDG_STATE_HOME` for both. With no active
task, no selection on a default branch, a disabled server or a failed read,
the session continues without the extra message.

To try the plugin before installing it, configure the `document` server as
shown under [Run](#run), then run these commands from this repository:

```sh
cargo build --locked
PATH="$PWD/target/debug:$PATH" \
  OPENCODE_CONFIG_CONTENT="{\"plugins\":[\"$PWD/opencode\"]}" \
  opencode --standalone
```

This starts a private OpenCode server using the local binary and your usual
plan database. Open a session and compare `/plan` with the output of
`target/debug/document-mcp read --details`. On a default branch, select a task
first and add `--name <task>` to the command. To check recovery, run
`/compact` with a saved plan, then ask for the restored revision without
calling any tools.

Tested with OpenCode 2.6.6. Recovery uses the experimental `experimental.step`
hook. Bun is only needed for development. Run `bun install --frozen-lockfile`,
`bun test` and `bun run typecheck` in `opencode/`.

## Plan mode

Use these tools in Plan mode. Saving a plan leaves project files and Git
untouched. It requires no switch to Build and grants no approval to implement.
The host still controls tool permissions.

1. Call `plan_read` on startup and after compaction. `overview: null` means
   there's no active plan. Pass `details: true` for the Markdown notes.
2. Call `plan_update` with `remote`, `branch`, `revision` and `name` if present.
   Include a short `overview` for a new plan. For example:

   ```json
   {
     "remote": "git@example.org:shop.git",
     "branch": "checkout",
     "revision": 0,
     "overview": "Receipt totals: tax tests pass. Next: check discounts.",
     "details": "- [x] Test tax rounding\n- [ ] Verify discounts before tax"
   }
   ```

3. Keep the overview to 2,000 characters or fewer. Each update appends a revision
   and preserves omitted fields. Read the details before replacing them.
   If another client saved first, reread the plan and reconcile the edits.

## Upgrading from plan-mcp

The new database is `$XDG_STATE_HOME/document-mcp/documents.db`, defaulting
to `~/.local/state/document-mcp/documents.db`. To keep existing tasks, stop
old clients and copy their database before the first run. SQLite's backup
command includes committed changes still in the write-ahead log.

```sh
state="${XDG_STATE_HOME:-$HOME/.local/state}"
mkdir -m 700 -p "$state/document-mcp"
if [ ! -e "$state/document-mcp/documents.db" ]; then
  sqlite3 -readonly "$state/plan-mcp/plans.db" ".backup '$state/document-mcp/documents.db'"
fi
```

Replace the executable with `document-mcp` and change the OpenCode server
name to `document`. Update any explicit permission rules to use the new
prefix, for example `document_plan_read`. Reconnect existing clients.
The first 0.3.0 process upgrades the copy in one transaction. The old and new
databases are independent after the copy.

## Related branches

Use `--` once to name a child branch. For example, `feature/checkout--tax`
and `feature/checkout--receipt` are children of `feature/checkout`. Each has
its own editable plan. The worktree folder name can be anything.

- In a child, call `plan_parent` for the current parent overview. Use
  `{"details": true}` for the full plan. For a parent with named plans, pick
  from `choices.plans` and call `plan_parent` with the matching `name`.
- In the parent, call `plan_children` for active child overviews. Pass
  `{"branch": "feature/checkout--tax"}` to include that child's Markdown.

Both lookups are read-only and use the same `origin` URL. They leave the
other branch's archive checks alone. `plan_update` accepts only the current
checkout's identity.

`plan_children` also shows `local_git` for each child. `tip_in_parent` tells
you whether the parent commit contains the child commit in this clone's
local history. The result includes both commit hashes. `local_git` is null
if Git can't compare the branches or a shallow clone can't prove inclusion.

A new fork starts at a commit the parent already contains. Uncommitted edits
won't change that result, and a squash merge can leave the original child
commit outside the parent's history. After integrating a change, record what
landed and the commit in the current plan. When resuming the parent, review
the child notes and update the parent checklist.

## Archive a finished task

For a checkout you keep, call `plan_archive` with `remote`, `branch`,
`revision` and `name` if present from `plan_read`, even for a task with no
plan. If `document_list` returns entries, also pass a map of every key to
its current revision, for example `"documents":{"implementation-report":2}`.
A stale revision or missing key stops the archive. Archiving removes the
task from `plan_list` and clears its selection in every session. Other
tasks on that branch stay active.

### Archive missing worktrees

Run these commands from any directory:

```sh
document-mcp archive-missing --dry-run
document-mcp archive-missing
```

The command checks worktree roots seen when reading or saving an active task.
It archives a task when all those folders are gone. An existing folder keeps
the task active even if you switched branches or removed `.git`. A filesystem
error skips the plan and sets a nonzero exit status. If you moved a checkout,
read the plan there first so the server knows its new location.

Both archive methods preserve history in SQLite. Reusing the branch or task
name starts with an empty task. Each archive advances the starting revision
for every document, including keys that have never been saved. This prevents
delayed first writes and exact reads from crossing task boundaries.
