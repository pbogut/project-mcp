import { afterAll, beforeAll, expect, mock, test } from "bun:test"
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { delimiter, join } from "node:path"
import type { Plugin } from "@opencode/plugin"
import type { PermissionEvaluation } from "@opencode/plugin/promise/permission"
import type { SessionStep } from "@opencode/plugin/promise/session"
import plugin from "./index"
import type { ConfigChange, ConfigSnapshot, DocumentIndex, ReadDocumentInput, SidebarEntry } from "./rpc"

const directory = mkdtempSync(join(tmpdir(), "plan test "))
const path = process.env.PATH
const checkpoint = { type: "compaction", id: "c1", status: "completed" }
const plan = { branch: "checkout", revision: 3, overview: "Verify discounts" }

beforeAll(() => {
  const command = join(directory, "project-mcp")
  writeFileSync(command, `#!/bin/sh
case "$*" in
  "config --entries") cat ./config.json ;;
  "config --origin=repo set --stdin -- -a b") cat > ./value ;;
  "config unset -- x") echo unset > ./value ;;
  "config set --stdin -- invalid") echo 'Error: Invalid JSON' >&2; exit 1 ;;
  "read --session-id ses_test") cat ./result.json ;;
  "read --session-id ses_test --documents") cat ./index.json ;;
  "read --session-id ses_test --details") cat ./details.json ;;
  "documents --session-id ses_test") cat ./documents.json ;;
  "documents --session-id ses_test --key=-notes --revision 2") cat ./document.json ;;
  "documents --session-id ses_test --key=decisions --revision 2") cat ./decisions.json ;;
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
    readConfig: (input: { sessionID: string }) => Promise<{ config?: ConfigSnapshot }>
    writeConfig: (input: ConfigChange & { sessionID: string }) => Promise<{ saved: boolean; error?: string }>
    read: (input: { sessionID: string; details?: boolean }) => Promise<unknown>
    documentKeys: (input: { sessionID: string }) => Promise<{ entries?: SidebarEntry[] }>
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
    mcp: { list: async () => ({ data: [{ name: "project", status: { status } }] }) },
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

test("config uses the session directory, checks each permission and refreshes without exposing values", async () => {
  const { readConfig, writeConfig, assertPermission, emit, location, afterTool } = await setup()
  const sessionID = "ses_test"
  const config = { remote: "repo", entries: [{ key: "-a b", json: "184467440737095516161" }] }
  writeFileSync(join(directory, "config.json"), JSON.stringify(config))
  expect(await readConfig({ sessionID })).toEqual({ config })
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("project_config_get")
  const value = '{"x":"$PATH", "n":184467440737095516161}'
  const change = { sessionID, action: "set", remote: "repo", key: "-a b", value } as const
  expect(await writeConfig(change)).toEqual({ saved: true })
  expect(readFileSync(join(directory, "value"), "utf8")).toBe(value)
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("project_config_set")
  expect(assertPermission.mock.calls.at(-1)?.[0].metadata).toEqual({})
  expect(emit).toHaveBeenCalledWith("configUpdated", {})
  const unset = { sessionID, action: "unset", key: "x" } as const
  expect(await writeConfig(unset)).toEqual({ saved: true })
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("project_config_unset")
  expect(readFileSync(join(directory, "value"), "utf8")).toBe("unset\n")
  emit.mockClear()
  assertPermission.mockRejectedValueOnce(new Error("denied"))
  expect((await writeConfig(change)).saved).toBe(false)
  expect((await writeConfig({ sessionID, action: "set", key: "invalid", value: "{" })).error).toContain("Invalid JSON")
  location.directory = "/other"
  expect(await readConfig({ sessionID })).toEqual({})
  expect((await writeConfig(change)).saved).toBe(false)
  expect(readFileSync(join(directory, "value"), "utf8")).toBe("unset\n")
  expect(emit).not.toHaveBeenCalled()
  for (const tool of ["project_config_set", "project_config_unset"]) {
    await afterTool({ tool, status: "completed" })
    expect(emit).toHaveBeenCalledWith("configUpdated", {})
    emit.mockClear()
  }
})

test("config refresh never asks for permission, while explicit writes can prompt", async () => {
  const { readConfig, writeConfig, assertPermission, evaluate, emit } = await setup()
  const effects: string[] = []
  assertPermission.mockImplementation(async (input) => {
    const request: PermissionEvaluation = { ...input, effect: "ask" }
    evaluate(request)
    effects.push(request.effect)
    throw new Error("denied")
  })
  const sessionID = "ses_test"
  expect(await readConfig({ sessionID })).toEqual({})
  expect((await writeConfig({ sessionID, action: "set", key: "a", value: "false" })).saved).toBe(false)
  expect((await writeConfig({ sessionID, action: "unset", key: "a" })).saved).toBe(false)
  expect(effects).toEqual(["deny", "ask", "ask"])
  expect(emit).not.toHaveBeenCalled()
})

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
  expect(index).toEqual({
    task: expect.any(String), archiveRevision: 0, branch: "master", name: "shipping",
    documents: documents.map((d) => ({ ...d, id: expect.any(String) })),
  })
  expect(assertPermission.mock.calls.map(([p]) => p.action)).toEqual(["project_document_list"])
  const selection = { ...input, task: index!.task, key: entry.key, revision: entry.revision }
  const details = "## Findings\n- Fixed"
  const save = (changes = {}) => writeFileSync(join(directory, "document.json"), JSON.stringify({
    ...scope, ...entry, details, ...changes,
  }))
  save()
  expect(await readDocument(selection)).toEqual({ details })
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("project_document_read")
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

test("the viewer reads decisions through their own permission and never prompts on refresh", async () => {
  const { listDocuments, readDocument, assertPermission, evaluate } = await setup()
  const sessionID = "ses_test"
  const scope = { remote: "example", branch: "checkout", archive_revision: 0 }
  const entry = { key: "decisions", revision: 2, overview: "Task decisions" }
  const details = "## Tracking\nUse the courier."
  writeFileSync(join(directory, "documents.json"), JSON.stringify({ ...scope, documents: [entry] }))
  writeFileSync(join(directory, "decisions.json"), JSON.stringify({ ...scope, ...entry, details }))
  const { index } = await listDocuments({ sessionID })
  const selection = { sessionID, task: index!.task, key: entry.key, revision: entry.revision }
  expect(await readDocument(selection)).toEqual({ details })
  expect(assertPermission.mock.calls.at(-1)?.[0].action).toBe("project_decisions_read")
  assertPermission.mockImplementation(async (input) => {
    if (input.action !== "project_decisions_read") return
    const request: PermissionEvaluation = { ...input, effect: "ask" }
    evaluate(request)
    if (request.effect === "deny") throw new Error("denied")
  })
  expect(await readDocument(selection)).toEqual({})
})

test("the sidebar returns all keys from one snapshot, with a saved plan first", async () => {
  const { documentKeys, assertPermission, location } = await setup()
  const input = { sessionID: "ses_test" }
  const documents = Array.from({ length: 15 }, (_, i) => ({ key: `note-${i}`, revision: 3, overview: "Private" }))
  const entries = documents.map((d) => ({ key: d.key, revision: d.revision, id: expect.any(String) }))
  writeCliResult(plan, { ...plan, documents })
  expect(await documentKeys(input)).toEqual({ entries: [{ key: "plan" }, ...entries] })
  expect(assertPermission.mock.calls.map(([p]) => p.action).sort()).toEqual(["project_document_list", "project_plan_read"])
  writeCliResult(plan, { ...plan, overview: null, documents })
  expect(await documentKeys(input)).toEqual({ entries })
  writeCliResult(plan, { ...plan, overview: null, documents: [] })
  expect(await documentKeys(input)).toEqual({ entries: [] })
  location.directory = "/other"
  expect(await documentKeys(input)).toEqual({})
})

test("the sidebar respects independent permissions for the plan and document list", async () => {
  const { documentKeys, assertPermission } = await setup()
  const input = { sessionID: "ses_test" }
  const documents = [{ key: "implementation-report", revision: 2, overview: "Private" }]
  writeCliResult(plan, { ...plan, documents })
  writeFileSync(join(directory, "documents.json"), JSON.stringify({ ...plan, remote: "example", archive_revision: 0, documents }))
  const denied = new Set(["project_plan_read"])
  assertPermission.mockImplementation(async ({ action }) => {
    if (denied.has(action)) throw new Error("denied")
  })
  expect(await documentKeys(input)).toEqual({ entries: [{ key: "implementation-report", revision: 2, id: expect.any(String) }] })
  denied.add("project_document_list")
  expect(await documentKeys(input)).toEqual({})
  denied.delete("project_plan_read")
  expect(await documentKeys(input)).toEqual({ entries: [{ key: "plan" }] })
})

test("the viewer matches the clicked key across edits, even with identical labels", async () => {
  const { documentKeys, listDocuments } = await setup()
  const input = { sessionID: "ses_test" }
  const scope = { ...plan, remote: "example", name: "shipping" }
  const documents = ["api notes", "api-notes"].map((key) => ({ key, revision: 1, overview: "Private" }))
  writeCliResult(scope, { ...scope, documents })
  const row = (await documentKeys(input)).entries![2]
  if (!("id" in row)) throw new Error("Missing sidebar document ID")
  const list = async (changes = {}) => {
    writeFileSync(join(directory, "documents.json"), JSON.stringify({ ...scope, archive_revision: 0, documents, ...changes }))
    return (await listDocuments(input)).index!.documents.map((doc) => doc.id)
  }
  const ids = await list()
  expect(ids[1]).toBe(row.id)
  expect(ids[0]).not.toBe(row.id)
  expect(await list({ documents: [{ ...documents[1], revision: 2 }] })).toEqual([row.id])
  await list({ archive_revision: 2, documents: [{ ...documents[1], revision: 3 }] })
  expect((await listDocuments(input)).index?.archiveRevision).toBe(2)
  for (const change of [{ remote: "other" }, { name: "other" }, { branch: "other" }]) {
    expect(await list(change)).not.toContain(row.id)
  }
})

test("plan reads are scoped to this worktree and omit the remote and details", async () => {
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
  await afterTool({ tool: "project_plan_read", status: "completed" })
  for (const tool of ["project_plan_select", "project_plan_update", "project_plan_archive"]) {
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
    action: "project_plan_read",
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
  expect(assertPermission.mock.calls.map(([input]) => input.action)).toEqual(["project_plan_read", "project_document_list"])
  expect(JSON.parse(message.text.split("\n")[1])).toEqual({ ...task, documents: [report] })
  expect(message.text).toContain("document_read")
  expect(message.text).toContain("document_append")
  expect(message.text).not.toContain("private report")
  expect(message.text).not.toContain("plan_update")
  expect(await runStep()).toEqual([])
  expect(await read({ sessionID: "ses_test" })).toEqual({ plan: task })
  for (const tool of ["project_document_update", "project_document_append", "project_decisions_append"]) {
    await afterTool({ tool, status: "error" })
    expect(emit).not.toHaveBeenCalled()
    await afterTool({ tool, status: "completed" })
    expect(emit).toHaveBeenCalledWith("documentsUpdated", {})
    emit.mockClear()
  }
})

test("restore a decisions-only task with the dedicated tools and no decision text", async () => {
  const { history, runStep } = await setup()
  history.push(checkpoint)
  const task = { branch: "checkout", revision: 0, overview: null }
  const log = { key: "decisions", revision: 1, overview: "Task decisions" }
  writeCliResult(task, { ...task, documents: [{ ...log, details: "private choice" }] })
  const [message] = await runStep()
  expect(JSON.parse(message.text.split("\n")[1])).toEqual({ ...task, documents: [log] })
  expect(message.text).toContain("decisions_read")
  expect(message.text).toContain("decisions_append")
  expect(message.text).not.toContain("private choice")
})

test("denied document listing preserves plan recovery without previewing documents", async () => {
  const { history, assertPermission, runStep, evaluate } = await setup()
  history.push(checkpoint)
  writeCliResult({ ...plan, documents: [{ key: "private", revision: 1, overview: "hidden" }] })
  assertPermission.mockImplementation(async (input) => {
    if (input.action !== "project_document_list") return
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
