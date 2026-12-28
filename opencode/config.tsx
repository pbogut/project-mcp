import { usePlugin, type Plugin } from "@opencode/plugin/tui"
import type { KeymapCommand, PanelInput } from "@opencode/plugin/tui/context"
import type { ScrollBoxRenderable } from "@opentui/core"
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js"
import { watchConfig, type ReadState } from "./plan"
import { PlanRpc, type ConfigChange, type ConfigSnapshot } from "./rpc"

export const configPanelName = "project-mcp.config"

function parseChange(input: string): ConfigChange | undefined {
  // Only split the verb and key. Keep quotes, spaces and escapes in the value.
  const match = /^(set|unset)\s+("(?:[^"\\]|\\.)*"|[^\s"]\S*)(?:\s+([\s\S]+))?$/.exec(input)
  if (!match) return
  const [, action, raw, value] = match
  let key = raw
  if (raw.startsWith('"')) {
    try { key = JSON.parse(raw) } catch { return }
  }
  if (action === "set" && value !== undefined) return { action, key, value }
  if (action === "unset" && value === undefined) return { action, key }
}

async function save(ctx: Plugin.Context, sessionID: string, directory: string, change: ConfigChange) {
  const rpc = ctx.client.rpc(PlanRpc)
  const result = await rpc.writeConfig({ sessionID, ...change }, { location: { directory } })
    .catch(() => undefined) as { saved: boolean; error?: string } | undefined
  if (!result?.saved) {
    ctx.ui.toast.show({ variant: "error", message: result?.error ?? "Project config unavailable or access denied." })
    return false
  }
  ctx.ui.toast.show({ variant: "success", message: change.action === "set" ? "Setting saved." : "Setting removed." })
  return true
}

export function configCommand(ctx: Plugin.Context): KeymapCommand {
  return {
    id: configPanelName,
    title: "Show or edit project config",
    palette: true,
    slash: { name: "project-config", arguments: true },
    async run(input) {
      // Keep the command registered on the home screen so input stays out of chat.
      const route = ctx.ui.router.current()
      if (route.type !== "session") {
        ctx.ui.toast.show({ variant: "info", message: "Open a session to use /project-config." })
        return
      }
      if (!input?.trim()) {
        ctx.ui.panel.open(configPanelName)
        return
      }
      const change = parseChange(input.trim())
      if (!change) {
        ctx.ui.toast.show({ variant: "error", message: "Use /project-config set <key> <value> or /project-config unset <key>." })
        return
      }
      const directory = ctx.data.session.get(route.sessionID)?.location.directory
      if (!directory) {
        ctx.ui.toast.show({ variant: "error", message: "Project directory unavailable." })
        return
      }
      await save(ctx, route.sessionID, directory, change)
    },
  }
}

// Color already formatted JSON without parsing numbers into JavaScript floats.
function highlight(json: string, syntax: Plugin.Context["theme"]["syntax"]) {
  const parts = json.split(/("(?:[^"\\]|\\.)*"|true|false|null|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/)
  return parts.map((text, i) => {
    if (i % 2 === 0) return { text, fg: syntax.punctuation }
    if (text.startsWith('"')) return { text, fg: parts[i + 1].startsWith(":") ? syntax.variable : syntax.string }
    return { text, fg: /^[a-z]/.test(text) ? syntax.keyword : syntax.number }
  })
}

export function ConfigPanel(props: { panel: PanelInput }) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(props.panel.sessionID)?.location.directory)
  const [config, setConfig] = createSignal<ReadState<ConfigSnapshot>>()
  const [cursor, setCursor] = createSignal<string>()
  const entries = createMemo(() => config()?.entries ?? [])
  const position = createMemo(() => Math.max(0, entries().findIndex((entry) => entry.key === cursor())))
  const selected = createMemo(() => entries()[position()]?.key)
  let scroll!: ScrollBoxRenderable
  let busy = false
  let disposed = false
  onCleanup(() => { disposed = true })
  createEffect(() => {
    const cwd = directory()
    setCursor(undefined)
    setConfig(cwd ? undefined : null)
    if (cwd) onCleanup(watchConfig(ctx, props.panel.sessionID, cwd, setConfig))
  })
  createEffect(on([position, selected], ([i, key]) => {
    if (key !== undefined) scroll.scrollChildIntoView(`config-${i}`)
  }))
  function move(delta: number) {
    const next = entries()[position() + delta]
    if (next) setCursor(next.key)
  }

  async function edit(mode: "add" | "edit" | "delete") {
    const snapshot = config()
    const cwd = directory()
    const sessionID = props.panel.sessionID
    if (!snapshot || !cwd || busy) return
    busy = true
    try {
      const current = mode === "add" ? undefined : snapshot.entries[position()]
      const key = mode === "add" ? await ctx.ui.dialog.prompt({ title: "New setting key" }) : current?.key
      if (key === undefined) return
      if (mode === "add" && snapshot.entries.some((entry) => entry.key === key)) {
        ctx.ui.toast.show({ variant: "error", message: "Key already exists. Use e to edit it." })
        return
      }
      let change: ConfigChange
      if (mode === "delete") {
        if (!await ctx.ui.dialog.confirm({ title: "Delete setting", message: `Remove ${JSON.stringify(key)} from project config?` })) return
        change = { action: "unset", key }
      } else {
        const value = await ctx.ui.dialog.prompt({
          title: `Set ${JSON.stringify(key)}`,
          description: "JSON or plain text. Quote strings that look like JSON.",
          value: current?.json.replace(/\n */g, ""),
        })
        if (value === undefined) return
        change = { action: "set", key, value }
      }
      if (disposed || sessionID !== props.panel.sessionID || cwd !== directory()) return
      if (config()?.remote !== snapshot.remote || entries().find((item) => item.key === key)?.json !== current?.json) {
        ctx.ui.toast.show({ variant: "error", message: "Project config changed. Check the current value and retry." })
        return
      }
      const saved = await save(ctx, sessionID, cwd, { ...change, remote: snapshot.remote })
      if (saved && mode === "add") setCursor(key)
    } finally {
      busy = false
    }
  }

  ctx.keymap.layer(() => ({
    commands: [
      { bind: "escape", run: props.panel.close },
      { bind: "q", run: props.panel.close },
      { bind: "f", run: props.panel.toggleFullscreen },
      { bind: "down", run: () => move(1) },
      { bind: "up", run: () => move(-1) },
      { bind: "j", run: () => scroll.scrollBy(1) },
      { bind: "k", run: () => scroll.scrollBy(-1) },
      { bind: "a", run: () => edit("add") },
      { bind: "e", run: () => edit("edit") },
      { bind: "d", run: () => edit("delete") },
    ],
  }))

  return (
    <box height="100%" paddingX={2} paddingY={1} gap={1}>
      <text fg={ctx.theme.text.base} flexShrink={0}><b>Project config</b></text>
      <scrollbox ref={scroll} focused={props.panel.focused} flexGrow={1} minHeight={0} scrollX={false}>
        <Show when={config()} fallback={
          <text fg={ctx.theme.text.muted}>{config() === null ? "Project config unavailable." : "Loading project config…"}</text>
        }>
          <text fg={ctx.theme.syntax.punctuation} flexShrink={0}>{entries().length ? "{" : "{}"}</text>
          <For each={entries().map((entry) => entry.key)}>
            {(key, i) => {
              const content = createMemo(() => {
                const json = entries()[i()].json.replaceAll("\n", "\n  ")
                return highlight(`  ${JSON.stringify(key)}: ${json}${i() < entries().length - 1 ? "," : ""}`, ctx.theme.syntax)
              })
              return (
                <box id={`config-${i()}`} flexShrink={0} onMouseDown={() => setCursor(key)}
                  backgroundColor={selected() === key ? ctx.theme.background.raised.high : undefined}>
                  <text wrapMode="char">
                    <For each={content()}>{(part) => <span style={{ fg: part.fg }}>{part.text}</span>}</For>
                  </text>
                </box>
              )
            }}
          </For>
          <Show when={entries().length}><text fg={ctx.theme.syntax.punctuation} flexShrink={0}>{"}"}</text></Show>
        </Show>
      </scrollbox>
      <text fg={ctx.theme.text.muted} flexShrink={0} wrapMode="word">
        ↑/↓ select   j/k scroll   a add   e edit   d delete   {props.panel.presentation === "panel" ? "f fullscreen   " : ""}q close
      </text>
    </box>
  )
}
