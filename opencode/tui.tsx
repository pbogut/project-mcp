import { Plugin, usePlugin } from "@opencode/plugin/tui"
import type { PanelInput } from "@opencode/plugin/tui/context"
import { SyntaxStyle, type ScrollBoxRenderable } from "@opentui/core"
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js"
import { preview, readDocument, watchDocumentKeys, watchDocuments, watchPlan, type PlanState, type ReadState } from "./plan"
import type { DocumentIndex, DocumentTarget, SidebarEntry } from "./rpc"
import { configCommand, ConfigPanel, configPanelName } from "./config"

const panelName = "project-mcp.plan"
const documentsPanel = "project-mcp.documents"

function documentTitle(key: string) {
  return key === "decisions" ? "Decisions" : key
}

function Sidebar(props: { sessionID: string; openDocument: (target: DocumentTarget) => void }) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(props.sessionID)?.location.directory)
  const [entries, setEntries] = createSignal<ReadState<SidebarEntry[]>>()
  const [expanded, setExpanded] = createSignal(true)

  createEffect(() => {
    const cwd = directory()
    setEntries(undefined)
    if (cwd) onCleanup(watchDocumentKeys(ctx, props.sessionID, cwd, setEntries))
  })

  return (
    <Show when={entries()}>
      {(rows) => (
        <box flexShrink={0}>
          <text fg={ctx.theme.text.base} onMouseDown={() => setExpanded((open) => !open)}>
            <b>{expanded() ? "▼" : "▶"} Documents</b>
            <Show when={!expanded()}>
              <span style={{ fg: ctx.theme.text.muted }}> ({rows().length})</span>
            </Show>
          </text>
          <Show when={expanded()}>
            <For each={rows()}>
              {(row) => (
                <text fg={ctx.theme.text.base} wrapMode="none" truncate
                  onMouseDown={() => {
                    if ("id" in row) props.openDocument(row)
                    else ctx.ui.panel.open(panelName)
                  }}>
                  <span style={{ fg: ctx.theme.text.muted }}>• </span>
                  {row.key.charAt(0).toUpperCase() + row.key.slice(1).replaceAll("-", " ")}
                </text>
              )}
            </For>
          </Show>
        </box>
      )}
    </Show>
  )
}

function PlanPanel(props: { panel: PanelInput }) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(props.panel.sessionID)?.location.directory)
  const [plan, setPlan] = createSignal<PlanState>()
  createEffect(() => {
    const cwd = directory()
    setPlan(undefined)
    if (cwd) onCleanup(watchPlan(ctx, props.panel.sessionID, cwd, true, setPlan))
  })
  return <MarkdownPanel panel={props.panel} title="Plan" content={plan()} />
}

function MarkdownPanel(props: { panel: PanelInput; title: string; content: PlanState; back?: () => void }) {
  const ctx = usePlugin()
  const label = props.back ? "Document" : "Plan"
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
      { bind: "escape", run: props.back ?? props.panel.close },
      { bind: "q", run: props.panel.close },
      { bind: "f", run: props.panel.toggleFullscreen },
      { bind: "j", run: () => scroll.scrollBy(1) },
      { bind: "k", run: () => scroll.scrollBy(-1) },
    ],
  }))

  return (
    <box height="100%" paddingX={2} paddingY={1} gap={1}>
      <box flexDirection="row" gap={1} flexShrink={0}>
        <text fg={ctx.theme.text.base} wrapMode="none" truncate><b>{props.title}</b></text>
        <text fg={ctx.theme.text.muted} flexGrow={1} wrapMode="none" truncate>{props.content?.branch}</text>
        <Show when={props.content?.overview}>
          <text fg={ctx.theme.text.muted} flexShrink={0}>r{props.content?.revision}</text>
        </Show>
      </box>
      <scrollbox ref={scroll} focused={props.panel.focused} flexGrow={1} minHeight={0} scrollX={false}>
        <Show
          when={props.content}
          fallback={<text fg={ctx.theme.text.muted}>
            {props.content === null ? `${label} unavailable.` : `Loading ${label.toLowerCase()}…`}
          </text>}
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
        ↑/↓ scroll   {props.panel.presentation === "panel" ? "f fullscreen   " : ""}
        {props.back ? "esc list   q close" : "esc close"}
      </text>
    </box>
  )
}

function DocumentsPanel(props: { panel: PanelInput; target?: DocumentTarget; clearTarget: () => void }) {
  const ctx = usePlugin()
  const directory = createMemo(() => ctx.data.session.get(props.panel.sessionID)?.location.directory)
  const [index, setIndex] = createSignal<ReadState<DocumentIndex>>()
  const [key, setKey] = createSignal<string>()
  const [content, setContent] = createSignal<PlanState>()
  const [query, setQuery] = createSignal("")
  let lastKey: string | undefined
  let consumed: DocumentTarget | undefined

  function reset() {
    lastKey = undefined
    setQuery("")
    setKey(undefined)
  }

  createEffect(() => {
    const cwd = directory()
    // Each click starts with a fresh index, even if the viewer was already open.
    const target = props.target
    setIndex(undefined)
    reset()
    if (!cwd) return
    let task: string | undefined
    onCleanup(watchDocuments(ctx, props.panel.sessionID, cwd, (next) => {
      if (task !== undefined && next?.task !== task) reset()
      task = next?.task
      setIndex(next)
      // Loading can repeat, and changing directories restarts the watcher.
      if (!target || target === consumed || next === undefined) return
      consumed = target
      if (!next || target.revision <= next.archiveRevision) return
      const entry = next.documents.find((doc) => doc.id === target.id)
      if (entry && entry.revision >= target.revision) setKey(entry.key)
    }))
  })
  onCleanup(props.clearTarget)

  createEffect(() => {
    const current = index()
    const entry = current?.documents.find((doc) => doc.key === key())
    if (!current || !entry) {
      setContent(undefined)
      setKey(undefined)
      return
    }
    let active = true
    onCleanup(() => { active = false })
    const { task, branch, name } = current
    const { key: selected, revision, overview } = entry
    lastKey = selected
    void readDocument(ctx, props.panel.sessionID, directory()!, { task, key: selected, revision }).then((details) => {
      if (active) setContent(details === undefined ? null : { branch, name, revision, overview, details })
    })
  })

  return (
    <Show when={key()} fallback={
      <DocumentList panel={props.panel} index={index()} query={query()} search={setQuery} open={setKey} initialKey={lastKey} />
    }>
      {(selected) => (
        <MarkdownPanel panel={props.panel} title={documentTitle(selected())} content={content()} back={() => setKey(undefined)} />
      )}
    </Show>
  )
}

function DocumentList(props: {
  panel: PanelInput
  index: ReadState<DocumentIndex>
  initialKey?: string
  query: string
  search: (value: string) => void
  open: (key: string) => void
}) {
  const ctx = usePlugin()
  const [cursor, setCursor] = createSignal(props.initialKey)
  const normalize = (text: string) => text.replace(/\s+/g, " ").trim().toLowerCase()
  const rows = createMemo(() => {
    const query = normalize(props.query)
    return props.index?.documents.filter((doc) =>
      normalize(doc.key).includes(query) || normalize(doc.overview).includes(query)
    ) ?? []
  })
  const position = createMemo(() => Math.max(0, rows().findIndex((doc) => doc.key === cursor())))
  const selectedKey = createMemo(() => rows()[position()]?.key)
  let scroll!: ScrollBoxRenderable
  // An unchanged refresh must leave a manually scrolled viewport alone.
  createEffect(on([selectedKey, position, () => props.query], ([key]) => {
    if (key) scroll.scrollChildIntoView(`document-${key}`)
  }))
  function emptyMessage() {
    if (props.index === undefined) return "Loading documents…"
    if (props.index === null) return "Documents unavailable."
    return props.index.documents.length ? "No matches." : "No documents for this task."
  }
  function move(delta: number) {
    const row = rows()[position() + delta]
    if (row) setCursor(row.key)
  }
  ctx.keymap.layer(() => ({
    commands: [
      { bind: "escape", run: props.panel.close },
      { bind: "up", run: () => move(-1) },
      { bind: "down", run: () => move(1) },
    ],
  }))

  return (
    <box height="100%" paddingX={2} paddingY={1} gap={1}>
      <box flexDirection="row" gap={1} flexShrink={0}>
        <text fg={ctx.theme.text.base}><b>Documents</b></text>
        <text fg={ctx.theme.text.muted} wrapMode="none" truncate>{props.index?.branch} {props.index?.name}</text>
      </box>
      <input focused={props.panel.focused} value={props.query} placeholder="Search documents"
        focusedTextColor={ctx.theme.text.base} placeholderColor={ctx.theme.text.muted}
        onInput={(value) => { setCursor(undefined); props.search(value) }}
        onSubmit={() => {
          const row = rows()[position()]
          if (row) props.open(row.key)
        }}
      />
      <scrollbox ref={scroll} flexGrow={1} minHeight={0} scrollX={false}>
        <For each={rows()} fallback={<text fg={ctx.theme.text.muted}>{emptyMessage()}</text>}>
          {(doc, i) => {
            const active = () => i() === position()
            return (
              <box id={`document-${doc.key}`} flexShrink={0} paddingBottom={1} onMouseDown={() => props.open(doc.key)}>
                <box flexDirection="row" gap={1}>
                  <text fg={ctx.theme.text.base} flexGrow={1} wrapMode="none" truncate>
                    {active() ? "› " : "  "}<b>{documentTitle(doc.key)}</b>
                  </text>
                  <text fg={ctx.theme.text.muted} flexShrink={0}>r{doc.revision}</text>
                </box>
                <text fg={ctx.theme.text.muted} maxHeight={2} wrapMode="word" truncate>{preview(doc.overview)}</text>
              </box>
            )
          }}
        </For>
      </scrollbox>
      <text fg={ctx.theme.text.muted} flexShrink={0}>↑/↓ select   enter open   esc close</text>
    </box>
  )
}

export default Plugin.define({
  id: "project-mcp.tui",
  setup(ctx) {
    const [target, setTarget] = createSignal<DocumentTarget & { sessionID: string }>()
    const command = (id: string, name: string, title: string) => ({
      id, title,
      palette: true as const,
      slash: { name },
      enabled: () => ctx.ui.router.current().type === "session",
      run: () => { setTarget(undefined); ctx.ui.panel.open(id) },
    })
    ctx.keymap.layer(() => ({
      mode: "global",
      commands: [
        command(panelName, "plan", "Show branch plan"),
        command(documentsPanel, "documents", "Show task documents"),
        configCommand(ctx),
      ],
    }))
    const sidebar = ctx.ui.slot({
      append: "sidebar.content",
      render: (input) => (
        <Sidebar sessionID={input.sessionID} openDocument={(document) => {
          setTarget({ ...document, sessionID: input.sessionID })
          if (!ctx.ui.panel.open(documentsPanel)) setTarget(undefined)
        }} />
      ),
    })
    const panel = ctx.ui.slot({
      append: "session.panel",
      render: (input) => (
        <>
          <Show when={input.name === panelName}>
            <PlanPanel panel={input} />
          </Show>
          <Show when={input.name === documentsPanel}>
            <DocumentsPanel panel={input}
              target={target()?.sessionID === input.sessionID ? target() : undefined}
              clearTarget={() => setTarget(undefined)}
            />
          </Show>
          <Show when={input.name === configPanelName}>
            <ConfigPanel panel={input} />
          </Show>
        </>
      ),
    })
    return () => {
      sidebar()
      panel()
    }
  },
})
