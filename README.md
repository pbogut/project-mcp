# plan-mcp

Keep plans across sessions and context compaction. Plans use the exact
`git remote get-url origin` output, full local branch name and, on default
branches, a task name. Plans stay on this machine, outside the checkout.

## Run

With Rust and Git installed, run `cargo install --locked --path .` in this
repository. Configure your MCP client to launch `plan-mcp` over stdio in the
worktree. For OpenCode V2, add this server to `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "plan": { "type": "local", "command": ["plan-mcp"] }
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

Use `plan_list` to see active plans on this branch. Call `plan_select` with
`{"name": "waybar-clock"}` to resume that task or start a new one. The
agent picks a descriptive name from its assignment. The first `plan_update`
saves the plan. Each name has its own revisions. Existing plans from 0.1.0
on these branches appear as `default`.

OpenCode passes `ai.opencode/sessionID` in request metadata. The server
remembers the selection in SQLite per session, remote and branch. Calling
`plan_read` after compaction or a restart returns the selected task.
An explicit `plan_read` with a different name only inspects that plan.
Use `plan_select` to switch before editing it. Clients without a session ID
must pass `name` on every read and update.

Other branches have one plan. Omit the name. If the default branch changes,
existing named plans on the former default remain accessible by name.

## Read a plan from the command line

Run `plan-mcp read` in a worktree to print the same JSON as `plan_read`.
On a default branch, use `plan-mcp read --name waybar-clock` or pass
`--session-id <id>` to read that OpenCode session's selection. An explicit
name takes precedence and leaves the selection unchanged. Add `--details`
to include the Markdown notes.

## OpenCode integration

The optional plugin restores the session's plan on the first model step
after automatic compaction or `/compact`. It adds the branch, task name
when present, revision and overview to history as a hidden message. The
agent compares the notes with the conversation and can use `plan_update`
to record missing decisions or progress. The plugin never writes revisions.

In an OpenCode session, type `/plan` and press `Enter` while **Show branch
plan** is highlighted, or click **Plan** in the sidebar. Both open the
panel locally. If you dismiss the suggestions with `Esc` or a space first,
`Enter` sends `/plan` to the model as a message.

The panel shows the branch, revision, overview and full Markdown notes.
Scroll with the arrow keys or `j` and `k`. Press `f` to toggle full screen
and `Esc` or `q` to close. Narrow terminals always use full screen.

The sidebar shows the revision and a four-line preview. Both views show
the selected task name when present. They refresh after `plan_select`,
`plan_update` and `plan_archive` in OpenCode and when you change branches
or worktrees. While open, they check every 15 seconds for edits from other
clients. The preview disappears when the session has no active plan or
loses read access. The panel distinguishes an empty plan from an
unavailable one.

Install the current binary as above. Keep the local MCP server named `plan`
and add the plugin directory to `plugins` in the same `opencode.jsonc`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "plugins": ["/absolute/path/to/plan-mcp/opencode"]
}
```

The plugin runs `plan-mcp read --session-id <id>` in the session directory
only when `plan_plan_read` is allowed without a prompt. Explicit tool calls
still follow the usual permission rules. Keep `plan-mcp` on the OpenCode
server's `PATH` and use the same `XDG_STATE_HOME` for both. With no active
plan, no selection on a default branch, a disabled server or a failed read,
the session continues without the extra message.

To try the plugin before installing it, configure the `plan` server as
shown under [Run](#run), then run these commands from this repository:

```sh
cargo build --locked
PATH="$PWD/target/debug:$PATH" \
  OPENCODE_CONFIG_CONTENT="{\"plugins\":[\"$PWD/opencode\"]}" \
  opencode --standalone
```

This starts a private OpenCode server using the local binary and your usual
plan database. Open a session and compare `/plan` with the output of
`target/debug/plan-mcp read --details`. On a default branch, select a task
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

Processes using the same local SQLite file share plans. The file lives at
`$XDG_STATE_HOME/plan-mcp/plans.db`, defaulting to
`~/.local/state/plan-mcp/plans.db`.

The first 0.2.0 process migrates the database in one transaction. Running
0.1.0 clients can still read and update the original branch plan, called
`default` on shared branches. Reconnect `plan-mcp` to use named tasks.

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
`revision` and `name` if present from `plan_read`. The same checks as
`plan_update` protect against stale edits and archiving the wrong task.
Archiving removes the plan from `plan_list` and clears its selection in
every session. Other plans on that branch stay active.

### Archive missing worktrees

Run these commands from any directory:

```sh
plan-mcp archive-missing --dry-run
plan-mcp archive-missing
```

The command checks worktree roots seen when reading or saving an active plan.
It archives a plan when all those folders are gone. An existing folder keeps
the plan active even if you switched branches or removed `.git`. A filesystem
error skips the plan and sets a nonzero exit status. If you moved a checkout,
read the plan there first so the server knows its new location.

Both archive methods preserve history in SQLite. Reusing the branch or task
name starts with a blank plan and continues the revision count.
