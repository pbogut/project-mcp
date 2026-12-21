import { afterAll, beforeAll, expect, mock, test } from "bun:test"
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { delimiter, join } from "node:path"
import type { Plugin } from "@opencode/plugin"
import type { PermissionEvaluation } from "@opencode/plugin/promise/permission"
import type { SessionStep } from "@opencode/plugin/promise/session"
import plugin from "./index"

const directory = mkdtempSync(join(tmpdir(), "plan test "))
const path = process.env.PATH
const checkpoint = { type: "compaction", id: "c1", status: "completed" }
const plan = { branch: "checkout", revision: 3, overview: "Verify discounts" }

beforeAll(() => {
  const command = join(directory, "plan-mcp")
  writeFileSync(command, `#!/bin/sh\n[ "$*" = "read --session-id ses_test" ] && cat ./result.json\n`)
  chmodSync(command, 0o700)
  process.env.PATH = directory + delimiter + path
})

afterAll(() => {
  process.env.PATH = path
  rmSync(directory, { recursive: true })
})

function writeCliResult(value: unknown) {
  writeFileSync(join(directory, "result.json"), JSON.stringify(value))
}

async function setup(status = "connected") {
  let step!: (event: SessionStep) => Promise<void>
  let evaluate!: (event: PermissionEvaluation) => void
  const history: unknown[] = []
  const assertPermission = mock(async (_input: Omit<PermissionEvaluation, "effect">) => {})
  const sessionID = "ses_test" as SessionStep["sessionID"]
  const ctx = {
    session: {
      hook(name: string, callback: typeof step) {
        expect(name).toBe("experimental.step")
        step = callback
      },
      context: async () => history,
      get: async () => ({ location: { directory }, agent: "plan" }),
    },
    mcp: { list: async () => ({ data: [{ name: "plan", status: { status } }] }) },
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
  return { history, assertPermission, runStep, evaluate }
}

test("restore the current overview once per successful checkpoint", async () => {
  const { history, assertPermission, runStep } = await setup()
  history.push({ ...checkpoint, reason: "manual" }, { type: "idle" })
  writeCliResult({ ...plan, details: "private details" })
  const [message] = await runStep()
  expect(assertPermission).toHaveBeenCalledWith({
    sessionID: "ses_test",
    agent: "plan",
    action: "plan_plan_read",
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
  expect((await runStep({ first: false }))[0].text).toContain(JSON.stringify(named))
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
  expect(await runStep()).toEqual([])
})
