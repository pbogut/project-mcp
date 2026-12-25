import { Plugin, usePlugin } from "@opencode/plugin/tui"
import type { PanelInput } from "@opencode/plugin/tui/context"
import { SyntaxStyle, type ScrollBoxRenderable } from "@opentui/core"
import { createEffect, createMemo, createSignal, onCleanup, Show } from "solid-js"
import { preview, watchPlan, type PlanState } from "./plan"

const panelName = "document-mcp.plan"

function usePlan(sessionID: () => string, details: boolean) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(sessionID())?.location.directory)
  const [plan, setPlan] = createSignal<PlanState>()

  createEffect(() => {
    const cwd = directory()
    setPlan(undefined)
    if (cwd) onCleanup(watchPlan(ctx, sessionID(), cwd, details, setPlan))
  })
  return plan
}

function Sidebar(props: { sessionID: string }) {
  const ctx = usePlugin()
  const plan = usePlan(() => props.sessionID, false)

  return (
    <Show when={plan()?.overview}>
      {(overview) => (
        <box flexShrink={0}>
          <box flexDirection="row" justifyContent="space-between">
            <text fg={ctx.theme.text.base} onMouseDown={() => ctx.ui.panel.open(panelName)}>
              <b>Plan</b>
              <span style={{ fg: ctx.theme.text.faint }}>  /plan</span>
            </text>
            <text fg={ctx.theme.text.muted}>r{plan()?.revision}</text>
          </box>
          <Show when={plan()?.name}>
            {(name) => <text fg={ctx.theme.text.base} wrapMode="none" truncate>{name()}</text>}
          </Show>
          <text fg={ctx.theme.text.muted} maxHeight={4} wrapMode="word" truncate>
            {preview(overview())}
          </text>
        </box>
      )}
    </Show>
  )
}

function PlanPanel(props: { panel: PanelInput }) {
  const ctx = usePlugin()
  const plan = usePlan(() => props.panel.sessionID, true)
  const syntax = createMemo(() => {
    const { text, markdown } = ctx.theme
    const style = SyntaxStyle.fromTheme([
      { scope: ["default"], style: { foreground: text.base } },
      {
        scope: ["markup.heading", ...[1, 2, 3, 4, 5, 6].map((level) => `markup.heading.${level}`)],
        style: { foreground: markdown.heading, bold: true },
      },
      { scope: ["markup.bold", "markup.strong"], style: { foreground: markdown.strong, bold: true } },
      { scope: ["markup.italic"], style: { foreground: markdown.emphasis, italic: true } },
      { scope: ["markup.raw.inline", "markup.raw.block"], style: { foreground: markdown.code } },
      { scope: ["markup.link.url", "markup.link.label"], style: { foreground: markdown.link, underline: true } },
      { scope: ["markup.list.checked"], style: { foreground: text.feedback.success.base } },
    ], ctx.renderer.nativeScene)
    onCleanup(() => void ctx.renderer.idle().then(() => style.destroy()))
    return style
  })
  let scroll!: ScrollBoxRenderable
  ctx.keymap.layer(() => ({
    commands: [
      { bind: "escape", run: props.panel.close },
      { bind: "q", run: props.panel.close },
      { bind: "f", run: props.panel.toggleFullscreen },
      { bind: "j", run: () => scroll.scrollBy(1) },
      { bind: "k", run: () => scroll.scrollBy(-1) },
    ],
  }))

  return (
    <box height="100%" paddingX={2} paddingY={1} gap={1}>
      <box flexDirection="row" gap={1} flexShrink={0}>
        <text fg={ctx.theme.text.base}><b>Plan</b></text>
        <text fg={ctx.theme.text.muted} flexGrow={1} wrapMode="none" truncate>{plan()?.branch}</text>
        <Show when={plan()?.overview}>
          <text fg={ctx.theme.text.muted}>r{plan()?.revision}</text>
        </Show>
      </box>
      <scrollbox ref={scroll} focused={props.panel.focused} flexGrow={1} minHeight={0} scrollX={false}>
        <Show
          when={plan()}
          fallback={<text fg={ctx.theme.text.muted}>{plan() === null ? "Plan unavailable." : "Loading plan…"}</text>}
        >
          {(current) => (
            <box gap={1} flexShrink={0}>
              <Show when={current().name}>
                {(name) => <text fg={ctx.theme.text.base}><b>{name()}</b></text>}
              </Show>
              <text fg={ctx.theme.text.base} wrapMode="word">
                {current().overview ?? (current().name ? "No saved plan for this task." : "No active plan on this branch.")}
              </text>
              <Show when={current().details}>
                {(notes) => <markdown content={notes()} fg={ctx.theme.text.base} syntaxStyle={syntax()} conceal />}
              </Show>
            </box>
          )}
        </Show>
      </scrollbox>
      <text fg={ctx.theme.text.muted} flexShrink={0}>
        {props.panel.presentation === "panel" ? "↑/↓ scroll   f fullscreen   esc close" : "↑/↓ scroll   esc close"}
      </text>
    </box>
  )
}

export default Plugin.define({
  id: "document-mcp.tui",
  setup(ctx) {
    ctx.keymap.layer(() => ({
      mode: "global",
      commands: [{
        id: panelName,
        title: "Show branch plan",
        palette: true,
        slash: { name: "plan" },
        enabled: () => ctx.ui.router.current().type === "session",
        run: () => { ctx.ui.panel.open(panelName) },
      }],
    }))
    const sidebar = ctx.ui.slot({
      prepend: "sidebar.content",
      render: (input) => <Sidebar sessionID={input.sessionID} />,
    })
    const panel = ctx.ui.slot({
      append: "session.panel",
      render: (input) => (
        <Show when={input.name === panelName}>
          <PlanPanel panel={input} />
        </Show>
      ),
    })
    return () => {
      sidebar()
      panel()
    }
  },
})
