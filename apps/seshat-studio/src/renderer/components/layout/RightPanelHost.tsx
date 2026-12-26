import { useRef, useState } from 'react'
import { AnalyticsTablePanel } from '@renderer/analytics/AnalyticsTablePanel'
import { DashboardPanel } from '@renderer/analytics/DashboardPanel'
import { Book, ChartHistogram, Code, Computer, DocDetail, FilePdf, FileTextOne, Globe, ListView, Robot, FileWord, FileExcel, Terminal } from '@icon-park/react'
import { DocumentIndexPanel } from '@renderer/pages/knowledge/collections/DocumentIndexPanel'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { MIN_CHAT_PANE_WIDTH, sidebarNavWidth, useUIStore } from '@renderer/stores/ui'
import { useSessionStore } from '@renderer/stores/session'
import { ComputerPanel } from '@renderer/components/chat/panels/ComputerPanel'
import { FilesPanel } from '@renderer/components/chat/panels/FilesPanel'
import { SubagentPanel } from '@renderer/components/chat/panels/SubagentPanel'
import { PlanEditorPanel } from '@renderer/components/chat/panels/PlanEditorPanel'
import { documentViewerFor } from '@renderer/lib/htmlArtifact'
import { ArtifactDocumentPanel } from '@renderer/components/chat/panels/ArtifactDocumentPanel'
import { PDFViewerPanel } from '@renderer/components/chat/panels/PDFViewerPanel'
import { ArtifactPreviewPanel } from '@renderer/components/chat/panels/ArtifactPreviewPanel'
import { DocxPreviewPanel } from '@renderer/components/chat/panels/DocxPreviewPanel'
import { XlsxPreviewPanel } from '@renderer/components/chat/panels/XlsxPreviewPanel'
import { LibraryDocument } from '@renderer/components/chat/panels/LibraryDocument'
import { MarkedNote, textLines } from '@renderer/components/chat/panels/MarkedNote'
import { BrowserPanel } from '@renderer/components/chat/panels/BrowserPanel'
import { GitHubPanel } from '@renderer/components/github/GitHubPanel'
import { EmbeddedBrowserPanel } from '@renderer/components/chat/panels/EmbeddedBrowserPanel'
import { native } from '@renderer/native'
import { ShellPanel } from '@renderer/components/chat/panels/ShellPanel'
import { EmptyState } from '@renderer/components/chat/panels/EmptyState'
import { KnowledgePanel } from '@renderer/components/chat/panels/KnowledgePanel'
import { WorkflowStepPanel } from '@renderer/components/chat/workflow/WorkflowStepPanel'
import { flattenRightPanels } from '@renderer/stores/ui'
import { WindowCloseIcon, WindowMaximizeIcon } from '@renderer/components/ui/WindowControlIcon'
import { FLOATING_PANEL_WIDTH, isFloatingColumn } from './floatingColumn'
import type { RightPanelInstance, RightPanelKind, RightPanelColumn } from '@renderer/stores/ui'
import { useTranslation } from 'react-i18next'
import { i18n } from '@renderer/i18n'

export function RightPanelHost() {
  const rightColumns = useUIStore((s) => s.rightColumns)
  const sidebarCollapsed = useUIStore((s) => s.sidebarCollapsed)
  const sidebarWidth = useUIStore((s) => s.sidebarWidth)
  const windowWidth = useUIStore((s) => s.windowWidth)
  const maximizedPanelId = useUIStore((s) => s.maximizedPanelId)
  const closeRightPanel = useUIStore((s) => s.closeRightPanel)
  const toggleMaximizePanel = useUIStore((s) => s.toggleMaximizePanel)

  if (rightColumns.length === 0) return null

  const maximized = maximizedPanelId ? flattenRightPanels(rightColumns).find((p) => p.id === maximizedPanelId) : undefined

  // A maximized panel is docked like the others and takes all the room under the title bar and beside the rail.
  if (maximized) {
    return (
      <div
        className="fixed bottom-0 right-0 top-[34px] z-[200] flex min-w-0 flex-col overflow-hidden border-l border-t border-[var(--border-soft)] bg-app-surface"
        style={{ left: sidebarCollapsed ? 'var(--sidebar-collapsed-width)' : 'var(--nav-width)' }}
      >
        <PanelFrame
          panel={maximized}
          isMaximized
          onClose={() => closeRightPanel(maximized.id)}
          onToggleMaximize={() => toggleMaximizePanel(maximized.id)}
        />
      </div>
    )
  }

  // A window too narrow for the chat and the panels side by side: the panels float over the chat instead of crushing it.
  const besideChat = windowWidth - sidebarNavWidth(sidebarWidth, sidebarCollapsed)
  const panelsWidth = rightColumns.reduce((total, column) => total + (isFloatingColumn(column) ? FLOATING_PANEL_WIDTH : column.width), 0)
  const overlay = besideChat - panelsWidth < MIN_CHAT_PANE_WIDTH
  return (
    <div
      className={overlay
        ? 'absolute inset-y-0 right-0 z-[45] flex max-w-full items-stretch'
        : 'relative z-40 flex h-full shrink-0 items-stretch'}
    >
      {rightColumns.map((column) => (
        <RightPanelColumnView key={column.id} column={column} maxWidth={overlay ? besideChat - 8 : undefined} overlay={overlay} />
      ))}
    </div>
  )
}

function RightPanelColumnView({ column, maxWidth, overlay }: { column: RightPanelColumn; maxWidth?: number; overlay?: boolean }) {
  const { t } = useTranslation('shell')
  const closeRightPanel = useUIStore((s) => s.closeRightPanel)
  const setRightPanelWidth = useUIStore((s) => s.setRightPanelWidth)
  const setRightPanelSplit = useUIStore((s) => s.setRightPanelSplit)
  const toggleMaximizePanel = useUIStore((s) => s.toggleMaximizePanel)
  const widthDrag = useRef<{ startX: number; startWidth: number } | null>(null)
  const splitDrag = useRef<{ startY: number; startSplit: number; containerHeight: number } | null>(null)

  function onWidthDragStart(e: React.MouseEvent) {
    e.preventDefault()
    widthDrag.current = { startX: e.clientX, startWidth: column.width }
    const onMove = (ev: MouseEvent) => {
      if (!widthDrag.current) return
      const delta = widthDrag.current.startX - ev.clientX
      setRightPanelWidth(column.id, widthDrag.current.startWidth + delta)
    }
    const onUp = () => {
      widthDrag.current = null
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
    }
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
  }

  function onSplitDragStart(e: React.MouseEvent, containerHeight: number) {
    e.preventDefault()
    splitDrag.current = { startY: e.clientY, startSplit: column.split, containerHeight }
    const onMove = (ev: MouseEvent) => {
      if (!splitDrag.current) return
      const delta = ev.clientY - splitDrag.current.startY
      setRightPanelSplit(column.id, splitDrag.current.startSplit + delta / splitDrag.current.containerHeight)
    }
    const onUp = () => {
      splitDrag.current = null
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
    }
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
  }

  const floating = isFloatingColumn(column)

  return (
    <div
      className={[
        'relative flex h-full min-w-0 flex-col',
        // The session cards are no card of their own: over the chat, only their group takes the shadow that lifts them off it.
        floating ? `bg-[var(--chat-bg)]${overlay ? ' shadow-[var(--shadow-large)]' : ''}` : ''
      ].join(' ')}
      style={{ width: `${Math.min(floating ? FLOATING_PANEL_WIDTH : column.width, maxWidth ?? Number.POSITIVE_INFINITY)}px` }}
    >
      {!floating && <div className="absolute bottom-0 left-[-5px] top-0 z-10 w-2 cursor-col-resize" onMouseDown={onWidthDragStart} aria-label={t('layout.rightPanelHost.dragToResize')} />}
      {/* A panel is docked beside the chat: from the title bar to the bottom of the window, square, set apart by a hairline. Only the
          session cards stay cards. Over the chat, a shadow says that it lies on top of it. */}
      <div
        className={floating
          ? 'flex min-h-0 flex-1 flex-col'
          : `flex min-h-0 flex-1 flex-col overflow-hidden border-l border-t border-[var(--border-soft)] bg-app-surface${overlay ? ' shadow-[var(--shadow-large)]' : ''}`}
      >
        {column.panels.map((panel, index) => (
          <div
            key={panel.id}
            className={`relative flex min-h-0 flex-col${index > 0 && !floating ? ' border-t border-[var(--border-soft)]' : ''}`}
            style={column.panels.length === 2 ? { flex: index === 0 ? column.split : 1 - column.split } : { flex: 1 }}
          >
            <PanelFrame
              panel={panel}
              isMaximized={false}
              onClose={() => closeRightPanel(panel.id)}
              onToggleMaximize={() => toggleMaximizePanel(panel.id)}
            />
            {column.panels.length === 2 && index === 0 && (
              <div
                className="absolute bottom-[-4px] left-0 right-0 z-20 h-2 cursor-row-resize"
                onMouseDown={(e) => onSplitDragStart(e, e.currentTarget.parentElement?.parentElement?.clientHeight ?? 600)}
                aria-label={t('layout.rightPanelHost.dragToResize')}
              />
            )}
          </div>
        ))}
      </div>
    </div>
  )
}

function PanelFrame({
  panel,
  isMaximized,
  onClose,
  onToggleMaximize,
}: {
  panel: RightPanelInstance
  isMaximized: boolean
  onClose: () => void
  onToggleMaximize: () => void
}) {
  // The plan panel renders its own full header (title, Edit toggle, status
  // badge, maximize, close) in one row - it owns state (edit mode, plan
  // status) that this generic frame has no access to, and a second
  // independent header here would just repeat the title underneath it.
  if (panel.kind === 'plan') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
        <PlanEditorPanelHost panel={panel} isMaximized={isMaximized} onClose={onClose} onToggleMaximize={onToggleMaximize} />
      </aside>
    )
  }

  // Files owns its header (the tree's button, refresh, maximize and close on
  // one row) instead of the generic frame below - see FilesPanel.tsx.
  if (panel.kind === 'files') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
        <FilesPanel
          // Another conversation's files are another panel: nothing of the former one is kept.
          key={panel.id}
          sessionId={panel.sessionId ?? ''}
          focusToolId={panel.focusToolId}
          focusPath={panel.focusPath}
          focusSeq={panel.focusSeq}
          isMaximized={isMaximized}
          onClose={onClose}
          onToggleMaximize={onToggleMaximize}
        />
      </aside>
    )
  }

  // The session panel is cards, not a window: its home has no header, and its pages carry a slim one of their own.
  if (panel.kind === 'computer') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--chat-bg)]">
        <ComputerPanel
          sessionId={panel.sessionId ?? ''}
          focusToolId={panel.focusToolId}
          isMaximized={isMaximized}
          onClose={onClose}
          onToggleMaximize={onToggleMaximize}
        />
      </aside>
    )
  }

  // GitHub carries its own header: the account, refresh, and the window controls.
  if (panel.kind === 'github') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
        <GitHubPanel sessionId={panel.sessionId ?? ''} isMaximized={isMaximized} onClose={onClose} onToggleMaximize={onToggleMaximize} />
      </aside>
    )
  }

  // The terminal too: its state, its two actions and the window controls share one row.
  if (panel.kind === 'shell') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
        <ShellPanel sessionId={panel.sessionId} isMaximized={isMaximized} onClose={onClose} onToggleMaximize={onToggleMaximize} />
      </aside>
    )
  }

  // The browser carries its window controls on its tabs row (see BrowserPanel.tsx): no title row above it, and no padding around the page.
  if (panel.kind === 'browser') {
    return (
      <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
        {native?.browser ? (
          <EmbeddedBrowserPanel
            url={panel.browserUrl}
            contextId={panel.sessionId ? `session:${panel.sessionId}` : 'chat'}
            isMaximized={isMaximized}
            onClose={onClose}
            onToggleMaximize={onToggleMaximize}
          />
        ) : (
          <BrowserPanel
            url={panel.browserUrl}
            contextId={panel.sessionId ? `session:${panel.sessionId}` : 'chat'}
            isMaximized={isMaximized}
            onClose={onClose}
            onToggleMaximize={onToggleMaximize}
          />
        )}
      </aside>
    )
  }

  return <GenericPanelFrame key={panel.id} panel={panel} isMaximized={isMaximized} onClose={onClose} onToggleMaximize={onToggleMaximize} />
}

// The frame of a panel that has no header of its own. A document opened from a collection also gets a button that swaps the viewer for the
// passages the document was indexed as.
function GenericPanelFrame({ panel, isMaximized, onClose, onToggleMaximize }: { panel: RightPanelInstance; isMaximized: boolean; onClose: () => void; onToggleMaximize: () => void }) {
  const { t } = useTranslation('shell')
  const [showIndex, setShowIndex] = useState(false)
  const indexSource = panel.indexSource
  return (
    <aside className="flex min-h-0 flex-1 flex-col overflow-hidden bg-app-surface">
      <div className="flex min-h-[46px] shrink-0 items-center justify-between gap-2 border-b border-app-border-subtle px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="flex size-[22px] shrink-0 items-center justify-center rounded-[7px] border border-app-border-subtle bg-app-primary-subtle text-[var(--accent-text)]">{renderPanelIcon(panel.kind)}</span>
          <div className="min-w-0">
            <h2 className="overflow-hidden text-ellipsis whitespace-nowrap text-[var(--font-size-base)] font-bold text-app-text">{panel.title}</h2>
            {panel.sourceLabel && <p className="mt-0.5 overflow-hidden text-ellipsis whitespace-nowrap text-[var(--font-size-2xs)] font-semibold uppercase tracking-[0.06em] text-app-text-muted">{panel.sourceLabel}</p>}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {indexSource && (
            <button
              className={[
                'mr-1 flex h-7 cursor-pointer items-center gap-1.5 rounded-[7px] border px-2.5 text-[12px] font-semibold transition-colors duration-150',
                showIndex ? 'border-transparent bg-[var(--accent-primary)] text-app-on-primary' : 'border-app-border-subtle bg-transparent text-app-text-secondary hover:bg-[var(--surface-hover)] hover:text-app-text'
              ].join(' ')}
              type="button"
              onClick={() => setShowIndex((shown) => !shown)}
              aria-pressed={showIndex}
              title={showIndex ? t('layout.rightPanelHost.backToTheDocument') : t('layout.rightPanelHost.thePassagesThisDocumentWas')}
            >
              <ListView size={13} />
              {showIndex ? t('layout.rightPanelHost.document') : t('layout.rightPanelHost.index')}
            </button>
          )}
          <button className="flex size-7 cursor-pointer items-center justify-center rounded-[7px] border-0 bg-transparent text-app-text-secondary transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text" type="button" onClick={onToggleMaximize} aria-label={isMaximized ? t('layout.rightPanelHost.restore') : t('layout.rightPanelHost.maximize')}>
            <WindowMaximizeIcon />
          </button>
          <button className="flex size-7 cursor-pointer items-center justify-center rounded-[7px] border-0 bg-transparent text-app-text-secondary transition-colors duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text" type="button" onClick={onClose}>
            <WindowCloseIcon />
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-auto bg-app-surface p-3">
        {/* The viewer stays mounted under the index, so coming back finds the page it was on. */}
        <div className={showIndex && indexSource ? 'hidden' : 'contents'}>{renderPanelBody(panel)}</div>
        {showIndex && indexSource && <DocumentIndexPanel corpusId={indexSource.corpusId} fileId={indexSource.fileId} />}
      </div>
    </aside>
  )
}

function renderPanelIcon(kind: RightPanelKind) {
  switch (kind) {
    case 'browser':
      return <Globe size={11} />
    case 'shell':
      // The user's own terminal.
      return <Terminal size={11} />
    case 'subagent':
    case 'workflowStep':
      return <Robot size={11} />
    case 'computer':
      return <Computer size={11} />
    case 'files':
      return <FileTextOne size={11} />
    case 'analysisTable':
    case 'analysisDashboard':
      return <ChartHistogram size={11} />
    case 'knowledge':
      return <Book size={11} />
    case 'plan':
      return <DocDetail size={11} />
    case 'pdf':
      return <FilePdf size={11} />
    case 'docx':
      return <FileWord size={11} />
    case 'xlsx':
      return <FileExcel size={11} />
    case 'pptx':
      return <DocDetail size={11} />
    case 'artifact':
      return <Code size={11} />
    default:
      return <FileTextOne size={11} />
  }
}

function renderPanelBody(panel: RightPanelInstance) {
  switch (panel.kind) {
    case 'computer':
      return <ComputerPanel sessionId={panel.sessionId ?? ''} focusToolId={panel.focusToolId} />
    case 'markdown':
      if (!panel.markdown) {
        return (
          <EmptyState
            title={i18n.t('shell:layout.rightPanelHost.empty.markdown.title')}
            description={i18n.t('shell:layout.rightPanelHost.empty.markdown.description')}
          />
        )
      }
      return panel.plainText ? (
        <MarkedNote highlight={panel.documentHighlight}>
          <pre className="m-0 whitespace-pre-wrap rounded-app-md border border-app-border-subtle bg-[var(--color-code-bg)] p-3 font-mono text-[var(--font-size-sm)] leading-relaxed text-[var(--color-code-fg)]">
            {panel.documentHighlight ? textLines(panel.markdown) : panel.markdown}
          </pre>
        </MarkedNote>
      ) : (
        <MarkedNote highlight={panel.documentHighlight}>
          <MarkdownView sessionId={panel.sessionId}>{panel.markdown}</MarkdownView>
        </MarkedNote>
      )
    case 'analysisDashboard':
      return <DashboardPanel project={panel.analyticsProject ?? ''} sessionId={panel.sessionId} />
    case 'analysisTable':
      return <AnalyticsTablePanel project={panel.analyticsProject ?? ''} id={panel.analyticsResult ?? ''} />
    case 'browser':
      return <BrowserPanel url={panel.browserUrl} contextId={panel.sessionId ? `session:${panel.sessionId}` : 'chat'} />
    case 'knowledge':
      return <KnowledgePanel results={panel.knowledgeResults ?? []} />
    case 'subagent':
      return <SubagentPanel sessionId={panel.sessionId ?? ''} toolUseId={panel.subagentToolUseId ?? ''} />
    case 'workflowStep':
      return <WorkflowStepPanel sessionId={panel.sessionId ?? ''} stepKey={panel.workflowStepKey ?? ''} />
    case 'pdf':
      return panel.documentFileId ? (
        <PDFViewerPanel fileId={panel.documentFileId} filename={panel.title} initialPage={panel.documentPage} highlight={panel.documentHighlight} />
      ) : (
        <EmptyState title={i18n.t('shell:layout.rightPanelHost.empty.pdf.title')} description={i18n.t('shell:layout.rightPanelHost.empty.pdf.description')} />
      )
    case 'docx':
      return panel.documentFileId ? (
        // A marked passage of a Word file is found in the page's own drawing, which keeps its paragraphs.
        panel.documentHighlight ? (
          <DocxPreviewPanel fileId={panel.documentFileId} filename={panel.title} highlight={panel.documentHighlight} />
        ) : (
          <LibraryDocument fileId={panel.documentFileId} viewer="docx" filename={panel.title} />
        )
      ) : (
        <EmptyState title={i18n.t('shell:layout.rightPanelHost.empty.docx.title')} description={i18n.t('shell:layout.rightPanelHost.empty.docx.description')} />
      )
    case 'xlsx':
      return panel.documentFileId ? (
        <XlsxPreviewPanel fileId={panel.documentFileId} filename={panel.title} highlight={panel.documentHighlight} />
      ) : (
        <EmptyState title={i18n.t('shell:layout.rightPanelHost.empty.xlsx.title')} description={i18n.t('shell:layout.rightPanelHost.empty.xlsx.description')} />
      )
    case 'pptx':
      return panel.documentFileId ? (
        <LibraryDocument fileId={panel.documentFileId} viewer="pptx" filename={panel.title} initialPage={panel.documentPage} highlight={panel.documentHighlight} />
      ) : (
        <EmptyState title={i18n.t('shell:layout.rightPanelHost.empty.pptx.title')} description={i18n.t('shell:layout.rightPanelHost.empty.pptx.description')} />
      )
    case 'artifact':
      if (panel.sessionId && panel.artifactPath && documentViewerFor(panel.artifactPath)) {
        // A document the agent made: faithful through a PDF when LibreOffice is there, the chat's own drawing otherwise.
        return <ArtifactDocumentPanel sessionId={panel.sessionId} path={panel.artifactPath} filename={panel.title} viewer={documentViewerFor(panel.artifactPath)!} />
      }
      return panel.sessionId && panel.artifactPath ? (
        <ArtifactPreviewPanel sessionId={panel.sessionId} path={panel.artifactPath} filename={panel.title} />
      ) : (
        <EmptyState title={i18n.t('shell:layout.rightPanelHost.empty.artifact.title')} description={i18n.t('shell:layout.rightPanelHost.empty.artifact.description')} />
      )
    default:
      return (
        <EmptyState
          title={panel.title || 'Right panel'}
          description={panel.note || 'Supplementary content will appear here.'}
        />
      )
  }
}

// Subscribes reactively to the plan session's pendingPermission, unlike a
// plain getState() snapshot (the previous implementation) which reads the
// store once and never updates again - since renderPanelBody is an ordinary
// function, not a component, that snapshot would only ever refresh if some
// unrelated state change happened to re-render RightPanelHost. A permission
// resolved elsewhere (e.g. via handlePermissionDecision in Conversation.tsx)
// could then leave this panel showing a stale "Proceed" button after the
// user had already approved or denied it.
function PlanEditorPanelHost({
  panel,
  isMaximized,
  onClose,
  onToggleMaximize,
}: {
  panel: RightPanelInstance
  isMaximized: boolean
  onClose: () => void
  onToggleMaximize: () => void
}) {
  const planSessionId = panel.sessionId ?? ''
  const pendingPermission = useSessionStore((s) =>
    planSessionId ? s.getAgentState(planSessionId).pendingPermission : null
  )
  const isExitPlanMode = pendingPermission?.toolName === 'exit_plan_mode'
  const pendingPerm = isExitPlanMode
    ? { toolUseId: pendingPermission.toolUseId }
    : null
  // No structured PlanDocument (agent called exit_plan_mode without
  // submit_plan): fall back to the raw plan text so PlanEditorPanel can
  // still render the same annotate/comment review experience.
  const rawContent = !panel.planId && isExitPlanMode
    ? (pendingPermission.toolInput.plan as string | undefined) ?? ''
    : undefined

  return (
    <PlanEditorPanel
      planId={panel.planId}
      sessionId={planSessionId}
      pendingPermission={pendingPerm}
      rawContent={rawContent}
      isMaximized={isMaximized}
      onClose={onClose}
      onToggleMaximize={onToggleMaximize}
    />
  )
}
