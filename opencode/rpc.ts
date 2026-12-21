import { Rpc } from "@opencode/plugin/rpc"

export type Overview = {
  branch: string
  name?: string
  revision: number
  overview: string
}

export const PlanRpc = Rpc.define({
  id: "plan-mcp",
  methods: {
    read: {
      input: {
        type: "object",
        properties: { sessionID: { type: "string" } },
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
              overview: { type: "string" },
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
