import { Rpc } from "@opencode/plugin/rpc"

export type BranchPlan = {
  branch: string
  name?: string
  revision: number
  overview: string | null
  details?: string
}

export type DocumentSummary = { key: string; revision: number; overview: string }
export type DocumentIndex = { task: string; branch: string; name?: string; documents: DocumentSummary[] }
export type DocumentSelection = { task: string; key: string; revision: number }
export type ReadDocumentInput = DocumentSelection & { sessionID: string }

const documentRevisionProperties = {
  key: { type: "string" },
  revision: { type: "integer", minimum: 1 },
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
    listDocuments: {
      input: {
        type: "object",
        properties: { sessionID: { type: "string" } },
        required: ["sessionID"],
        additionalProperties: false,
      },
      output: {
        type: "object",
        properties: {
          index: {
            type: "object",
            properties: {
              task: { type: "string" },
              branch: { type: "string" },
              name: { type: "string" },
              documents: {
                type: "array",
                items: {
                  type: "object",
                  properties: { ...documentRevisionProperties, overview: { type: "string" } },
                  required: ["key", "revision", "overview"],
                  additionalProperties: false,
                },
              },
            },
            required: ["task", "branch", "documents"],
            additionalProperties: false,
          },
        },
        additionalProperties: false,
      },
    },
    readDocument: {
      input: {
        type: "object",
        properties: { sessionID: { type: "string" }, task: { type: "string" }, ...documentRevisionProperties },
        required: ["sessionID", "task", "key", "revision"],
        additionalProperties: false,
      },
      output: {
        type: "object",
        properties: { details: { type: "string" } },
        additionalProperties: false,
      },
    },
  },
  events: {
    updated: { schema: { type: "object", additionalProperties: false } },
    documentsUpdated: { schema: { type: "object", additionalProperties: false } },
  },
})
