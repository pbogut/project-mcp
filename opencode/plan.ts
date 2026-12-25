import type { Plugin } from "@opencode/plugin/tui"
import { PlanRpc, type BranchPlan, type DocumentIndex, type DocumentSelection } from "./rpc"

const previewLimit = 110

export function preview(overview: string) {
  const text = overview.replace(/\s+/g, " ").trim()
  const chars = Array.from(text)
  if (chars.length <= previewLimit) return text
  const end = chars.lastIndexOf(" ", previewLimit - 1)
  return chars.slice(0, end >= 80 ? end : previewLimit - 1).join("") + "…"
}

// undefined while switching contexts, null on failed or unavailable reads.
export type ReadState<T> = T | null | undefined
export type PlanState = ReadState<BranchPlan>

export function watchPlan(
  ctx: Plugin.Context,
  sessionID: string,
  directory: string,
  details: boolean,
  show: (plan: PlanState) => void,
) {
  const rpc = ctx.client.rpc(PlanRpc)
  return watchTask(ctx, sessionID, directory, show, async () => {
    const result = await rpc.read({ sessionID, details }, { location: { directory } })
    return (result as { plan?: BranchPlan }).plan
  })
}

export function watchDocuments(
  ctx: Plugin.Context,
  sessionID: string,
  directory: string,
  show: (index: ReadState<DocumentIndex>) => void,
) {
  const rpc = ctx.client.rpc(PlanRpc)
  return watchTask(ctx, sessionID, directory, show, async () => {
    const result = await rpc.listDocuments({ sessionID }, { location: { directory } })
    return (result as { index?: DocumentIndex }).index
  }, { documents: true })
}

export async function readDocument(
  ctx: Plugin.Context,
  sessionID: string,
  directory: string,
  selection: DocumentSelection,
) {
  const rpc = ctx.client.rpc(PlanRpc)
  const result = await rpc.readDocument({ sessionID, ...selection }, { location: { directory } }).catch(() => undefined)
  return (result as { details?: string } | undefined)?.details
}

function watchTask<T>(
  ctx: Plugin.Context,
  sessionID: string,
  directory: string,
  show: (value: ReadState<T>) => void,
  read: () => Promise<T | undefined>,
  { documents = false } = {},
) {
  const rpc = ctx.client.rpc(PlanRpc)
  // An old response must not restore a preview after a branch change or unmount.
  let request = 0
  async function refresh() {
    const current = ++request
    const result = await read().catch(() => undefined)
    if (current === request) show(result ?? null)
  }

  // Sessions in different subdirectories can share a plan. Always re-read our own checkout.
  const stopUpdates = rpc.events.on("updated", refresh)
  const stopDocuments = documents && rpc.events.on("documentsUpdated", refresh)
  const stopChanges = ctx.data.listen(({ details: event }) => {
    switch (event.type) {
      case "session.agent.selected":
      case "session.permissions":
        if (event.data.sessionID !== sessionID) return
        break
      case "vcs.branch.updated":
      case "mcp.status.changed":
        if (event.location?.directory !== directory) return
        if (event.type === "mcp.status.changed" && event.data.server !== "document") return
        break
      default:
        return
    }
    show(undefined)
    void refresh()
  })

  // Other MCP clients can write the same branch without an OpenCode event.
  const timer = setInterval(refresh, 15_000)
  void refresh()
  return () => {
    request++
    stopUpdates()
    if (stopDocuments) stopDocuments()
    stopChanges()
    clearInterval(timer)
  }
}
