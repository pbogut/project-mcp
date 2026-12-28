import { Rpc } from "@opencode/plugin/rpc"

export type BranchPlan = {
  branch: string
  name?: string
  revision: number
  overview: string | null
  details?: string
}

export type DocumentSummary = { key: string; revision: number; overview: string }
export type DocumentTarget = { id: string; revision: number }
export type SidebarEntry = { key: "plan" } | ({ key: string } & DocumentTarget)
export type DocumentIndex = {
  task: string
  archiveRevision: number
  branch: string
  name?: string
  documents: (DocumentSummary & { id: string })[]
}
export type DocumentSelection = { task: string; key: string; revision: number }
export type ReadDocumentInput = DocumentSelection & { sessionID: string }

// JSON text preserves numbers that cannot round-trip through a JS number.
export type ConfigEntry = { key: string; json: string }
export type ConfigSnapshot = { remote: string; entries: ConfigEntry[] }
export type ConfigChange = { key: string; remote?: string } & (
  | { action: "set"; value: string }
  | { action: "unset" }
)

const documentRevisionProperties = {
  key: { type: "string" },
  revision: { type: "integer", minimum: 1 },
}

const sessionInput = {
  type: "object",
  properties: { sessionID: { type: "string" } },
  required: ["sessionID"],
  additionalProperties: false,
}

export const PlanRpc = Rpc.define({
  id: "project-mcp",
  methods: {
    readConfig: {
      input: sessionInput,
      output: {
        type: "object",
        properties: {
          config: {
            type: "object",
            properties: {
              remote: { type: "string" },
              entries: {
                type: "array",
                items: {
                  type: "object",
                  properties: { key: { type: "string" }, json: { type: "string" } },
                  required: ["key", "json"],
                  additionalProperties: false,
                },
              },
            },
            required: ["remote", "entries"],
            additionalProperties: false,
          },
        },
        additionalProperties: false,
      },
    },
    writeConfig: {
      input: {
        type: "object",
        properties: {
          sessionID: { type: "string" },
          action: { type: "string", enum: ["set", "unset"] },
          key: { type: "string" },
          value: { type: "string" },
          remote: { type: "string" },
        },
        required: ["sessionID", "action", "key"],
        additionalProperties: false,
      },
      output: {
        type: "object",
        properties: { saved: { type: "boolean" }, error: { type: "string" } },
        required: ["saved"],
        additionalProperties: false,
      },
    },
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
    documentKeys: {
      input: sessionInput,
      output: {
        type: "object",
        properties: {
          entries: {
            type: "array",
            items: {
              type: "object",
              properties: { ...documentRevisionProperties, id: { type: "string" } },
              required: ["key"],
              additionalProperties: false,
            },
          },
        },
        additionalProperties: false,
      },
    },
    listDocuments: {
      input: sessionInput,
      output: {
        type: "object",
        properties: {
          index: {
            type: "object",
            properties: {
              task: { type: "string" },
              archiveRevision: { type: "integer" },
              branch: { type: "string" },
              name: { type: "string" },
              documents: {
                type: "array",
                items: {
                  type: "object",
                  properties: { ...documentRevisionProperties, overview: { type: "string" }, id: { type: "string" } },
                  required: ["key", "revision", "overview", "id"],
                  additionalProperties: false,
                },
              },
            },
            required: ["task", "archiveRevision", "branch", "documents"],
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
    configUpdated: { schema: { type: "object", additionalProperties: false } },
    updated: { schema: { type: "object", additionalProperties: false } },
    documentsUpdated: { schema: { type: "object", additionalProperties: false } },
  },
})
