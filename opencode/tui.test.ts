import { expect, mock, test } from "bun:test"
import type { Plugin } from "@opencode/plugin/tui"
import type { KeymapLayer, PanelInput, SlotClaim } from "@opencode/plugin/tui/context"
import { ensureSolidTransformPlugin } from "@opentui/solid/bun-plugin"
import type { DocumentIndex } from "./rpc"

ensureSolidTransformPlugin()
const { testRender } = await import("@opentui/solid")
const { PluginContextProvider } = await import("@opencode/plugin/tui")
const { default: plugin } = await import("./tui")

const index = {
  branch: "checkout", task: "task-id",
  documents: [
    { key: "api", revision: 1, overview: "API notes" },
    { key: "report", revision: 2, overview: "Fix\ntaxes" },
    ...Array.from({ length: 20 }, (_, i) => ({ key: `note-${i}`, revision: 1, overview: "Other" })),
  ],
}

async function viewer() {
  let render!: SlotClaim<"session.panel">["render"]
  let refresh!: () => Promise<void>
  let layer!: KeymapLayer
  const first = Promise.withResolvers<{ index: DocumentIndex }>()
  const rpc = {
    events: {
      on(name: string, handler: typeof refresh) {
        if (name === "documentsUpdated") refresh = handler
        return () => {}
      },
    },
    listDocuments: mock(async () => ({ index: structuredClone(index) })).mockReturnValueOnce(first.promise),
    readDocument: mock(async () => ({ details: "## Findings" })),
  }
  const panel: PanelInput = {
    name: "", sessionID: "ses_test", width: 70, presentation: "panel", focused: true,
    close() {}, focus() {}, toggleFullscreen() {},
  }
  const ctx = {
    client: { rpc: () => rpc },
    data: { listen: () => () => {}, session: { get: () => ({ location: { directory: "/checkout" } }) } },
    theme: { text: { feedback: { success: {} } }, markdown: {} },
    keymap: {
      layer(fn: () => KeymapLayer) {
        layer = fn()
        layer.commands?.find((c) => c.slash?.name === "documents")?.run()
      },
    },
    ui: {
      panel: { open: (name: string) => Object.assign(panel, { name }) },
      slot(claim: SlotClaim) {
        if (claim.append === "session.panel") render = claim.render
        return () => {}
      },
    },
  } as unknown as Plugin.Context
  await plugin.setup(ctx)
  const ui = await testRender(() => PluginContextProvider({
    value: ctx,
    get children() { return render(panel) },
  }), { width: panel.width, height: 18 })
  Object.assign(ctx, { renderer: ui.renderer })
  await ui.flush()
  const down = () => layer.commands?.find((c) => c.bind === "down")?.run()
  return { ui, load: () => first.resolve({ index }), refresh, rpc, down }
}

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
    changed.documents.unshift(...["a", "b", "c"].map((key) => ({ key, revision: 1, overview: "New" })))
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
