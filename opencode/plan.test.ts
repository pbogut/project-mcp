import { expect, mock, test } from "bun:test"
import type { Plugin } from "@opencode/plugin/tui"
import { preview, readDocument, watchDocuments, watchPlan, type PlanState, type ReadState } from "./plan"
import type { BranchPlan, DocumentIndex } from "./rpc"

test("the preview collapses whitespace and shortens long notes", () => {
  expect(preview("  Check tax\n\n  Run tests  ")).toBe("Check tax Run tests")
  expect(preview("one ".repeat(30))).toBe("one ".repeat(27).trimEnd() + "…")
  expect(preview("🌱".repeat(150))).toBe("🌱".repeat(109) + "…")
})

test("the list watcher refreshes summaries and a separate read requests an exact revision", async () => {
  const sessionID = "ses_test"
  const location = { directory: "/checkout" }
  const entry = { id: "doc-id", key: "implementation-report", revision: 1, overview: "Reviewed" }
  const index = { task: "task-id", archiveRevision: 0, branch: "checkout", documents: [entry] }
  const pending = Promise.withResolvers<{ index: DocumentIndex }>()
  const listDocuments = mock(async () => ({ index })).mockReturnValueOnce(pending.promise)
  const read = mock(async () => ({ details: "## Findings" }))
  const show = mock((_value: ReadState<DocumentIndex>) => {})
  const events = new Map<string, () => Promise<void>>()
  const rpc = {
    listDocuments, readDocument: read,
    events: {
      on(name: string, handler: () => Promise<void>) {
        events.set(name, handler)
        return () => events.delete(name)
      },
    },
  }
  const ctx = {
    client: { rpc: () => rpc },
    data: { listen: () => () => {} },
  } as unknown as Plugin.Context
  const stop = watchDocuments(ctx, sessionID, location.directory, show)
  try {
    expect(listDocuments).toHaveBeenCalledWith({ sessionID }, { location })
    await events.get("documentsUpdated")!()
    expect(show).toHaveBeenLastCalledWith(index)
    expect(read).not.toHaveBeenCalled()
    const selection = { task: index.task, key: entry.key, revision: entry.revision }
    expect(await readDocument(ctx, sessionID, location.directory, selection)).toBe("## Findings")
    expect(read).toHaveBeenCalledWith({ sessionID, ...selection }, { location })
    listDocuments.mockRejectedValueOnce(new Error("unavailable"))
    await events.get("updated")!()
    expect(show).toHaveBeenLastCalledWith(null)
  } finally {
    stop()
  }
  pending.resolve({ index })
  await Bun.sleep(0)
  expect(show).toHaveBeenCalledTimes(2)
  expect(events.size).toBe(0)
})

test("branch changes clear the preview and stale reads cannot bring it back", async () => {
  const location = { directory: "/checkout" }
  const sessionID = "ses_test"
  const plan: BranchPlan = { branch: "checkout", revision: 1, overview: "Verify discounts" }
  const pending = Promise.withResolvers<{ plan: BranchPlan }>()
  const read = mock(() => Promise.resolve({ plan })).mockReturnValueOnce(pending.promise)
  const show = mock((_value: PlanState) => {})
  const stopUpdates = mock(() => {})
  const stopChanges = mock(() => {})
  let updated!: (event: { location: typeof location }) => Promise<void>
  let changed!: (event: { details: { type: string; location: typeof location } }) => void
  const ctx = {
    client: {
      rpc: () => ({
        read,
        events: {
          on(_name: string, handler: typeof updated) {
            updated = handler
            return stopUpdates
          },
        },
      }),
    },
    data: {
      listen(handler: typeof changed) {
        changed = handler
        return stopChanges
      },
    },
  }
  const stop = watchPlan(ctx as unknown as Plugin.Context, sessionID, location.directory, true, show)
  try {
    expect(read).toHaveBeenCalledWith({ sessionID, details: true }, { location })
    await updated({ location: { directory: "/checkout/subdirectory" } })
    expect(read).toHaveBeenCalledTimes(2)
    expect(read).toHaveBeenLastCalledWith({ sessionID, details: true }, { location })
    expect(show).toHaveBeenLastCalledWith(plan)

    read.mockRejectedValueOnce(new Error("unavailable"))
    changed({ details: { type: "vcs.branch.updated", location } })
    expect(show).toHaveBeenLastCalledWith(undefined)
    pending.resolve({ plan })
    await Bun.sleep(0)
    expect(show).toHaveBeenLastCalledWith(null)
    expect(show).toHaveBeenCalledTimes(3)
  } finally {
    stop()
  }
  expect(stopChanges).toHaveBeenCalledTimes(1)
  expect(stopUpdates).toHaveBeenCalledTimes(1)
})
