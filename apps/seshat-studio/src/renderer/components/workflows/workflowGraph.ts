import type { Workflow, WorkflowEdge, WorkflowStep } from '@renderer/components/chat/workflow/runTypes'

export type Side = 'left' | 'right' | 'top' | 'bottom'

/** A connection point of a node: where it sits, whether a line leaves or enters, and how far along the side (in percent). */
export type HandleSpec = { id: string; side: Side; type: 'source' | 'target'; loop: boolean; offset: number }

/** A step drawn as a node of the canvas: where it is, and what it shows. */
export type StepNodeData = {
  index: number
  step: WorkflowStep
  /** The points of the node that have a line, so that a node draws only the points it uses. */
  handles: HandleSpec[]
} & Record<string, unknown>

export type GraphNode = { id: string; type: 'step'; position: { x: number; y: number }; data: StepNodeData }

export type GraphEdge = {
  id: string
  source: string
  target: string
  sourceHandle: string
  targetHandle: string
  type: 'default' | 'smoothstep'
  label: string
  /** `next`, `changes` (the loop) or a gate; the canvas styles each its own way. */
  kind: 'next' | 'gate' | 'changes'
  animated: boolean
}

/** The texts a line may carry, translated by the page. */
export type EdgeLabels = {
  gate: (gate: string) => string
  changes: (limit: number | null) => string
}

/** The width of a node, the space between two on a row, the distance from one row to the next, and a node's height with room for a loop. */
export const NODE_WIDTH = 220
export const GAP = 130
export const ROW_STEP = 260
export const NODE_HEIGHT = 190

export const stepId = (index: number) => `step-${index}`

/** How the steps are laid out: along a row (the way forward goes right) or down a column (it goes down). */
export type Layout = 'row' | 'column'

/** Where a step sits on the grid: the steps follow one another along the row or down the column. */
export function cellOf(index: number, layout: Layout): { row: number; col: number } {
  return layout === 'row' ? { row: 0, col: index } : { row: index, col: 0 }
}

/** The steps on that grid, in the order the run goes. */
export function nodesOf(workflow: Workflow, layout: Layout = 'row'): GraphNode[] {
  const handles: HandleSpec[][] = workflow.steps.map(() => [])
  const add = (index: number, spec: HandleSpec) => {
    if (!handles[index].some((known) => known.id === spec.id)) handles[index].push(spec)
  }
  for (const edge of workflow.edges) {
    const route = routeOf(edge, layout)
    add(edge.from, { id: route.sourceHandle, side: route.sourceSide, type: 'source', loop: route.loop, offset: route.loop ? 84 : 50 })
    add(edge.to, { id: route.targetHandle, side: route.targetSide, type: 'target', loop: route.loop, offset: route.loop ? 16 : 50 })
  }
  return workflow.steps.map((step, index) => {
    const { row, col } = cellOf(index, layout)
    return { id: stepId(index), type: 'step', position: { x: col * (NODE_WIDTH + GAP), y: row * ROW_STEP }, data: { index, step, handles: handles[index] } }
  })
}

/** The sides a line leaves and enters by: the way forward goes along the layout (right, or down); a loop goes round the steps it would cross, by the bottoms of a row or by the right of a column. */
function routeOf(edge: WorkflowEdge, layout: Layout) {
  const loop = edge.kind === 'changes'
  const row = layout === 'row'
  let sourceSide: Side
  let targetSide: Side
  if (loop) {
    sourceSide = targetSide = row ? 'bottom' : 'right'
  } else if (edge.to > edge.from) {
    sourceSide = row ? 'right' : 'bottom'
    targetSide = row ? 'left' : 'top'
  } else {
    sourceSide = row ? 'left' : 'top'
    targetSide = row ? 'right' : 'bottom'
  }
  const tag = loop ? '-loop' : ''
  return { loop, sourceSide, targetSide, sourceHandle: `${sourceSide}${tag}-out`, targetHandle: `${targetSide}${tag}-in` }
}

/**
 * The lines of a workflow: the way forward from a step to the next (the plan's carries the person's approval), and the loop of a
 * review that asks for changes, back to the build.
 */
export function edgesOf(workflow: Workflow, labels: EdgeLabels, layout: Layout = 'row'): GraphEdge[] {
  return workflow.edges.map((edge: WorkflowEdge, at) => {
    const route = routeOf(edge, layout)
    const gate = !route.loop && edge.gate ? edge.gate : null
    return {
      id: `edge-${at}`,
      source: stepId(edge.from),
      target: stepId(edge.to),
      sourceHandle: route.sourceHandle,
      targetHandle: route.targetHandle,
      type: route.loop ? 'smoothstep' : 'default',
      label: route.loop ? labels.changes(edge.limit) : gate ? labels.gate(gate) : '',
      kind: route.loop ? 'changes' : gate ? 'gate' : 'next',
      animated: route.loop
    }
  })
}

/** The size of the canvas that holds all the nodes (and the room of a loop), for a first fit. */
export function sizeOf(workflow: Workflow, layout: Layout = 'row'): { width: number; height: number } {
  const count = workflow.steps.length
  if (count === 0) return { width: 0, height: 0 }
  return layout === 'row'
    ? { width: count * NODE_WIDTH + (count - 1) * GAP, height: NODE_HEIGHT + 60 }
    : { width: NODE_WIDTH + 100, height: (count - 1) * ROW_STEP + NODE_HEIGHT }
}

/** The words of what ends a step, as the page's catalogue keys them (`ends.plan_submitted`). */
export const ENDS = ['plan_submitted', 'turn_ended', 'checks_run', 'verdict_submitted', 'pull_request_opened', 'merged'] as const

/** What a step's access means, as the catalogue keys it (`access.read_only`). */
export const ACCESS = ['read_only', 'agent', 'host'] as const

/** The reading order of what a step is given. */
export const GIVEN = ['request', 'plan', 'findings', 'checks', 'verdict', 'pull_request'] as const

/** Whether a name is one the page has a text for; an unknown one (a newer host) is shown as it is. */
export function known<T extends string>(list: readonly T[], name: string): name is T {
  return (list as readonly string[]).includes(name)
}
