# project-mcp

Keep personal settings for each Git repository and track work across sessions.
All worktrees with the same `origin` share your settings. Plans, decision logs
and other Markdown documents belong to a branch and, on default branches,
a named task. Each has its own revision history. Everything stays in a local
SQLite database outside the checkout.

## Run

With Rust and Git installed, run `cargo install --locked --path .` in this
repository. Configure your MCP client to launch `project-mcp` over stdio in the
worktree. For OpenCode V2, add this server to `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "project": { "type": "local", "command": ["project-mcp"] }
    }
  }
}
```

Keep the default per-directory connection. Each call checks Git in the
server's working directory. Use an `origin` URL without embedded credentials.
Plans and documents require a named branch.

## Personal project config

The server stores JSON values by key and the exact output of
`git remote get-url origin`. Worktrees and clones using that URL and the
same local database share settings, even with a detached HEAD. SSH and
HTTPS URLs are separate. No task selection is needed. Archiving a task
leaves settings alone.

| MCP tool | Arguments | Result |
| --- | --- | --- |
| `config_get` | `key` | `{key, value}` if present, otherwise `{key}` |
| `config_set` | `key`, `value` | Stores or replaces the entire value and returns `{key, value}` |
| `config_unset` | `key` | Removes the key if present and returns `{key}` |

Keys are literal, case-sensitive names of 1 to 128 characters without control
characters or surrounding whitespace. Dots have no special meaning. The
server defines no keys or defaults. JSON `null` is a stored value. The last
write to a key wins. The plugin never adds settings to the conversation
automatically. Keep secrets out of settings.

Run `project-mcp config` to print the repository's settings as a JSON
object. An empty config prints `{}`. Use `project-mcp config set <key> <value>`
or `project-mcp config unset <key>` to change one entry. Use `set --stdin
<key>` to supply a value through standard input.

### OpenCode command

In an OpenCode session with the [plugin](#opencode-integration), submit
`/project-config` to view the JSON. If the first `Enter` completes the
command, press `Enter` again to run it. Select a key with the arrow keys or
mouse. Press `a` to add, `e` to edit or `d` to delete with confirmation.
Use `j` and `k` to scroll, `f` for full screen and `q` or `Esc` to close.
The panel refreshes after changes and checks for external edits every
15 seconds while open.

You can also submit a change directly in the prompt:

```text
/project-config set <key> <value>
/project-config unset <key>
```

Double-quote a key containing spaces. The rest of a `set` command is one
value. Both the CLI and the plugin accept JSON or plain text. Input starting
with `{`, `[` or `"` must be valid JSON. Use a JSON string to preserve
literal text such as `"true"`. When using a shell, quote arguments so the
shell preserves any JSON quotes.

The command runs locally and sends no message to the model. The panel
requires `project_config_get` without a prompt. Writes check
`project_config_set` or `project_config_unset` before running the CLI.

## Parallel tasks on a default branch

On `main`, `master` and the branch pointed to by the local `origin/HEAD`,
each task needs a name. Git doesn't contact the remote. When `origin/HEAD`
is missing, only `main` and `master` require names.

Use `plan_list` to see active tasks on this branch. Call `plan_select` with
`{"name": "waybar-clock"}` to resume that task or start a new one. The
agent picks a descriptive name from its assignment. The first `plan_update`,
`decisions_append`, `document_update` or `document_append` saves the task.
An entry with `overview: null` in `plan_list` has documents only. Existing
plans from 0.1.0 on these branches appear as `default`.

OpenCode passes `ai.opencode/sessionID` in request metadata. The server
remembers the selection in SQLite per session, remote and branch. Calling
`plan_read` after compaction or a restart returns the selected task.
An explicit `plan_read` with a different name only inspects that plan.
Use `plan_select` to switch before editing it. Clients without a session ID
must pass `name` on every read and update.

Other branches have one unnamed task. Omit the name. If the default branch
changes, existing named tasks on the former default remain accessible by name.

## Task decisions

Each task has one append-only decision log. It works in Plan and Build,
even before you save a plan. Call `decisions_append` with just the new Markdown:

```json
{"details":"## Tracking\nUse the courier driver so retries follow the same policy."}
```

The first entry creates the log. Each append returns the new revision and
metadata. To correct a decision, append an entry explaining what changed.
Concurrent appends both survive. If a call times out, check the log before
retrying to avoid duplicate entries.

`decisions_read` returns the full Markdown by default. Pass `{"revision":2}`
for an exact revision, or `{"details":false}` for metadata only. A null
overview means the task has no log yet. To guard against a task switch,
copy `remote`, `branch`, `name` if present and `revision` into the next
append. After archiving and reusing a task name, read the new task's
revision before appending.

`document_list` includes `decisions` for viewing and archiving. Use the
dedicated MCP tools for its contents. An existing document with that key
keeps its overview and history and becomes append-only on the updated server.

## Temporary task documents

Use the `project` server in Plan or Build to keep working notes such as an
implementation report, even when there is no plan. The server stores
Markdown and a short overview. `plan_update` remains a Plan mode tool.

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
   The keys `plan` and `decisions` are reserved for their dedicated tools.

Saving opens no viewer. When ready to present the report, request the
exact revision with `document_read`, for example
`{"name":"shipping","key":"implementation-report","revision":1,"details":true}`.
Check the returned identity and show that Markdown in chat. An unavailable
revision returns an error. Presentation grants no approval to implement or
commit.

### Append progress to a document

Use `document_append` to add progress without reading the report.
For the first entry, include an `overview` of up to 2,000 characters:

```json
{
  "key": "implementation-report",
  "overview": "Shipping progress and checks",
  "details": "## Tracking\nMoved tracking calls to the courier driver."
}
```

For later entries, send only the new Markdown:

```json
{"key":"implementation-report","details":"## Verification\nThe retry test passed."}
```

The server keeps the existing overview and text, adds a blank line between
entries if needed and returns the new revision and metadata without the body.
Concurrent appends both survive. If a call times out, check whether the
entry was saved before retrying. Repeating an append adds another copy.

These examples target the current checkout and selected task. To guard
against a switch, copy `remote`, `branch`, `name` if present, `key` and
`revision` from the last document response. When you supply `remote` or
`branch`, omitting `name` targets the unnamed task. After a task has been
archived and its name reused, a revision from the new task is required, even for
a new key. Use `document_read` with just the key to get the metadata.
Any revision of that document in the current task works for an append.
Use `document_update` with the latest revision to replace the report.

## Read plans and documents from the command line

Run `project-mcp read` in a worktree to print the same JSON as `plan_read`.
On a default branch, use `project-mcp read --name waybar-clock` or pass
`--session-id <id>` to read that OpenCode session's selection. An explicit
name takes precedence and leaves the selection unchanged. Add `--details`
to include the plan's Markdown notes. `--documents` adds the document index
for the same task, even when the plan overview is null.

Use `project-mcp documents` to list only document summaries. Add `--key`
to read one document with its full Markdown, and `--revision` to request
an exact revision. The JSON includes `archive_revision` so viewers can
detect a new task under a reused name. The same `--name` and `--session-id`
options apply:

```sh
project-mcp documents --name shipping
project-mcp documents --name shipping --key implementation-report --revision 2
```

## OpenCode integration

The optional plugin restores the session's plan on the first model step
after automatic compaction or `/compact`. It adds the branch, task name
when present, revision and overview to history as a hidden message. With
permission to run `project_document_list` without a prompt, the message also
previews up to 12 documents, including their keys, revisions and short
summaries. A task with just documents can resume this way. The
agent can use `decisions_read` to check the log and `plan_update` to record
missing progress. The plugin never writes revisions.

The **Documents** sidebar lists the selected task's readable documents.
A saved plan appears first, followed by **Decisions** if the task has a log.
Click the heading to collapse the list and see the count, or click it again
to expand. The section disappears when there's no selected task on a default
branch or neither read is available.

Click a document to open it in the `/documents` viewer. `Esc` returns to
the list with that document selected. The viewer opens the latest listed
revision. If the task changed or was archived, it shows the current list.

Type `/plan` and press `Enter` while **Show branch plan** is highlighted,
or click **Plan** under **Documents**. Both open the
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

The sidebar and viewers refresh after `plan_select`, `plan_update` and
`plan_archive` in OpenCode and when you change branches or worktrees.
The sidebar and document viewer also refresh after `decisions_append`,
`document_update` and `document_append`. While open, they check every
15 seconds for edits from other clients.

Install the current binary as above. Keep the local MCP server named `project`
and add the plugin to `plugins` in the same `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "plugins": ["github:pbogut/project-mcp#master::path:opencode"]
}
```

OpenCode tracks the `master` branch. To update both components from GitHub
without a local checkout, run:

```sh
cargo install --locked --git https://github.com/pbogut/project-mcp.git
opencode plugin update 'github:pbogut/project-mcp#master::path:opencode'
```

The plugin runs the CLI in the session directory. Automatic reads require
permission without a prompt: `project_plan_read` for plans,
`project_document_list` for summaries, `project_decisions_read` for the
decision log and `project_document_read` for other documents.
Explicit tool calls still follow the usual permission rules.
Keep `project-mcp` on the OpenCode
server's `PATH` and use the same `XDG_STATE_HOME` for both. With no active
task, no selection on a default branch, a disabled server or a failed read,
the session continues without the extra message.

The local trial also uses your usual database and runs the
[first-run migration](#upgrading-from-document-mcp-or-plan-mcp).
Configure the `project` server as shown under [Run](#run), then run these
commands from this repository:

```sh
cargo build --locked
PATH="$PWD/target/debug:$PATH" \
  OPENCODE_CONFIG_CONTENT="{\"plugins\":[\"$PWD/opencode\"]}" \
  opencode --standalone
```

This starts a private OpenCode server using the local binary and your usual
plan database. Open a session and compare `/plan` with the output of
`target/debug/project-mcp read --details`. On a default branch, select a task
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

## Upgrading from document-mcp or plan-mcp

Stop old clients before the first run. Change the command to `project-mcp`,
the OpenCode server name to `project` and any explicit tool permissions to
the new prefix, for example `project_plan_read`. Update the plugin too.

The database lives at `$XDG_STATE_HOME/project-mcp/project.db`, normally
`~/.local/state/project-mcp/project.db`. If it doesn't exist, the first run
uses SQLite's backup API to copy `document-mcp/documents.db` from the same
state directory, including committed changes in the write-ahead log. If
that file is absent, it looks for `plan-mcp/plans.db` instead. It upgrades
the copy in a transaction. The old database stays in place. Subsequent
writes to either database are independent.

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
project-mcp archive-missing --dry-run
project-mcp archive-missing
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
