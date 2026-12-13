import { describe, expect, it } from 'vitest'
import type { Workflow, WorkflowStep } from '@renderer/components/chat/workflow/runTypes'
import { ACCESS, ENDS, GIVEN, cellOf, edgesOf, known, nodesOf, sizeOf, stepId, GAP, NODE_HEIGHT, NODE_WIDTH, ROW_STEP } from './workflowGraph'

const step = (kind: WorkflowStep['kind'], extra: Partial<WorkflowStep> = {}): WorkflowStep => ({
  kind,
  preset: null,
  writes: kind === 'build',
  instruction: '',
  prompt: null,
  access: 'agent',
  tools: [],
  given: ['request'],
  ends: 'turn_ended',
  ...extra
})

const idea: Workflow = {
  id: 'idea_to_pr',
  name: 'Idea to pull request',
  description: '',
  icon: 'idea',
  max_rounds: 2,
  steps: [step('plan'), step('build'), step('checks'), step('review')],
  edges: [
    { from: 0, to: 1, kind: 'next', gate: 'plan_approval', limit: null },
    { from: 1, to: 2, kind: 'next', gate: null, limit: null },
    { from: 2, to: 3, kind: 'next', gate: null, limit: null },
    { from: 3, to: 1, kind: 'changes', gate: null, limit: 2 }
  ]
}

const labels = { gate: (gate: string) => `gate:${gate}`, changes: (limit: number | null) => `loop:${limit}` }

describe('the canvas of a workflow', () => {
  it('lays the steps out along a row, or down a column, in the order the run goes', () => {
    const row = nodesOf(idea)
    expect(row.map((node) => node.id)).toEqual(['step-0', 'step-1', 'step-2', 'step-3'])
    expect(row.map((node) => [node.position.x / (NODE_WIDTH + GAP), node.position.y])).toEqual([[0, 0], [1, 0], [2, 0], [3, 0]])
    expect(row[2].data).toMatchObject({ index: 2, step: { kind: 'checks' } })
    const column = nodesOf(idea, 'column')
    expect(column.map((node) => [node.position.x, node.position.y / ROW_STEP])).toEqual([[0, 0], [0, 1], [0, 2], [0, 3]])
    expect(sizeOf(idea)).toEqual({ width: 4 * NODE_WIDTH + 3 * GAP, height: NODE_HEIGHT + 60 })
    expect(sizeOf(idea, 'column')).toEqual({ width: NODE_WIDTH + 100, height: 3 * ROW_STEP + NODE_HEIGHT })
    expect(sizeOf({ ...idea, steps: [] })).toEqual({ width: 0, height: 0 })
    expect(cellOf(3, 'row')).toEqual({ row: 0, col: 3 })
    expect(cellOf(3, 'column')).toEqual({ row: 3, col: 0 })
  })

  it('draws a row by the sides, the loop under the steps, and a node only the points it uses', () => {
    const edges = edgesOf(idea, labels)
    expect(edges.map((edge) => [edge.source, edge.target, edge.kind])).toEqual([
      ['step-0', 'step-1', 'gate'],
      ['step-1', 'step-2', 'next'],
      ['step-2', 'step-3', 'next'],
      ['step-3', 'step-1', 'changes']
    ])
    expect(edges[0]).toMatchObject({ sourceHandle: 'right-out', targetHandle: 'left-in', label: 'gate:plan_approval', type: 'default', animated: false })
    expect(edges[1].label).toBe('')
    // The loop goes from the review back to the build by the bottoms, so that it crosses no step.
    expect(edges[3]).toMatchObject({ sourceHandle: 'bottom-loop-out', targetHandle: 'bottom-loop-in', type: 'smoothstep', label: 'loop:2', animated: true })
    expect(new Set(edges.map((edge) => edge.id)).size).toBe(4)
    const nodes = nodesOf(idea)
    expect(nodes[0].data.handles.map((h) => h.id)).toEqual(['right-out'])
    expect(nodes[1].data.handles.map((h) => h.id).sort()).toEqual(['bottom-loop-in', 'left-in', 'right-out'])
    expect(nodes[3].data.handles.map((h) => h.id).sort()).toEqual(['bottom-loop-out', 'left-in'])
  })

  it('draws a column down, the loop round the right side', () => {
    const edges = edgesOf(idea, labels, 'column')
    expect(edges[0]).toMatchObject({ sourceHandle: 'bottom-out', targetHandle: 'top-in', type: 'default' })
    expect(edges[3]).toMatchObject({ sourceHandle: 'right-loop-out', targetHandle: 'right-loop-in', type: 'smoothstep' })
    expect(nodesOf(idea, 'column')[1].data.handles.map((h) => h.id).sort()).toEqual(['bottom-out', 'right-loop-in', 'top-in'])
  })

  it('has no gate and a loop without a limit when the host says so', () => {
    const quick: Workflow = {
      ...idea,
      steps: [step('build'), step('checks'), step('review')],
      edges: [
        { from: 0, to: 1, kind: 'next', gate: null, limit: null },
        { from: 1, to: 2, kind: 'next', gate: null, limit: null },
        { from: 2, to: 0, kind: 'changes', gate: null, limit: null }
      ]
    }
    const edges = edgesOf(quick, labels)
    expect(edges.some((edge) => edge.kind === 'gate')).toBe(false)
    expect(edges[2].label).toBe('loop:null')
    expect(stepId(2)).toBe('step-2')
  })

  it('knows the words the page has a text for, and shows another as it is', () => {
    expect(known(ACCESS, 'read_only')).toBe(true)
    expect(known(ACCESS, 'sandboxed')).toBe(false)
    expect(known(ENDS, 'verdict_submitted')).toBe(true)
    expect(known(GIVEN, 'findings')).toBe(true)
    expect(known(GIVEN, 'screenshots')).toBe(false)
  })
})
