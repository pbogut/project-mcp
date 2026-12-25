import { Rpc } from "@opencode/plugin/rpc"

export type BranchPlan = {
  branch: string
  name?: string
  revision: number
  overview: string | null
  details?: string
}

export const PlanRpc = Rpc.define({
  id: "document-mcp",
  methods: {
    read: {
      input: {
        type: "object",
        properties: { sessionID: { type: "string" }, details: { type: "boolean" } },
        required: ["sessionID"],
        additionalProperties: false,
      },
      output: {
        type: "object",
        properties: {
          plan: {
            type: "object",
            properties: {
              branch: { type: "string" },
              name: { type: "string" },
              revision: { type: "integer" },
              overview: { anyOf: [{ type: "string" }, { type: "null" }] },
              details: { type: "string" },
            },
            required: ["branch", "revision", "overview"],
            additionalProperties: false,
          },
        },
        additionalProperties: false,
      },
    },
  },
  events: {
    updated: { schema: { type: "object", additionalProperties: false } },
  },
})
