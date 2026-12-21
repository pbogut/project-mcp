import { expect, mock, test } from "bun:test"
import type { Plugin } from "@opencode/plugin/tui"
import { preview, watchOverview } from "./overview"
import type { Overview } from "./rpc"

test("the preview collapses whitespace and shortens long notes", () => {
  expect(preview("  Check tax\n\n  Run tests  ")).toBe("Check tax Run tests")
  expect(preview("one ".repeat(30))).toBe("one ".repeat(27).trimEnd() + "…")
  expect(preview("🌱".repeat(150))).toBe("🌱".repeat(109) + "…")
})

test("branch changes clear the preview and stale reads cannot bring it back", async () => {
  const location = { directory: "/checkout" }
  const sessionID = "ses_test"
  const plan = { branch: "checkout", revision: 1, overview: "Verify discounts" }
  const pending = Promise.withResolvers<{ plan: Overview }>()
  const read = mock(() => Promise.resolve({ plan })).mockReturnValueOnce(pending.promise)
  const show = mock((_value: Overview | undefined) => {})
  const stopUpdates = mock(() => {})
  const stopChanges = mock(() => {})
  let updated!: (event: { location: typeof location }) => void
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
  const stop = watchOverview(ctx as unknown as Plugin.Context, sessionID, location.directory, show)
  try {
    expect(read).toHaveBeenCalledWith({ sessionID }, { location })
    updated({ location: { directory: "/other" } })
    expect(read).toHaveBeenCalledTimes(1)
    updated({ location })
    await Bun.sleep(0)
    expect(show).toHaveBeenLastCalledWith(plan)

    read.mockRejectedValueOnce(new Error("unavailable"))
    changed({ details: { type: "vcs.branch.updated", location } })
    expect(show).toHaveBeenLastCalledWith(undefined)
    pending.resolve({ plan })
    await Bun.sleep(0)
    expect(show).toHaveBeenLastCalledWith(undefined)
  } finally {
    stop()
  }
  expect(stopChanges).toHaveBeenCalledTimes(1)
  expect(stopUpdates).toHaveBeenCalledTimes(1)
})
