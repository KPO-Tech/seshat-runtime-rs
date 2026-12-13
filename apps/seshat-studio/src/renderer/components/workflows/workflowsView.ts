import type { Workflow } from '@renderer/components/chat/workflow/runTypes'

// What the Workflows page shows of the workflows: which are searched, filtered and in which order. Pure functions of the list the
// host gives, so they are tested with no window and no host.

/** How a workflow ends: on a pull request of its own, or in the project's folder where it works. */
export type WorkflowFilter = 'all' | 'pull_request' | 'in_place'
export type WorkflowSort = 'name' | 'steps'

export const FILTERS: readonly WorkflowFilter[] = ['all', 'pull_request', 'in_place']
export const SORTS: readonly WorkflowSort[] = ['name', 'steps']

/** Whether a workflow opens a pull request (it has the step) rather than working in place. */
export function opensPullRequest(workflow: Workflow): boolean {
  return workflow.steps.some((step) => step.kind === 'pull_request')
}

/** Whether the person approves its plan before it builds. */
export function hasPlan(workflow: Workflow): boolean {
  return workflow.steps.some((step) => step.kind === 'plan')
}

/** How many workflows each filter holds, for the counts of its pills. */
export function countFilters(workflows: Workflow[]): Record<WorkflowFilter, number> {
  const withPullRequest = workflows.filter(opensPullRequest).length
  return { all: workflows.length, pull_request: withPullRequest, in_place: workflows.length - withPullRequest }
}

/**
 * The workflows to show: those that match the words typed (in the name, the description or a step's name, whatever the case,
 * every word having to be found) and the filter, in the order asked. `stepName` says a step's kind as the person reads it.
 */
export function arrange(
  workflows: Workflow[],
  options: { query: string; filter: WorkflowFilter; sort: WorkflowSort },
  stepName: (kind: string) => string
): Workflow[] {
  const words = options.query.toLowerCase().split(/\s+/).filter(Boolean)
  const shown = workflows.filter((workflow) => {
    if (options.filter === 'pull_request' && !opensPullRequest(workflow)) return false
    if (options.filter === 'in_place' && opensPullRequest(workflow)) return false
    const text = `${workflow.name} ${workflow.description} ${workflow.steps.map((step) => stepName(step.kind)).join(' ')}`.toLowerCase()
    return words.every((word) => text.includes(word))
  })
  const byName = (a: Workflow, b: Workflow) => a.name.localeCompare(b.name)
  // The longer first: the workflows that do more come before the quick ones.
  return [...shown].sort(options.sort === 'steps' ? (a, b) => b.steps.length - a.steps.length || byName(a, b) : byName)
}
