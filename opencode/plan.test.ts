import { expect, mock, test } from "bun:test"
import type { Plugin } from "@opencode/plugin/tui"
import { preview, watchPlan, type PlanState } from "./plan"
import type { BranchPlan } from "./rpc"

test("the preview collapses whitespace and shortens long notes", () => {
  expect(preview("  Check tax\n\n  Run tests  ")).toBe("Check tax Run tests")
  expect(preview("one ".repeat(30))).toBe("one ".repeat(27).trimEnd() + "…")
  expect(preview("🌱".repeat(150))).toBe("🌱".repeat(109) + "…")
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
