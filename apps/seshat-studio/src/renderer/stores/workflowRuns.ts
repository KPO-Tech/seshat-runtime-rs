import { create } from 'zustand'
import { api } from '@renderer/api/client'
import type { Workflow, WorkflowRun } from '@renderer/components/chat/workflow/runTypes'

// Workflow runs (ADR 0013, 14.20e): a request taken through steps (plan, build, checks, review), each a turn the host
// runs. The host keeps the run; the page reads it here, and follows it through the frames of its stream.

// The types and the view helpers live beside the components that read them (`workflow/runTypes.ts`,
// `workflow/runView.ts`), so they are used and tested with no store, no host and no window. They stay re-exported here for
// the code that already asks this store.
export type {
  CheckResult,
  Finding,
  ReviewRecord,
  RunDecision,
  RunGit,
  RunState,
  StepKind,
  StepRecord,
  StepState,
  Workflow,
  WorkflowRun,
} from '@renderer/components/chat/workflow/runTypes'
export { activeRun, runEnded, stepCall, stepStates } from '@renderer/components/chat/workflow/runView'

type WorkflowRunsState = {
  workflows: Workflow[]
  runsBySession: Record<string, WorkflowRun[]>
  /** The workflow the next message of a conversation starts; none by default (a plain turn). */
  chosen: Record<string, string | null>
  choose: (sessionId: string, workflow: string | null) => void
  /** Whether a conversation's runs panel is open (on the left of the conversation). */
  panelOpen: Record<string, boolean>
  setPanelOpen: (sessionId: string, open: boolean) => void
  /** Reads the workflows once. */
  loadWorkflows: () => Promise<void>
  /** Reads the runs of a conversation again. */
  load: (sessionId: string) => Promise<void>
  /** Keeps a run as the host sent it. */
  upsert: (sessionId: string, run: WorkflowRun) => void
  /** Reads one run again. */
  refresh: (sessionId: string, runId: string) => Promise<void>
  /** Stops a run: the host interrupts its step, and it never resumes. */
  stop: (sessionId: string, runId: string) => Promise<void>
}

export const useWorkflowRuns = create<WorkflowRunsState>()((set, get) => ({
  workflows: [],
  runsBySession: {},
  chosen: {},
  panelOpen: {},

  setPanelOpen: (sessionId, open) => set((state) => ({ panelOpen: { ...state.panelOpen, [sessionId]: open } })),

  choose: (sessionId, workflow) => set((state) => ({ chosen: { ...state.chosen, [sessionId]: workflow } })),

  loadWorkflows: async () => {
    if (get().workflows.length > 0) return
    try {
      const answer = await api.get<{ workflows: Workflow[] }>('/workflows')
      set({ workflows: answer.workflows ?? [] })
    } catch {
      // the chip offers nothing more than "no workflow" until the host answers
    }
  },

  load: async (sessionId) => {
    try {
      const answer = await api.get<{ runs: WorkflowRun[] }>(`/sessions/${encodeURIComponent(sessionId)}/runs`)
      set((state) => ({ runsBySession: { ...state.runsBySession, [sessionId]: answer.runs ?? [] } }))
    } catch {
      // a conversation the host does not know (a draft) has no run
    }
  },

  upsert: (sessionId, run) =>
    set((state) => {
      const runs = state.runsBySession[sessionId] ?? []
      const at = runs.findIndex((item) => item.id === run.id)
      const next = at >= 0 ? runs.map((item, index) => (index === at ? run : item)) : [...runs, run]
      return { runsBySession: { ...state.runsBySession, [sessionId]: next } }
    }),

  refresh: async (sessionId, runId) => {
    try {
      const run = await api.get<WorkflowRun>(`/runs/${encodeURIComponent(runId)}`)
      get().upsert(sessionId, run)
    } catch {
      // read again with the next step
    }
  },

  stop: async (sessionId, runId) => {
    const run = await api.post<WorkflowRun>(`/runs/${encodeURIComponent(runId)}/stop`, {})
    get().upsert(sessionId, run)
  },
}))

/** The runs of a conversation, the first first. */
export function useSessionRuns(sessionId: string | undefined): WorkflowRun[] {
  return useWorkflowRuns((state) => (sessionId ? state.runsBySession[sessionId] : undefined) ?? EMPTY)
}

const EMPTY: WorkflowRun[] = []
