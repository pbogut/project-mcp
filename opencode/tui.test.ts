import { expect, mock, test } from "bun:test"
import type { Plugin } from "@opencode/plugin/tui"
import type { DialogPromptOptions, KeymapCommand, KeymapLayer, PanelInput, SlotClaim } from "@opencode/plugin/tui/context"
import { RGBA } from "@opentui/core"
import { ensureSolidTransformPlugin } from "@opentui/solid/bun-plugin"
import type { ConfigSnapshot, DocumentIndex, SidebarEntry } from "./rpc"

ensureSolidTransformPlugin()
const { testRender } = await import("@opentui/solid")
const { createSignal } = await import("solid-js")
const { PluginContextProvider } = await import("@opencode/plugin/tui")
const { default: plugin } = await import("./tui")
const { configCommand } = await import("./config")

const index = {
  branch: "checkout", task: "task-id", archiveRevision: 0,
  documents: [
    { key: "api", revision: 1, overview: "API notes" },
    { key: "report", revision: 2, overview: "Fix\ntaxes" },
    ...Array.from({ length: 20 }, (_, i) => ({ key: `note-${i}`, revision: 1, overview: "Other" })),
  ].map((doc) => ({ ...doc, id: `id-${doc.key}` })),
}

test("the sidebar shows names when expanded and a live count only when collapsed", async () => {
  let render!: SlotClaim<"sidebar.content">["render"]
  const events = new Map<string, () => Promise<void>>()
  const report = { key: "implementation-report", id: "report-id", revision: 1 }
  const documentKeys = mock(async (): Promise<{ entries?: SidebarEntry[] }> => ({ entries: [{ key: "plan" }, report] }))
  const rpc = {
    documentKeys,
    events: {
      on(name: string, handler: () => Promise<void>) {
        events.set(name, handler)
        return () => events.delete(name)
      },
    },
  }
  const open = mock((_name: string) => true)
  const muted = RGBA.fromHex("#828bb8")
  const ctx = {
    client: { rpc: () => rpc },
    data: { listen: () => () => {}, session: { get: () => ({ location: { directory: "/checkout" } }) } },
    theme: { text: { muted } },
    keymap: { layer() {} },
    ui: {
      panel: { open },
      slot(claim: SlotClaim) {
        if (claim.append === "sidebar.content") render = claim.render
        return () => {}
      },
    },
  } as unknown as Plugin.Context
  await plugin.setup(ctx)
  const ui = await testRender(() => PluginContextProvider({
    value: ctx,
    get children() { return render({ sessionID: "ses_test" }) },
  }), { width: 35, height: 6 })
  try {
    const frame = await ui.waitForFrame((frame) => frame.includes("Implementation report"))
    expect(documentKeys).toHaveBeenCalledWith({ sessionID: "ses_test" }, { location: { directory: "/checkout" } })
    expect(frame.trim().split("\n").map((s) => s.trim())).toEqual(["▼ Documents", "• Plan", "• Implementation report"])
    await ui.mockMouse.click(3, 1)
    expect(open).toHaveBeenCalledWith("project-mcp.plan")
    await ui.mockMouse.click(3, 0)
    await ui.waitForFrame((frame) => frame.includes("▶ Documents (2)") && !frame.includes("Plan"))
    const count = ui.captureSpans().lines[0].spans.find((span) => span.text.includes("(2)"))
    expect(count?.fg.equals(muted)).toBe(true)
    documentKeys.mockResolvedValueOnce({ entries: [report] })
    await events.get("updated")!()
    await ui.waitForFrame((frame) => frame.includes("▶ Documents (1)") && !frame.includes("report"))
    await ui.mockMouse.click(3, 0)
    await ui.waitForFrame((frame) => frame.includes("Implementation report") && !frame.includes("Plan"))
    documentKeys.mockResolvedValueOnce({ entries: [
      { key: "plan" }, ...["Plan", "api-notes", "api notes"].map((key) => ({ key, id: key, revision: 1 })),
    ] })
    await events.get("documentsUpdated")!()
    const duplicates = await ui.waitForFrame((frame) => frame.includes("Api notes"))
    expect(duplicates.match(/• Plan/g)).toHaveLength(2)
    expect(duplicates.match(/• Api notes/g)).toHaveLength(2)
    documentKeys.mockResolvedValueOnce({ entries: [] })
    await events.get("documentsUpdated")!()
    await ui.waitForFrame((frame) => frame.trim() === "▼ Documents")
    await ui.mockMouse.click(3, 0)
    await ui.waitForFrame((frame) => frame.trim() === "▶ Documents (0)")
    documentKeys.mockResolvedValueOnce({})
    await events.get("updated")!()
    await ui.waitForFrame((frame) => !frame.trim())
  } finally {
    await ui.dispose()
  }
  expect(events.size).toBe(0)
})

async function viewer(command = "documents", sidebar?: SidebarEntry[]) {
  let render!: SlotClaim<"session.panel">["render"]
  let renderSidebar!: SlotClaim<"sidebar.content">["render"]
  let refresh!: () => Promise<void>
  let layer!: KeymapLayer
  let slash!: KeymapCommand
  const prompt = mock(async (_options: DialogPromptOptions): Promise<string | undefined> => undefined)
  const confirm = mock(async () => false)
  const toast = mock(() => {})
  const config: ConfigSnapshot = { remote: "repo", entries: [] }
  const first = Promise.withResolvers<{ index: DocumentIndex }>()
  const rpc = {
    documentKeys: mock(async () => ({ entries: sidebar })),
    events: {
      on(name: string, handler: typeof refresh) {
        if (name === (command === "documents" ? "documentsUpdated" : "configUpdated")) refresh = handler
        return () => {}
      },
    },
    listDocuments: mock(async () => ({ index: structuredClone(index) })).mockReturnValueOnce(first.promise),
    readDocument: mock(async () => ({ details: "## Findings" })),
    readConfig: mock(async (): Promise<{ config?: ConfigSnapshot }> => ({ config: structuredClone(config) })),
    writeConfig: mock(async () => ({ saved: true })),
  }
  const [name, setName] = createSignal("")
  const [directory, setDirectory] = createSignal("/checkout")
  let changed!: (event: unknown) => void
  const panel: PanelInput = {
    get name() { return name() }, sessionID: "ses_test", width: 70, presentation: "panel", focused: true,
    close: mock(() => {}), focus() {}, toggleFullscreen: mock(() => {}),
  }
  const color = RGBA.fromHex("#bbbbbb")
  const ctx = {
    client: { rpc: () => rpc },
    data: {
      listen(handler: typeof changed) { changed = handler; return () => {} },
      session: { get: () => ({ location: { directory: directory() } }) },
    },
    theme: {
      text: { feedback: { success: {} } }, markdown: {},
      syntax: { punctuation: color, keyword: color, string: color, number: color, variable: color },
      background: { raised: { high: RGBA.fromHex("#292929") } },
    },
    keymap: {
      layer(fn: () => KeymapLayer) {
        layer = fn()
        const found = layer.commands?.find((c) => c.slash?.name === command)
        if (found) {
          slash = found
          if (!sidebar) found.run()
        }
      },
    },
    ui: {
      dialog: { prompt, confirm },
      toast: { show: toast },
      router: { current: () => ({ type: "session", sessionID: panel.sessionID }) },
      panel: { open: (id: string) => { setName(id); return true } },
      slot(claim: SlotClaim) {
        if (claim.append === "session.panel") render = claim.render
        if (claim.append === "sidebar.content") renderSidebar = claim.render
        return () => {}
      },
    },
  } as unknown as Plugin.Context
  await plugin.setup(ctx)
  const ui = await testRender(() => PluginContextProvider({
    value: ctx,
    get children() { return sidebar ? [renderSidebar(panel), render(panel)] : render(panel) },
  }), { width: panel.width, height: 18 })
  Object.assign(ctx, { renderer: ui.renderer })
  await ui.flush()
  const press = (key: string) => layer.commands?.find((c) => c.bind === key)?.run()
  const statusChanged = () => changed({
    details: { type: "mcp.status.changed", location: { directory: directory() }, data: { server: "project" } },
  })
  return {
    ui, load: (firstIndex = index) => first.resolve({ index: firstIndex }), refresh: () => refresh(),
    setDirectory, statusChanged, rpc, down: () => press("down"), press, config, slash, prompt, confirm, toast, panel,
  }
}

test("sidebar clicks open the selected revision, switch documents and return to the chooser", async () => {
  const { ui, rpc, panel, load, press, refresh } = await viewer("documents", [
    { key: "api", id: "id-api", revision: 1 }, { key: "report", id: "id-report", revision: 1 },
  ])
  try {
    await ui.waitForFrame((frame) => frame.includes("• Report"))
    await ui.mockMouse.click(3, 2)
    expect(panel.name).toBe("project-mcp.documents")
    expect(rpc.readDocument).not.toHaveBeenCalled()
    load()
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    expect(rpc.readDocument).toHaveBeenLastCalledWith(
      { sessionID: "ses_test", task: "task-id", key: "report", revision: 2 },
      { location: { directory: "/checkout" } },
    )
    await press("escape")
    await ui.waitForFrame((frame) => frame.includes("› report"))
    await refresh()
    expect(rpc.listDocuments).toHaveBeenCalledTimes(2)
    expect(rpc.readDocument).toHaveBeenCalledTimes(1)
    await ui.mockMouse.click(3, 1)
    await ui.waitForFrame((frame) => frame.includes("API notes") && frame.includes("Findings"))
    await ui.mockMouse.click(3, 2)
    await ui.waitForFrame((frame) => frame.includes("taxes") && frame.includes("Findings"))
    expect(rpc.readDocument).toHaveBeenCalledTimes(3)
  } finally {
    await ui.dispose()
  }
})

test("Decisions opens in the existing document viewer and returns to the list", async () => {
  const entry = { key: "decisions", id: "id-decisions", revision: 1 }
  const { ui, rpc, panel, load, press } = await viewer("documents", [{ key: "plan" }, entry])
  try {
    await ui.waitForFrame((frame) => frame.includes("• Decisions"))
    await ui.mockMouse.click(3, 2)
    expect(panel.name).toBe("project-mcp.documents")
    load({ ...index, documents: [{ ...entry, overview: "Task decisions" }] })
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    expect(rpc.readDocument).toHaveBeenCalledWith(
      { sessionID: "ses_test", task: index.task, key: "decisions", revision: 1 },
      { location: { directory: "/checkout" } },
    )
    await press("escape")
    await ui.waitForFrame((frame) => frame.includes("› Decisions"))
  } finally {
    await ui.dispose()
  }
})

test("a sidebar click refreshes an older viewer index before selecting a newly added document", async () => {
  const { ui, rpc, load, slash } = await viewer("documents", [{ key: "report", id: "id-report", revision: 2 }])
  try {
    await slash.run()
    load({ ...index, documents: [index.documents[0]] })
    await ui.waitForFrame((frame) => frame.includes("API notes") && frame.includes("• Report"))
    await ui.mockMouse.click(3, 1)
    await ui.waitForFrame((frame) => frame.includes("taxes") && frame.includes("Findings"))
    expect(rpc.listDocuments).toHaveBeenCalledTimes(2)
  } finally {
    await ui.dispose()
  }
})

test("a click survives a status refresh during loading and is consumed once across directory changes", async () => {
  const { ui, rpc, load, press, statusChanged, setDirectory } = await viewer("documents", [
    { key: "report", id: "id-report", revision: 2 },
  ])
  try {
    await ui.waitForFrame((frame) => frame.includes("• Report"))
    await ui.mockMouse.click(3, 1)
    statusChanged()
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    load()
    await press("escape")
    await ui.waitForFrame((frame) => frame.includes("› report"))
    setDirectory("/checkout/subdir")
    await ui.flush()
    expect(ui.captureCharFrame()).toContain("Search documents")
    expect(rpc.readDocument).toHaveBeenCalledTimes(1)
    await ui.mockMouse.click(3, 1)
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    expect(rpc.readDocument).toHaveBeenCalledTimes(2)
  } finally {
    await ui.dispose()
  }
})

test.each([
  { id: "old-report", archiveRevision: 0 },
  { id: "id-report", archiveRevision: 2 },
])("a sidebar click cannot follow a key into another or recreated task: %j", async ({ id, archiveRevision }) => {
  const { ui, rpc, load } = await viewer("documents", [{ key: "report", id, revision: 1 }])
  try {
    await ui.waitForFrame((frame) => frame.includes("• Report"))
    await ui.mockMouse.click(3, 1)
    load({ ...index, archiveRevision, documents: index.documents.map((doc) => ({ ...doc, revision: 3 })) })
    await ui.waitForFrame((frame) => frame.includes("API notes"))
    expect(rpc.readDocument).not.toHaveBeenCalled()
  } finally {
    await ui.dispose()
  }
})

test("project-config consumes home prompt input locally without opening a panel or writing", async () => {
  const show = mock(() => {})
  const command = configCommand({
    ui: { router: { current: () => ({ type: "home" }) }, toast: { show } },
  } as unknown as Plugin.Context)
  expect(command.enabled).toBeUndefined()
  await command.run()
  await command.run("set a value")
  expect(show).toHaveBeenCalledTimes(2)
  expect(show).toHaveBeenLastCalledWith({ variant: "info", message: "Open a session to use /project-config." })
})

test("project-config accepts direct set and unset, preserving raw input and quoted keys", async () => {
  const { ui, slash, rpc, toast } = await viewer("project-config")
  try {
    expect(slash.slash?.arguments).toBe(true)
    const location = { location: { directory: "/checkout" } }
    const value = '{"x": [184467440737095516161, "a b"]}'
    await slash.run(`set "a b" ${value}`)
    expect(rpc.writeConfig).toHaveBeenLastCalledWith({ sessionID: "ses_test", action: "set", key: "a b", value }, location)
    await slash.run("set a.b plain text")
    expect(rpc.writeConfig).toHaveBeenLastCalledWith({ sessionID: "ses_test", action: "set", key: "a.b", value: "plain text" }, location)
    await slash.run("unset a.b")
    expect(rpc.writeConfig).toHaveBeenLastCalledWith({ sessionID: "ses_test", action: "unset", key: "a.b" }, location)
    for (const bad of ["set a", "unset a extra", "set", "unknown"]) await slash.run(bad)
    expect(rpc.writeConfig).toHaveBeenCalledTimes(3)
    expect(toast).toHaveBeenLastCalledWith(expect.objectContaining({ variant: "error" }))
  } finally {
    await ui.dispose()
  }
})

test("project config keeps the selection and scroll position across refreshes", async () => {
  const { ui, config, press, prompt, refresh } = await viewer("project-config")
  try {
    config.entries = Array.from({ length: 30 }, (_, i) => ({ key: `key-${i}`, json: String(i) }))
    await refresh()
    await ui.waitForFrame((frame) => frame.includes('"key-0": 0'))
    for (let i = 0; i < 20; i++) await press("down")
    await ui.waitForFrame((frame) => frame.includes('"key-20": 20'))
    for (let i = 0; i < 5; i++) await press("k")
    await ui.flush()
    const scrolled = ui.captureCharFrame()
    expect(scrolled).not.toContain('"key-20": 20')
    await refresh()
    await ui.flush()
    expect(ui.captureCharFrame()).toBe(scrolled)
    config.entries.shift()
    await refresh()
    await ui.waitForFrame((frame) => frame.includes('"key-20": 20'))
    await press("e")
    expect(prompt.mock.calls.at(-1)?.[0].value).toBe("20")
  } finally {
    await ui.dispose()
  }
})

test("project config renders JSON and supports adding, editing and confirming deletion", async () => {
  const { ui, config, press, prompt, confirm, rpc, refresh, panel } = await viewer("project-config")
  try {
    await ui.waitForFrame((frame) => frame.includes("{}"))
    const location = { location: { directory: "/checkout" } }
    const scope = { sessionID: "ses_test", remote: "repo" }
    expect(rpc.readConfig).toHaveBeenCalledWith({ sessionID: "ses_test" }, location)
    prompt.mockResolvedValueOnce("a.b").mockResolvedValueOnce("null")
    await press("a")
    expect(rpc.writeConfig).toHaveBeenCalledWith({ ...scope, action: "set", key: "a.b", value: "null" }, location)
    config.entries = [{ key: "a.b", json: "null" }, { key: "x", json: "[\n  184467440737095516161\n]" }]
    await refresh()
    const frame = await ui.waitForFrame((frame) => frame.includes('"a.b": null,'))
    expect(frame).toContain('"x": [')
    expect(frame).toContain("184467440737095516161")
    await press("down")
    prompt.mockResolvedValueOnce("plain text")
    await press("e")
    expect(prompt.mock.calls.at(-1)?.[0].value).toBe("[184467440737095516161]")
    expect(rpc.writeConfig).toHaveBeenLastCalledWith({ ...scope, action: "set", key: "x", value: "plain text" }, location)
    await press("d")
    expect(rpc.writeConfig).toHaveBeenCalledTimes(2)
    confirm.mockResolvedValueOnce(true)
    await press("d")
    expect(rpc.writeConfig).toHaveBeenLastCalledWith({ ...scope, action: "unset", key: "x" }, location)
    config.entries.pop()
    await refresh()
    await ui.waitForFrame((frame) => frame.includes('"a.b": null') && !frame.includes('"x"'))
    await press("f")
    await press("q")
    expect(panel.toggleFullscreen).toHaveBeenCalled()
    expect(panel.close).toHaveBeenCalled()
  } finally {
    await ui.dispose()
  }
})

test("a stale editor cannot write into another origin and unavailable reads clear the panel", async () => {
  const { ui, config, press, prompt, rpc, refresh } = await viewer("project-config")
  try {
    config.entries = [{ key: "a", json: "true" }]
    await refresh()
    await ui.waitForFrame((frame) => frame.includes('"a": true'))
    prompt.mockImplementationOnce(async () => {
      config.remote = "other"
      await refresh()
      return "false"
    })
    await press("e")
    rpc.readConfig.mockRejectedValueOnce(new Error("denied"))
    await refresh()
    const frame = await ui.waitForFrame((frame) => frame.includes("Project config unavailable."))
    expect(frame).not.toContain('"a": true')
    await press("a")
    expect(rpc.writeConfig).not.toHaveBeenCalled()
  } finally {
    await ui.dispose()
  }
})

test("search during loading matches the displayed summary and opens the listed revision", async () => {
  const { ui, load, rpc } = await viewer()
  try {
    await ui.mockInput.typeText("fix taxes")
    load()
    await ui.waitForFrame((frame) => frame.includes("Fix taxes"))
    expect(ui.captureCharFrame()).toContain("› report")
    expect(ui.captureCharFrame()).not.toContain("API notes")
    ui.mockInput.pressEnter()
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    expect(rpc.readDocument).toHaveBeenCalledWith(
      { sessionID: "ses_test", task: index.task, key: "report", revision: 2 },
      { location: { directory: "/checkout" } },
    )
  } finally {
    await ui.dispose()
  }
})

test("an unchanged refresh preserves mouse scrolling", async () => {
  const { ui, load, refresh } = await viewer()
  try {
    load()
    await ui.waitForFrame((frame) => frame.includes("API notes"))
    for (let i = 0; i < 6; i++) await ui.mockMouse.scroll(4, 8, "down")
    await ui.flush()
    const scrolled = ui.captureCharFrame()
    expect(scrolled).not.toContain("API notes")
    await refresh()
    await ui.flush()
    expect(ui.captureCharFrame()).toBe(scrolled)
  } finally {
    await ui.dispose()
  }
})

test("inserting documents above the keyboard selection keeps it visible", async () => {
  const { ui, load, rpc, refresh, down } = await viewer()
  try {
    load()
    await ui.waitForFrame((frame) => frame.includes("API notes"))
    down()
    down()
    await ui.waitForFrame((frame) => frame.includes("› note-0"))
    const changed = structuredClone(index)
    changed.documents.unshift(...["a", "b", "c"].map((key) => ({ id: key, key, revision: 1, overview: "New" })))
    rpc.listDocuments.mockResolvedValueOnce({ index: changed })
    await refresh()
    await ui.flush()
    expect(ui.captureCharFrame()).toContain("› note-0")
  } finally {
    await ui.dispose()
  }
})

test("an open document follows new revisions but never follows a key into another task", async () => {
  const { ui, load, refresh, rpc } = await viewer()
  try {
    load()
    await ui.waitForFrame((frame) => frame.includes("API notes"))
    ui.mockInput.pressEnter()
    await ui.waitForFrame((frame) => frame.includes("Findings"))
    const changed = structuredClone(index)
    changed.documents[0].revision++
    rpc.listDocuments.mockResolvedValueOnce({ index: changed })
    rpc.readDocument.mockResolvedValueOnce({ details: "## Corrected" })
    await refresh()
    const updated = await ui.waitForFrame((frame) => frame.includes("Corrected"))
    expect(updated).toContain("r2")
    rpc.listDocuments.mockResolvedValueOnce({ index: { ...index, task: "other", branch: "receipts" } })
    await refresh()
    const list = await ui.waitForFrame((frame) => frame.includes("Documents receipts"))
    expect(list).not.toContain("Corrected")
    expect(rpc.readDocument).toHaveBeenCalledTimes(2)
  } finally {
    await ui.dispose()
  }
})
