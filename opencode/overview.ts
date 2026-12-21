import type { Plugin } from "@opencode/plugin/tui"
import { PlanRpc, type Overview } from "./rpc"

export function preview(overview: string) {
  const text = overview.replace(/\s+/g, " ").trim()
  const chars = Array.from(text)
  if (chars.length <= 110) return text
  const end = chars.lastIndexOf(" ", 109)
  return chars.slice(0, end >= 80 ? end : 109).join("") + "…"
}

export function watchOverview(
  ctx: Plugin.Context,
  sessionID: string,
  directory: string,
  show: (plan: Overview | undefined) => void,
) {
  const rpc = ctx.client.rpc(PlanRpc)
  // An old response must not restore a preview after a branch change or unmount.
  let request = 0
  async function refresh() {
    const current = ++request
    const result = await rpc.read({ sessionID }, { location: { directory } }).catch(() => undefined)
    if (current === request) show((result as { plan?: Overview } | undefined)?.plan)
  }

  const stopUpdates = rpc.events.on("updated", (event) => {
    if (event.location.directory === directory) void refresh()
  })
  const stopChanges = ctx.data.listen(({ details: event }) => {
    switch (event.type) {
      case "session.agent.selected":
      case "session.permissions":
        if (event.data.sessionID !== sessionID) return
        break
      case "vcs.branch.updated":
      case "mcp.status.changed":
        if (event.location?.directory !== directory) return
        if (event.type === "mcp.status.changed" && event.data.server !== "plan") return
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
    stopChanges()
    clearInterval(timer)
  }
}
