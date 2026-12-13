// What a workflow run is, as the host gives it (ADR 0013, 14.20): the types only, so the page's view helpers and their tests
// read them with no store, no host and no window. The store (`stores/workflowRuns.ts`) re-exports them for the code that
// already asks it.

export type StepKind = 'plan' | 'build' | 'checks' | 'review' | 'pull_request' | 'merge'
export type StepState = 'running' | 'done' | 'skipped' | 'failed'
export type RunState = 'running' | 'waiting_plan' | 'waiting_push' | 'waiting_merge' | 'done' | 'stopped' | 'failed' | 'interrupted'

/** What the person decides on a run that waits for them: the plan, the push, the merge (14.20d2). */
export type RunDecision = 'approve' | 'changes' | 'push' | 'merge'

/** One check as the host ran it. */
export type CheckResult = {
  name: string
  command: string
  passed: boolean
  exit_code?: number
  timed_out: boolean
  duration_ms: number
  stdout_tail: string
  stderr_tail: string
  error?: string
}

/** A finding of a review. */
export type Finding = { severity: 'blocker' | 'major' | 'minor' | 'nit'; file: string; line?: number; message: string }

/** A review's verdict as the host kept it: what was judged, and the checks the host attached (what was proven). */
export type ReviewRecord = {
  at: number
  verdict: {
    decision: 'approve' | 'changes' | 'block'
    plan_version?: number
    summary: string
    findings: Finding[]
    judged: string[]
  }
  plan_id?: string
  checks?: { at: number; results: CheckResult[] }
}

/** A step as it ran; a step run again in a later round is a new record. */
export type StepRecord = {
  kind: StepKind
  preset?: string
  state: StepState
  round: number
  tokens: number
  note?: string
  started_at: number
  ended_at?: number
  /** The session of a build or a review, which ran apart from the conversation. */
  session?: string
  /** A checks step's results. */
  checks?: CheckResult[]
  /** A review step's verdict. */
  review?: ReviewRecord
}

/** The git side of a run that opens a pull request. */
export type RunGit = {
  branch: string
  base_branch: string
  base_commit: string
  commit?: string
  pull_request?: { number: number; url: string }
}

/** A run as `/runs/{id}` gives it. */
export type WorkflowRun = {
  id: string
  session: string
  workflow: string
  request: string
  state: RunState
  step: number
  round: number
  max_rounds: number
  steps: StepRecord[]
  tokens: number
  token_budget?: number
  decision?: 'approve' | 'changes' | 'block'
  note?: string
  git?: RunGit
  started_at: number
  updated_at: number
}

/** A step of a workflow as `/workflows` describes it (14.20e3). */
export type WorkflowStep = {
  kind: StepKind
  preset: string | null
  writes: boolean
  /** What the step is told or given, with `{placeholders}` where the run fills in; empty for the host's own checks. */
  instruction: string
  /** The preset's own system prompt, when it has one (the reviewer). */
  prompt: string | null
  /** `read_only`, `agent` or `host`. */
  access: string
  /** The tools only this step has. */
  tools: string[]
  /** What it is given: `request`, `plan`, `findings`, `checks`. */
  given: string[]
  /** `plan_submitted`, `turn_ended`, `checks_run` or `verdict_submitted`. */
  ends: string
}

/** A line between two steps. */
export type WorkflowEdge = {
  from: number
  to: number
  /** `next`, or `changes` for the loop back to the build. */
  kind: string
  /** `plan_approval` where the run waits for the person. */
  gate: string | null
  /** How many times a loop may be taken. */
  limit: number | null
}

/** A workflow as `/workflows` gives it. */
export type Workflow = {
  id: string
  name: string
  description: string
  icon: string
  steps: WorkflowStep[]
  edges: WorkflowEdge[]
  max_rounds: number
}
