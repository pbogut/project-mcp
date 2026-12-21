# plan-mcp

Keep a feature plan across sessions and context compaction. Each Git branch has
its own plan, keyed by the exact `git remote get-url origin` output and full
local branch name. Plans stay on this machine, outside the checkout.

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

## Plan mode

Use these tools in Plan mode. Saving a plan leaves project files and Git
untouched. It requires no switch to Build and grants no approval to implement.
The host still controls tool permissions.

1. Call `plan_read` on startup and after compaction. `overview: null` means
   there's no active plan. Pass `details: true` for the Markdown notes.
2. Call `plan_update` with the returned `remote`, `branch` and `revision`.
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

When upgrading from 0.1.0, reconnect `plan-mcp` in each running client.
The first new process migrates the database in one transaction. Older
processes will reject queries against the new schema until reconnected.

## Related branches

Use `--` once to name a child branch. For example, `feature/checkout--tax`
and `feature/checkout--receipt` are children of `feature/checkout`. Each has
its own editable plan. The worktree folder name can be anything.

- In a child, call `plan_parent` for the current parent overview. Use
  `{"details": true}` for the full plan. The child can do this before it has
  a plan of its own.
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

## Archive missing worktrees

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

Archiving hides the plan and preserves its history in SQLite. Reusing the
branch starts with a blank plan.
