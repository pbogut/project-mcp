import { afterAll, beforeAll, expect, mock, test } from "bun:test"
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { delimiter, join } from "node:path"
import type { Plugin } from "@opencode/plugin"
import type { PermissionEvaluation } from "@opencode/plugin/promise/permission"
import type { SessionStep } from "@opencode/plugin/promise/session"
import plugin from "./index"
import type { DocumentIndex, ReadDocumentInput } from "./rpc"

const directory = mkdtempSync(join(tmpdir(), "plan test "))
const path = process.env.PATH
const checkpoint = { type: "compaction", id: "c1", status: "completed" }
const plan = { branch: "checkout", revision: 3, overview: "Verify discounts" }

beforeAll(() => {
  const command = join(directory, "document-mcp")
  writeFileSync(command, `#!/bin/sh
case "$*" in
  "read --session-id ses_test") cat ./result.json ;;
  "read --session-id ses_test --documents") cat ./index.json ;;
  "read --session-id ses_test --details") cat ./details.json ;;
  "documents --session-id ses_test") cat ./documents.json ;;
  "documents --session-id ses_test --key=-notes --revision 2") cat ./document.json ;;
  *) exit 1 ;;
esac
`)
  chmodSync(command, 0o700)
  process.env.PATH = directory + delimiter + path
})

afterAll(() => {
  process.env.PATH = path
  rmSync(directory, { recursive: true })
})

function writeCliResult(value: unknown, indexed: unknown = value) {
  writeFileSync(join(directory, "result.json"), JSON.stringify(value))
  writeFileSync(join(directory, "index.json"), JSON.stringify(indexed))
}

async function setup(status = "connected") {
  let step!: (event: SessionStep) => Promise<void>
  let evaluate!: (event: PermissionEvaluation) => void
  let rpc!: {
    read: (input: { sessionID: string; details?: boolean }) => Promise<unknown>
    listDocuments: (input: { sessionID: string }) => Promise<{ index?: DocumentIndex }>
    readDocument: (input: ReadDocumentInput) => Promise<{ details?: string }>
  }
  let afterTool!: (event: { tool: string; status: string }) => Promise<void>
  const emit = mock(async () => {})
  const history: unknown[] = []
  const assertPermission = mock(async (_input: Omit<PermissionEvaluation, "effect">) => {})
  const sessionID = "ses_test" as SessionStep["sessionID"]
  const ctx = {
    location: { directory },
    rpc: {
      register: async (_rpc: unknown, handlers: typeof rpc) => {
        rpc = handlers
        return { events: { emit } }
      },
    },
    tool: {
      hook(name: string, callback: typeof afterTool) {
        expect(name).toBe("execute.after")
        afterTool = callback
      },
    },
    session: {
      hook(name: string, callback: typeof step) {
        expect(name).toBe("experimental.step")
        step = callback
      },
      context: async () => history,
      get: async () => ({ location: { directory }, agent: "plan" }),
    },
    mcp: { list: async () => ({ data: [{ name: "document", status: { status } }] }) },
    permission: {
      assert: assertPermission,
      hook(name: string, callback: typeof evaluate) {
        expect(name).toBe("evaluate")
        evaluate = callback
      },
    },
  }
  await plugin.setup(ctx as unknown as Plugin.Context)
  async function runStep({ first = true } = {}) {
    const messages: SessionStep["messages"] = []
    await step({ sessionID, first, messages })
    history.push(...messages.map((m) => ({ ...m, type: "synthetic" })))
    return messages
  }
  return { history, assertPermission, runStep, evaluate, ...rpc, afterTool, emit, location: ctx.location }
}

test("the viewer lists all summaries and reads only the selected task, key and revision", async () => {
  const { listDocuments, readDocument, assertPermission, location } = await setup()
  const input = { sessionID: "ses_test" }
  const scope = { remote: "example", branch: "master", name: "shipping", archive_revision: 0 }
  const entry = { key: "-notes", revision: 2, overview: "Verify ".repeat(35) }
  const documents = [entry, ...Array.from({ length: 14 }, (_, i) => ({ ...entry, key: `note-${i}` }))]
  writeFileSync(join(directory, "documents.json"), JSON.stringify({
    ...scope, documents: documents.map((d) => ({ ...d, details: "hidden" })),
  }))
  const { index } = await listDocuments(input)
  expect(index).toEqual({ task: expect.any(String), branch: "master", name: "shipping", documents })
  expect(assertPermission.mock.calls.map(([p]) => p.action)).toEqual(["document_document_list"])
  const selection = { ...input, task: index!.task, key: entry.key, revision: entry.revision }
  const details = "## Findings\n- Fixed"
  const save = (changes = {}) => writeFileSync(join(directory, "document.json"), JSON.stringify({
    ...scope, ...entry, details, ...changes,
  }))
  save()
  expect(await readDocument(selection)).toEqual({ details })
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("document_document_read")
  for (const change of [
    { remote: "other" }, { branch: "main" }, { name: "tax" }, { archive_revision: 1 }, { key: "other" }, { revision: 3 },
  ]) {
    save(change)
    expect(await readDocument(selection)).toEqual({})
  }
  save()
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect(await readDocument(selection)).toEqual({})
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect(await listDocuments(input)).toEqual({})
  location.directory = "/other"
  expect(await readDocument(selection)).toEqual({})
  expect(await listDocuments(input)).toEqual({})
})

test("sidebar reads are scoped to this worktree and omit the remote and details", async () => {
  const { read, assertPermission, location } = await setup()
  writeCliResult({ ...plan, remote: "example", details: "notes" })
  const input = { sessionID: "ses_test" }
  expect(await read(input)).toEqual({ plan })
  const named = { ...plan, branch: "master", name: "receipts" }
  writeCliResult({ ...named, remote: "example", details: "notes" })
  expect(await read(input)).toEqual({ plan: named })
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect(await read(input)).toEqual({})
  writeCliResult({ ...plan, overview: null })
  expect(await read(input)).toEqual({ plan: { ...plan, overview: null } })
  writeCliResult(plan)
  location.directory = "/other"
  expect(await read(input)).toEqual({})
})

test("the full plan uses --details and preserves Markdown without exposing the remote", async () => {
  const { read, assertPermission } = await setup()
  const input = { sessionID: "ses_test", details: true }
  const details = "## Steps\n- [x] Verify taxes\n- [ ] Check receipts"
  writeFileSync(join(directory, "details.json"), JSON.stringify({ ...plan, details, remote: "example" }))
  expect(await read(input)).toEqual({ plan: { ...plan, details } })
  const named = { ...plan, branch: "master", name: "receipts", details }
  writeFileSync(join(directory, "details.json"), JSON.stringify(named))
  expect(await read(input)).toEqual({ plan: named })
  expect(await read({ ...input, sessionID: "ses_other" })).toEqual({})
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect(await read(input)).toEqual({})
})

test("selection, updates and archiving refresh both views without sending plan data", async () => {
  const { afterTool, emit } = await setup()
  await afterTool({ tool: "document_plan_read", status: "completed" })
  for (const tool of ["document_plan_select", "document_plan_update", "document_plan_archive"]) {
    await afterTool({ tool, status: "error" })
    expect(emit).not.toHaveBeenCalled()
    await afterTool({ tool, status: "completed" })
    expect(emit).toHaveBeenCalledWith("updated", {})
    emit.mockClear()
  }
})

test("restore the current overview once per successful checkpoint", async () => {
  const { history, assertPermission, runStep } = await setup()
  history.push({ ...checkpoint, reason: "manual" }, { type: "idle" })
  writeCliResult({ ...plan, details: "private details" })
  const [message] = await runStep()
  expect(assertPermission).toHaveBeenCalledWith({
    sessionID: "ses_test",
    agent: "plan",
    action: "document_plan_read",
    resources: ["*"],
    metadata: { planMcpAutomatic: true },
  })
  expect(message.text).toContain(JSON.stringify(plan))
  expect(message.text).not.toContain("private details")
  expect(message.text).toContain("plan_update")
  expect(await runStep()).toEqual([])
  history.push({ ...checkpoint, id: "c2", reason: "auto" })
  const named = { branch: "master", name: "receipts", revision: 4, overview: plan.overview }
  writeCliResult(named)
  const [restored] = await runStep({ first: false })
  expect(JSON.parse(restored.text.split("\n")[1])).toEqual(named)
})

test("restore a report-only task once, without the body or a request to create a plan", async () => {
  const { history, assertPermission, runStep, afterTool, emit, read } = await setup()
  history.push(checkpoint)
  const task = { branch: "master", name: "shipping", revision: 0, overview: null }
  const report = { key: "implementation-report", revision: 2, overview: "Bypass fixed" }
  const snapshot = { ...task, documents: [{ ...report, details: "private report" }] }
  writeCliResult(task, snapshot)
  const [message] = await runStep()
  expect(assertPermission.mock.calls.map(([input]) => input.action)).toEqual(["document_plan_read", "document_document_list"])
  expect(JSON.parse(message.text.split("\n")[1])).toEqual({ ...task, documents: [report] })
  expect(message.text).toContain("document_read")
  expect(message.text).not.toContain("private report")
  expect(message.text).not.toContain("plan_update")
  expect(await runStep()).toEqual([])
  expect(await read({ sessionID: "ses_test" })).toEqual({ plan: task })
  await afterTool({ tool: "document_document_update", status: "error" })
  expect(emit).not.toHaveBeenCalled()
  await afterTool({ tool: "document_document_update", status: "completed" })
  expect(emit).toHaveBeenCalledWith("documentsUpdated", {})
})

test("denied document listing preserves plan recovery without previewing documents", async () => {
  const { history, assertPermission, runStep, evaluate } = await setup()
  history.push(checkpoint)
  writeCliResult({ ...plan, documents: [{ key: "private", revision: 1, overview: "hidden" }] })
  assertPermission.mockImplementation(async (input) => {
    if (input.action !== "document_document_list") return
    const request: PermissionEvaluation = { ...input, effect: "ask" }
    evaluate(request)
    if (request.effect === "deny") throw new Error("denied")
  })
  const [message] = await runStep()
  expect(JSON.parse(message.text.split("\n")[1])).toEqual(plan)
  const manual: PermissionEvaluation = { ...assertPermission.mock.calls[1][0], metadata: undefined, effect: "ask" }
  evaluate(manual)
  expect(manual.effect).toBe("ask")
})

test("skip ordinary steps, failures and checkpoints already followed by a response", async () => {
  const { history, assertPermission, runStep } = await setup()
  expect(await runStep()).toEqual([])
  history.push({ ...checkpoint, status: "failed" })
  expect(await runStep()).toEqual([])
  history.push(checkpoint, { type: "assistant" })
  expect(await runStep({ first: false })).toEqual([])
  expect(assertPermission).not.toHaveBeenCalled()
})

test("ask skips automatic reads even on an empty branch and still prompts for explicit reads", async () => {
  const { history, assertPermission, runStep, evaluate } = await setup()
  history.push(checkpoint)
  writeCliResult({ ...plan, overview: null })
  let automatic: PermissionEvaluation | undefined
  assertPermission.mockImplementationOnce(async (input) => {
    automatic = { ...input, effect: "ask" }
    evaluate(automatic)
    if (automatic.effect === "deny") throw new Error("denied")
  })
  expect(await runStep()).toEqual([])
  expect(automatic?.effect).toBe("deny")
  const manual: PermissionEvaluation = { ...assertPermission.mock.calls[0][0], metadata: undefined, effect: "ask" }
  evaluate(manual)
  expect(manual.effect).toBe("ask")
})

test("skip disabled servers, denied reads, absent plans and CLI errors", async () => {
  const disabled = await setup("disabled")
  disabled.history.push(checkpoint)
  expect(await disabled.runStep()).toEqual([])
  expect(disabled.assertPermission).not.toHaveBeenCalled()

  const { history, assertPermission, runStep } = await setup()
  history.push(checkpoint)
  writeCliResult(plan)
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect(await runStep()).toEqual([])
  writeCliResult({ ...plan, overview: null })
  expect(await runStep()).toEqual([])
  rmSync(join(directory, "result.json"))
  rmSync(join(directory, "index.json"))
  expect(await runStep()).toEqual([])
})
