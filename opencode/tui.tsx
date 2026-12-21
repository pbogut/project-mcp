import { Plugin, usePlugin } from "@opencode/plugin/tui"
import { createEffect, createMemo, createSignal, onCleanup, Show } from "solid-js"
import { preview, watchOverview } from "./overview"
import type { Overview } from "./rpc"

function Sidebar(props: { sessionID: string }) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(props.sessionID)?.location.directory)
  const [plan, setPlan] = createSignal<Overview>()

  createEffect(() => {
    const cwd = directory()
    setPlan(undefined)
    if (cwd) onCleanup(watchOverview(ctx, props.sessionID, cwd, setPlan))
  })

  return (
    <Show when={plan()}>
      {(current) => (
        <box flexShrink={0}>
          <box flexDirection="row" justifyContent="space-between">
            <text fg={ctx.theme.text.base}>
              <b>Plan</b>
            </text>
            <text fg={ctx.theme.text.muted}>r{current().revision}</text>
          </box>
          <Show when={current().name}>
            {(name) => <text fg={ctx.theme.text.base} wrapMode="none" truncate>{name()}</text>}
          </Show>
          <text fg={ctx.theme.text.muted} maxHeight={4} wrapMode="word" truncate>
            {preview(current().overview)}
          </text>
        </box>
      )}
    </Show>
  )
}

export default Plugin.define({
  id: "plan-mcp.tui",
  setup(ctx) {
    return ctx.ui.slot({
      prepend: "sidebar.content",
      render: (input) => <Sidebar sessionID={input.sessionID} />,
    })
  },
})
