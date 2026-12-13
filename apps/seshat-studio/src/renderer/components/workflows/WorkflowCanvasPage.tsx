import { useEffect, useMemo, useRef, useState } from 'react'
import { useParams } from 'react-router'
import { Background, Controls, MarkerType, ReactFlow, useNodesState, useReactFlow, type Edge, type Node } from '@xyflow/react'
import '@xyflow/react/dist/style.css'
import './workflows.css'
import { Close, History, Plus, HorizontalTidyUp, Lock, Robot, Unlock, VerticalTidyUp } from '@icon-park/react'
import { useTranslation } from 'react-i18next'
import { ConversationPage } from '@renderer/components/chat/conversation/ConversationPage'
import type { Workflow } from '@renderer/components/chat/workflow/runTypes'
import { WorkflowIcon } from './workflowIcons'
import { useWorkflowAgent } from './useWorkflowAgent'
import { StepDetail } from './StepDetail'
import { StepNode } from './StepNode'
import { useUIStore } from '@renderer/stores/ui'
import { readChoice, saveChoice } from '@renderer/lib/persistedChoice'
import { edgesOf, nodesOf, sizeOf, type Layout, type StepNodeData } from './workflowGraph'
import { useWorkflows } from './useWorkflows'

// Outside the component: React Flow compares the map by identity, and a new one at each render redraws every node.
const NODE_TYPES = { step: StepNode }

// The room the toolbar and the Run button leave around the flow, and the lowest and highest zoom of the first fit.
const PAD_X = 48
const PAD_TOP = 64
const PAD_BOTTOM = 80
const MIN_ZOOM = 0.4
const MAX_FIT_ZOOM = 1.15

const LAYOUT_KEY = 'seshat.workflows.canvasLayout'

const STROKE: Record<string, string> = {
  next: 'var(--border-strong)',
  gate: 'var(--accent-warning)',
  changes: 'var(--accent-primary)'
}

/**
 * Puts the whole workflow in view when the canvas is first sized and each time its size changes (a panel opens, the window
 * moves). The steps are on a grid of known size, so the view is worked out here instead of asking the library to measure
 * them: its own fit ran before the panel beside the canvas had settled and left steps out.
 */
function FitOnResize({ width, height, host }: { width: number; height: number; host: React.RefObject<HTMLDivElement | null> }) {
  const { setViewport } = useReactFlow()
  useEffect(() => {
    const element = host.current
    if (!element || width === 0) return
    const fit = () => {
      const { clientWidth, clientHeight } = element
      if (clientWidth === 0 || clientHeight === 0) return
      const zoom = Math.max(MIN_ZOOM, Math.min(MAX_FIT_ZOOM, (clientWidth - 2 * PAD_X) / width, (clientHeight - PAD_TOP - PAD_BOTTOM) / height))
      const y = PAD_TOP + Math.max(0, (clientHeight - PAD_TOP - PAD_BOTTOM - height * zoom) / 2)
      void setViewport({ x: (clientWidth - width * zoom) / 2, y, zoom }, { duration: 0 })
    }
    fit()
    const observer = new ResizeObserver(fit)
    observer.observe(element)
    return () => observer.disconnect()
  }, [setViewport, host, width, height])
  return null
}

/**
 * The agent of the workflow: the chat itself, on the session kept for this workflow, in a card at the left of the canvas, rounded
 * like the tasks panel. The canvas does not move; it is fitted again to the room left.
 */
function AgentPanel({ workflow, onClose }: { workflow: Workflow; onClose: () => void }) {
  const { t } = useTranslation('workflows')
  const { sessionId, failed, restart } = useWorkflowAgent(workflow.id, true)
  return (
    <aside aria-label={workflow.name} className="my-2 ml-2 flex w-[420px] shrink-0 flex-col overflow-hidden rounded-[12px] border border-[var(--border-soft)] bg-[var(--surface-tasks)] shadow-[0_10px_26px_rgba(0,0,0,0.18)]">
      <header className="flex items-center gap-2 px-4 py-3">
        <span className="shrink-0 text-[var(--text-secondary)]"><WorkflowIcon name={workflow.icon} size={16} /></span>
        <h2 className="m-0 min-w-0 flex-1 truncate text-[14px] font-semibold text-[var(--text-primary)]">{workflow.name}</h2>
        <button type="button" onClick={() => void restart()} title={t('canvas.newChat')} aria-label={t('canvas.newChat')} className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
          <Plus theme="outline" size={14} />
        </button>
        <button type="button" onClick={onClose} aria-label={t('detail.close')} className="flex size-6 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent text-[var(--text-muted)] hover:bg-[var(--surface-hover)] hover:text-[var(--text-primary)]">
          <Close theme="outline" size={14} />
        </button>
      </header>
      <div className="flex min-h-0 flex-1 flex-col">
        {sessionId ? (
          <ConversationPage key={sessionId} sessionId={sessionId} />
        ) : failed ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 px-8 text-center text-[13px] text-[var(--text-secondary)]">
            {t('canvas.agentFailed')}
            <button type="button" onClick={() => void restart()} className="cursor-pointer rounded-md border border-[var(--border-soft)] bg-transparent px-2 py-1 text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
              {t('page.retry')}
            </button>
          </div>
        ) : (
          <div className="flex flex-1 items-center justify-center">
            <span className="size-5 animate-spin rounded-full border-2 border-[var(--border-strong)] border-t-[var(--accent-primary)]" />
          </div>
        )}
      </div>
    </aside>
  )
}

/** A small round-cornered play triangle: the run. */
function RunIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden>
      <path d="M4.5 2.6v10.8a.8.8 0 0 0 1.2.7l8.6-5.4a.8.8 0 0 0 0-1.4L5.7 1.9a.8.8 0 0 0-1.2.7Z" />
    </svg>
  )
}

const iconButton = (active: boolean) =>
  `flex size-8 cursor-pointer items-center justify-center rounded-lg border-0 transition-colors ${active ? 'bg-[var(--accent-subtle)] text-[var(--accent-text)]' : 'bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'}`

/** The tools of the workflow, floating at the bottom of the canvas: the history of its conversations and its agent. */
function Toolbar({ historyOpen, agentOpen, onHistory, onAgent }: { historyOpen: boolean; agentOpen: boolean; onHistory: () => void; onAgent: () => void }) {
  const { t } = useTranslation('workflows')
  return (
    <div className="absolute bottom-4 left-1/2 z-10 flex -translate-x-1/2 items-center gap-0.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1 shadow-lg">
      <button type="button" title={t('canvas.history')} aria-label={t('canvas.history')} aria-pressed={historyOpen} onClick={onHistory} className={iconButton(historyOpen)}>
        <History theme="outline" size={16} />
      </button>
      <button type="button" title={t('canvas.agent')} aria-label={t('canvas.agent')} aria-pressed={agentOpen} onClick={onAgent} className={iconButton(agentOpen)}>
        <Robot theme="outline" size={16} />
      </button>
    </div>
  )
}

/** A workflow drawn as a canvas: each step a node, the lines between, the loop of the review, the person's gate. Read only. */
export function WorkflowCanvasPage() {
  const { id } = useParams()
  const { t } = useTranslation('workflows')
  const { workflows, loading, error, reload } = useWorkflows()
  const [selected, setSelected] = useState<number | null>(null)
  const [agentOpen, setAgentOpen] = useState(false)
  const [layout, setLayout] = useState<Layout>(() => readChoice<Layout>(LAYOUT_KEY, ['row', 'column'], 'row'))
  // Locked, the steps stay where the layout puts them; unlocked, each is moved on its own. A new layout puts them back.
  const [free, setFree] = useState(false)
  const [moved, setMoved] = useState<Record<string, { x: number; y: number }>>({})
  const historyOpen = !useUIStore((state) => state.sidebarCollapsed)
  const toggleSidebar = useUIStore((state) => state.toggleSidebar)
  const canvas = useRef<HTMLDivElement>(null)
  const workflow = workflows.find((entry) => entry.id === id)

  // The nodes are the library's to move while a step is dragged; they are drawn again from the layout (and the places moved to) when it changes.
  const [nodes, setNodes, onNodesChange] = useNodesState<Node<StepNodeData>>([])
  useEffect(() => {
    if (!workflow) return setNodes([])
    setNodes((previous) =>
      nodesOf(workflow, layout).map((node) => ({
        ...node,
        position: moved[node.id] ?? node.position,
        selected: node.data.index === selected,
        measured: previous.find((old) => old.id === node.id)?.measured
      }))
    )
  }, [workflow, layout, moved, selected, setNodes])
  const edges = useMemo<Edge[]>(() => {
    if (!workflow) return []
    return edgesOf(workflow, {
      gate: (gate) => t(`gate.${gate}`, { defaultValue: gate }),
      changes: (limit) => (limit === null ? t('canvas.changesNoLimit') : t('canvas.changes', { count: limit }))
    }, layout).map((edge) => ({
      id: edge.id,
      source: edge.source,
      target: edge.target,
      sourceHandle: edge.sourceHandle,
      targetHandle: edge.targetHandle,
      type: edge.type,
      label: edge.label || undefined,
      animated: edge.animated,
      markerEnd: { type: MarkerType.ArrowClosed, color: STROKE[edge.kind] },
      style: { stroke: STROKE[edge.kind], strokeWidth: edge.kind === 'next' ? 1.5 : 2, strokeDasharray: edge.kind === 'changes' ? '6 4' : undefined },
      labelStyle: { fill: 'var(--text-secondary)', fontSize: 11 },
      labelBgStyle: { fill: 'var(--surface-root)' },
      labelBgPadding: [6, 3] as [number, number]
    }))
  }, [workflow, t, layout])

  const chooseLayout = (next: Layout) => {
    setLayout(next)
    saveChoice(LAYOUT_KEY, next)
    setMoved({})
  }
  const size = workflow ? sizeOf(workflow, layout) : { width: 0, height: 0 }
  const step = workflow && selected !== null ? workflow.steps[selected] : undefined

  return (
    <div className="flex h-full min-h-0 w-full min-w-0 flex-1 flex-col overflow-hidden">
      {loading && <p className="m-0 p-6 text-[13px] text-[var(--text-secondary)]">{t('page.loading')}</p>}
      {error && (
        <div className="flex items-center gap-3 p-6 text-[13px] text-[var(--accent-danger)]">
          {t('page.error')}
          <button type="button" onClick={() => void reload()} className="cursor-pointer rounded-md border border-[var(--border-soft)] px-2 py-1 text-[var(--text-primary)] hover:bg-[var(--surface-hover)]">
            {t('page.retry')}
          </button>
        </div>
      )}
      {!loading && !error && !workflow && <p className="m-0 p-6 text-[13px] text-[var(--text-secondary)]">{t('canvas.notFound')}</p>}

      {workflow && (
        <div className="flex min-h-0 flex-1">
          {agentOpen && workflow && <AgentPanel workflow={workflow} onClose={() => setAgentOpen(false)} />}
          <div ref={canvas} className="seshat-flow relative min-w-0 flex-1">
            <ReactFlow
              key={layout}
              nodes={nodes}
              edges={edges}
              nodeTypes={NODE_TYPES}
              nodesDraggable={free}
              onNodesChange={onNodesChange}
              onNodeDragStop={(_, node) => setMoved((current) => ({ ...current, [node.id]: node.position }))}
              nodesConnectable={false}
              edgesFocusable={false}
              minZoom={MIN_ZOOM}
              maxZoom={1.6}
              onNodeClick={(_, node) => setSelected(node.data.index as number)}
              onPaneClick={() => setSelected(null)}
              proOptions={{ hideAttribution: true }}
            >
              <FitOnResize width={size.width} height={size.height} host={canvas} />
              <Background gap={20} color="var(--border-soft)" />
              <Controls showInteractive={false} />
            </ReactFlow>
            <div className="absolute right-4 top-3 z-10 flex items-center gap-1.5">
              <div className="flex items-center gap-0.5 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1">
                <button type="button" title={t('canvas.horizontal')} aria-label={t('canvas.horizontal')} aria-pressed={layout === 'row'} onClick={() => chooseLayout('row')} className={iconButton(layout === 'row')}>
                  <HorizontalTidyUp theme="outline" size={15} />
                </button>
                <button type="button" title={t('canvas.vertical')} aria-label={t('canvas.vertical')} aria-pressed={layout === 'column'} onClick={() => chooseLayout('column')} className={iconButton(layout === 'column')}>
                  <VerticalTidyUp theme="outline" size={15} />
                </button>
                <button type="button" title={free ? t('canvas.lock') : t('canvas.unlock')} aria-label={free ? t('canvas.lock') : t('canvas.unlock')} aria-pressed={free} onClick={() => setFree((value) => !value)} className={iconButton(free)}>
                  {free ? <Unlock theme="outline" size={15} /> : <Lock theme="outline" size={15} />}
                </button>
              </div>
              <button
                type="button"
                disabled
                title={t('canvas.runSoon')}
                className="flex h-8 cursor-not-allowed items-center gap-1.5 rounded-xl border-0 bg-[var(--accent-primary)] px-3 text-[12.5px] font-medium text-white opacity-60"
              >
                <RunIcon />
                {t('canvas.run')}
              </button>
            </div>
            <Toolbar historyOpen={historyOpen} agentOpen={agentOpen} onHistory={toggleSidebar} onAgent={() => setAgentOpen((open) => !open)} />
          </div>
          {step && selected !== null ? <StepDetail step={step} index={selected} onClose={() => setSelected(null)} />   : null}
        </div>
      )}
    </div>
  )
}
