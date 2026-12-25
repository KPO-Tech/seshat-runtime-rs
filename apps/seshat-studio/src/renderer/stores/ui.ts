import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import { renamedStorage } from '@renderer/lib/renamedStorage'
import type { RAGSearchResult } from '@renderer/api/types'
import { useSessionStore } from '@renderer/stores/session'
import { foldForPage, restoreAfterPage, type PanelState } from '@renderer/components/layout/sidebar/tasksPanel'
import { keepNewestDurations } from '@renderer/components/chat/messages/thinkingTime'

const MAX_THINKING_DURATIONS = 400
const MAX_TURN_DURATIONS = 200
let focusRequests = 0

type Theme = 'light' | 'dark'
export type RightPanelKind = 'markdown' | 'subagent' | 'browser' | 'shell' | 'computer' | 'files' | 'knowledge' | 'plan' | 'pdf' | 'artifact' | 'docx' | 'xlsx' | 'pptx' | 'workflowStep' | 'github' | 'analysisTable' | 'analysisDashboard'
// auto = Smart, bypass = Autonomous (it still asks about dangers), full = Full access (turned on in the settings first, 27.4).
export type UIPermissionMode = 'onRequest' | 'auto' | 'bypass' | 'full'

type RightPanelFields = {
  kind: RightPanelKind
  title: string
  sourceLabel?: string
  markdown?: string
  // When true, `markdown` is rendered as plain preformatted text instead of
  // through MarkdownView - for genuinely plain-text attachments (.txt,
  // .csv, .json, ...) whose content shouldn't have Markdown syntax
  // (headings, lists, ...) interpreted just because it happens to look
  // like it. Real .md files and plan/artifact markdown leave this unset.
  plainText?: boolean
  documentPath?: string
  documentFileId?: string
  // The page a document opens on, when it is opened at a passage.
  documentPage?: number
  // The passage a citation points at: marked in the document, on the pages it covers.
  documentHighlight?: { text: string; pages: number[] }
  // The collection a document was opened from: set, the panel offers the passages the document was indexed as.
  indexSource?: { corpusId: string; fileId: string }
  // The web page an Artifact panel shows, relative to the session's folder or absolute inside it - see ArtifactPreviewPanel.tsx.
  artifactPath?: string
  browserUrl?: string
  agentNames?: string[]
  knowledgeResults?: RAGSearchResult[]
  note?: string
  sessionId?: string
  subagentToolUseId?: string
  // The workflow run and the index of its step record (`<run>#<index>`), for a step's own panel - not a sub-agent's call.
  workflowStepKey?: string
  planId?: string
  // A stored result of the analytics engine and the project it belongs to, for the table viewer (phase 33, 33.3b).
  analyticsProject?: string
  analyticsResult?: string
  // Which tool call the Computer or Files panel should focus on open - set
  // when a tool row is clicked from the chat transcript instead of
  // expanding inline (see ToolLineItem.tsx).
  focusToolId?: string
  // A file the Files panel should show, set when an answer points at one (a FileRef).
  focusPath?: string
  // Changes each time a panel is asked for a call or a file, the same one included.
  focusSeq?: number
}

// `width` is not a per-panel property - it belongs to the column a panel
// lives in. It's kept here only as an optional hint, used solely when this
// panel ends up creating a brand-new column.
// `readable` opens a panel of a kind that is not one at the width of the readable ones (half the room): a tool whose result is text to read.
// `fromAgent` marks a panel opened by what the agent does, not by the person: it never takes the place of the GitHub panel.
export type RightPanelPayload = Partial<RightPanelFields> & { kind: RightPanelKind; title: string; width?: number; readable?: boolean; fromAgent?: boolean }

// A single open panel. `id` is a stable identity key (not random) so
// re-opening "the same" panel (e.g. Computer for a session that's
// already open) updates it in place instead of pushing a duplicate.
export type RightPanelInstance = RightPanelFields & { id: string; openedAt: number }

export function buildRightPanelId(panel: { kind: RightPanelKind; sessionId?: string; planId?: string; subagentToolUseId?: string; workflowStepKey?: string; documentFileId?: string; artifactPath?: string; analyticsProject?: string; analyticsResult?: string }): string {
  return `${panel.kind}:${panel.sessionId ?? ''}:${panel.planId ?? panel.subagentToolUseId ?? panel.workflowStepKey ?? panel.documentFileId ?? panel.artifactPath ?? (panel.analyticsResult ? `${panel.analyticsProject ?? ''}/${panel.analyticsResult}` : '')}`
}

// A column of 1-2 vertically-stacked panels. Never stored empty - a column
// is dropped from the array the instant its last panel closes, which is
// what makes an emptied column disappear rather than leave a gap.
export type RightPanelColumn = {
  id: string
  panels: RightPanelInstance[]
  width: number
  split: number
}

export function flattenRightPanels(columns: RightPanelColumn[]): RightPanelInstance[] {
  return columns.flatMap((c) => c.panels)
}

// Panels that must never be silently evicted/merged away: a streaming
// Computer or Files panel (losing visibility into an active turn would be
// worse than losing a read-only panel).
function isRightPanelPinned(p: RightPanelInstance): boolean {
  return (p.kind === 'computer' || p.kind === 'files') && !!p.sessionId && useSessionStore.getState().isSessionStreaming(p.sessionId)
}

// "Document" panels (readable content, as opposed to process/monitoring
// panels like Computer, a sub-agent trace, or a browser trace) - see
// openRightPanel: opening one of these replaces another already-open
// document if there is one, in place, without touching any non-document
// panel. Keeps a document's own space "yours" across however many you open
// in a row, while something like Computer a user deliberately kept
// open stays put instead of being silently evicted to make room.
const DOCUMENT_PANEL_KINDS: ReadonlySet<RightPanelKind> = new Set(['pdf', 'docx', 'xlsx', 'pptx', 'markdown', 'plan', 'artifact', 'analysisTable', 'analysisDashboard'])
const READABLE_PANEL_KINDS: ReadonlySet<RightPanelKind> = new Set(['browser', 'shell', 'files', 'github', ...DOCUMENT_PANEL_KINDS])

const RIGHT_PANEL_STACK_LIMIT = 1
// Note: with this at 1, rightPanelColumnLimit below always returns 1
// regardless of window width - the "2-column grid... reserved for
// genuinely large/desktop monitors" the comment two lines down describes is
// currently unreachable. Left as-is rather than guessed at (changing it to
// 2 enables real new layout behavior this pass couldn't visually verify) -
// flagged for a product decision on whether 2-column mode is meant to be
// live or is deliberately paused.
const RIGHT_PANEL_WIDE_COLUMN_LIMIT = 1
// A lone open column can go up to 960px (RIGHT_PANEL_WIDTH_SOLO.max below);
// once a 2nd column opens, both clamp into this tighter range so the chat
// pane never gets crushed. This static range alone is only safe on a
// wide-enough window, though - see clampRightPanelWidth below for the
// dynamic top-up that protects small windows too.
const RIGHT_PANEL_WIDTH_SOLO = { min: 320, max: 960 }
const RIGHT_PANEL_WIDTH_SHARED = { min: 280, max: 480 }
// The GitHub panel is a workspace of its own: it opens as wide as the browser's panel and can be dragged as wide as the
// chat's floor allows.
// A newly-opened column's default width is this fraction of the window,
// not a flat pixel value - so a panel opened on a small laptop window
// doesn't start out crushing the chat pane, and one opened on an ultrawide
// doesn't start out looking lost. Existing columns are rescaled by the same
// idea (proportionally, not to this exact ratio) whenever the window
// itself resizes, see setWindowWidth.
const RIGHT_PANEL_WIDTH_RATIO = 0.28
// Below this window width, only 1 column (max 2 panels) is allowed. The
// 2-column grid is reserved for genuinely large/desktop monitors so the
// chat pane is never squeezed on a smaller laptop screen.
const RIGHT_PANEL_COLUMN_BREAKPOINT = 1600
// Below this window width the sidebar folds by itself, the person's choice kept for when the window grows again, and a
// side panel that would leave the chat less than MIN_CHAT_PANE_WIDTH floats over it (see RightPanelHost).
export const COMPACT_WINDOW_WIDTH = 960

export function isCompactWidth(windowWidth: number): boolean {
  return windowWidth < COMPACT_WINDOW_WIDTH
}

function rightPanelColumnLimit(windowWidth: number): number {
  return windowWidth >= RIGHT_PANEL_COLUMN_BREAKPOINT ? RIGHT_PANEL_WIDE_COLUMN_LIMIT : 1
}

function rightPanelTotalLimit(windowWidth: number): number {
  return rightPanelColumnLimit(windowWidth) * RIGHT_PANEL_STACK_LIMIT
}

// The user can drag the tasks panel's edge between these bounds; the rail of icons beside it never changes width.
// The current value is mirrored here (and into --sidebar-width) because the right-panel clamp below runs inside store
// actions, not components, so it can't read the DOM.
const SIDEBAR_MIN_WIDTH = 208
const SIDEBAR_MAX_WIDTH = 360
export const SIDEBAR_DEFAULT_WIDTH = 240
export const SIDEBAR_COLLAPSED_WIDTH = 56
// The gap between the rail and the tasks panel, and between the panel and the page (the two of `--nav-width`).
const SIDEBAR_PANEL_GAP = 8
let currentSidebarWidth = SIDEBAR_DEFAULT_WIDTH

// The room the left navigation takes: the rail, then the tasks panel with its gaps when it is open (meant to match
// `--nav-width` in tailwind.css, which the page's padding and the panels' left edge use).
export function sidebarNavWidth(width: number, collapsed: boolean): number {
  return collapsed ? SIDEBAR_COLLAPSED_WIDTH : SIDEBAR_COLLAPSED_WIDTH + SIDEBAR_PANEL_GAP + width + SIDEBAR_PANEL_GAP
}

function clampSidebarWidth(width: number): number {
  return Math.round(Math.max(SIDEBAR_MIN_WIDTH, Math.min(width, SIDEBAR_MAX_WIDTH)))
}

function applySidebarWidth(width: number) {
  currentSidebarWidth = width
  if (typeof document !== 'undefined') document.documentElement.style.setProperty('--sidebar-width', `${width}px`)
}
// The chat pane has to stay readable at this floor, not just wide enough
// for its narrowest controls. 460 is the width the chat pane actually renders at
// once the right panel column hits its own static SOLO max (RIGHT_PANEL_WIDTH_SOLO.max,
// 960 - this comment said 720px, stale since that constant changed) on a
// normal-sized window - i.e. the reduction a user already sees and finds
// acceptable day-to-day. Without this floor, shrinking the window all the
// way down to the window's own minimum width (1100, see src-tauri/tauri.conf.json) let the
// dynamic cap below keep growing the panel past that point, crushing the
// chat pane down to as little as ~260px - narrower than the window ever
// showed it at a normal size. This keeps the floor at exactly the pane
// width already considered normal, all the way down to the smallest the
// OS window can ever be.
export const MIN_CHAT_PANE_WIDTH = 460
// This is a *manual drag-resize* ceiling only - it never applies to a
// panel's default width when it first opens (see RIGHT_PANEL_WIDTH_RATIO/
// defaultWidth in openRightPanel, which is computed independently and
// never routed through this clamp). Dragging a panel wider used to be able
// to squeeze the chat pane down to roughly half the available width; the
// chat pane should be enlargeable the *other* way too, down to as little as
// 1/4 of the available width (i.e. a panel can grow up to 3/4) - this is
// the floor that guarantees it, on top of (not instead of) the existing
// flat MIN_CHAT_PANE_WIDTH floor below - whichever of the two protects more
// room wins. In practice this fraction only binds on very wide/ultrawide
// windows; on normal windows the flat MIN_CHAT_PANE_WIDTH floor and the
// static SOLO/SHARED max above are what actually decide the ceiling.
const CHAT_MIN_FRACTION = 0.25

// The actual width a right-panel column is allowed to take: the static
// SOLO/SHARED range, further capped by whatever the window can spare once
// the sidebar and a usable chat pane are accounted for. On a large/maximized
// window the dynamic cap is always well above the static max, so behavior
// there is unchanged (this was already tuned and correct) - it only bites
// on a small window, which is exactly the case that was breaking.
function clampRightPanelWidth(width: number, windowWidth: number, sidebarCollapsed: boolean, columnCount: number, workspace = false): number {
  const range = columnCount > 1 ? RIGHT_PANEL_WIDTH_SHARED : workspace ? { ...RIGHT_PANEL_WIDTH_SOLO, max: Number.POSITIVE_INFINITY } : RIGHT_PANEL_WIDTH_SOLO
  const sidebarWidth = sidebarNavWidth(currentSidebarWidth, sidebarCollapsed)
  const available = windowWidth - sidebarWidth
  const chatFloor = Math.max(MIN_CHAT_PANE_WIDTH, available * CHAT_MIN_FRACTION)
  const dynamicMax = Math.max(240, available - chatFloor)
  const effectiveMax = Math.min(range.max, dynamicMax)
  const effectiveMin = Math.min(range.min, effectiveMax)
  return Math.round(Math.max(effectiveMin, Math.min(width, effectiveMax)))
}

function isWorkspaceColumn(column: { panels: { kind: RightPanelKind }[] }): boolean {
  return column.panels.some((panel) => panel.kind === 'github')
}

function defaultRightPanelWidth(kind: RightPanelKind, windowWidth: number, sidebarCollapsed: boolean, readable = false): number {
  const sidebarWidth = sidebarNavWidth(currentSidebarWidth, sidebarCollapsed)
  const available = Math.max(0, windowWidth - sidebarWidth)
  // A dashboard is a grid to look at whole: it opens as wide as a panel can be dragged.
  if (kind === 'analysisDashboard') return clampRightPanelWidth(Number.POSITIVE_INFINITY, windowWidth, sidebarCollapsed, 1)
  const preferred = readable || READABLE_PANEL_KINDS.has(kind)
    ? available * 0.5
    : windowWidth * RIGHT_PANEL_WIDTH_RATIO
  return clampRightPanelWidth(preferred, windowWidth, sidebarCollapsed, 1)
}

type LightboxImage = { url: string; filename: string }

type UIState = {
  theme: Theme
  // Whether the tasks panel beside the rail is folded now (the rail of icons stays whatever happens): the person's choice,
  // or folded by a compact window.
  sidebarCollapsed: boolean
  // The person's own choice, kept while a compact window folds the sidebar.
  sidebarChoice: boolean
  // Whether the panel is folded because the page the person is on has no use for it (not kept: a start on a page folds it again).
  sidebarFoldedByPage: boolean
  sidebarWidth: number
  rightColumns: RightPanelColumn[]
  maximizedPanelId: string | null
  lightboxImage: LightboxImage | null
  windowWidth: number
  permissionMode: UIPermissionMode
  /** Whether full access was turned on in the settings: read from the backend, not kept here. */
  fullAccessEnabled: boolean
  setFullAccessEnabled: (enabled: boolean) => void
  thinkingExpansion: Record<string, boolean>
  // Seconds each thought took, by thinkingKey: measured in the client while it was written, since nothing stamps it.
  thinkingDurations: Record<string, number>
  // Whether a finished turn folds its steps behind a "Worked for ..." header: the person's choice, or `null` while they have made none
  // (automatic: on in the Home chat, where the answer is what is read, off in a project, where the trace of the turn often is).
  condenseChoice: boolean | null
  // How much of a run of steps is open before the reader asks: the person's choice, or `null` (none made: Standard).
  stepDetailChoice: 'compact' | 'standard' | 'detailed' | null
  // The runs the person opened or folded, by session and first call: the choice outlives the line being drawn again.
  runExpansion: Record<string, boolean>
  // Whether each turn's header is open, by turn key, and the seconds each turn took.
  turnExpansion: Record<string, boolean>
  turnDurations: Record<string, number>
  // Answers already submitted within a still-open ask_user_question call,
  // keyed by `${toolUseId}:${questionIndex}` - AskUserPanel's own local
  // state doesn't survive it, since the panel unmounts and remounts between
  // each question (Conversation.tsx's pendingAskUser goes briefly null the
  // moment an answer is submitted, until the backend's next prompt for the
  // same tool call arrives). Session-scoped in spirit but harmless to
  // persist - answers are per tool_use_id, never reused across calls.
  askUserAnswers: Record<string, string>
  // Signatures (see lib/permissionSignature.ts) the user has marked "always
  // allow" from a PermissionCard - future matching tool.permission_required
  // events are auto-approved without ever showing the card again. Persisted
  // (not session-scoped) since "always" is what the user asked for - see
  // DataControlsSettings for the one way to clear this. For edit_file/
  // write_file, the signature includes the actual proposed content, not
  // just the path, so approving one edit never silently approves a later,
  // different edit to the same file.
  rememberedApprovals: Record<string, boolean>
  openLightbox: (image: LightboxImage) => void
  closeLightbox: () => void
  toggleSidebar: () => void
  setSidebarCollapsed: (v: boolean) => void
  /** A page with no use for the tasks panel was opened, or the one that had folded it was left. */
  foldSidebarForPage: () => void
  restoreSidebarAfterPage: () => void
  setSidebarWidth: (width: number) => void
  setWindowWidth: (width: number) => void
  openRightPanel: (panel: RightPanelPayload) => void
  closeRightPanel: (id: string) => void
  closeAllRightPanels: () => void
  closeRightPanelsForSession: (sessionId: string) => void
  setRightPanelWidth: (columnId: string, width: number) => void
  setRightPanelSplit: (columnId: string, ratio: number) => void
  toggleMaximizePanel: (id: string) => void
  setTheme: (t: Theme) => void
  toggleTheme: () => void
  applyTheme: () => void
  togglePermissionMode: () => void
  setPermissionMode: (mode: UIPermissionMode) => void
  setThinkingExpansion: (thinkingId: string, expanded: boolean) => void
  setThinkingDuration: (key: string, seconds: number) => void
  setTurnExpansion: (key: string, expanded: boolean) => void
  setRunExpansion: (key: string, expanded: boolean) => void
  setTurnDuration: (key: string, seconds: number) => void
  setCondenseChoice: (value: boolean | null) => void
  setStepDetailChoice: (value: 'compact' | 'standard' | 'detailed' | null) => void
  setAskUserAnswer: (key: string, value: string) => void
  rememberApproval: (signature: string) => void
  forgetApproval: (signature: string) => void
  clearAllApprovals: () => void
}

/** The panel's state as the pure rules read it. */
function panelOf(s: UIState): PanelState {
  return { collapsed: s.sidebarCollapsed, foldedByPage: s.sidebarFoldedByPage, choice: s.sidebarChoice, compact: isCompactWidth(s.windowWidth) }
}

export const useUIStore = create<UIState>()(
  persist(
    (set, get) => ({
      theme: 'dark',
      sidebarCollapsed: false,
      sidebarChoice: false,
      sidebarFoldedByPage: false,
      sidebarWidth: SIDEBAR_DEFAULT_WIDTH,
      rightColumns: [],
      maximizedPanelId: null,
      lightboxImage: null,
      windowWidth: typeof window !== 'undefined' ? window.innerWidth : RIGHT_PANEL_COLUMN_BREAKPOINT,
      // "onRequest" ("Ask First") is retired from the UI toggle - default to
      // "auto" ("Smart"). See ChatInput.tsx's PERMISSION_CYCLE comment.
      permissionMode: 'auto',
      fullAccessEnabled: false,
      setFullAccessEnabled: (enabled) => set((s) => ({ fullAccessEnabled: enabled, permissionMode: !enabled && s.permissionMode === 'full' ? 'bypass' : s.permissionMode })),
      thinkingExpansion: {},
      thinkingDurations: {},
      condenseChoice: null,
      stepDetailChoice: null,
      turnExpansion: {},
      runExpansion: {},
      turnDurations: {},
      askUserAnswers: {},
      rememberedApprovals: {},

      openLightbox: (image) => set({ lightboxImage: image }),
      closeLightbox: () => set({ lightboxImage: null }),

      // In a compact window, opening the sidebar is for now: the choice kept is the one made in a wide window.
      toggleSidebar: () =>
        set((s) => ({
          sidebarCollapsed: !s.sidebarCollapsed,
          sidebarChoice: isCompactWidth(s.windowWidth) ? s.sidebarChoice : !s.sidebarCollapsed,
          // The person's own action takes over from the page's.
          sidebarFoldedByPage: false,
        })),
      setSidebarCollapsed: (v) =>
        set((s) => ({
          sidebarCollapsed: v,
          sidebarChoice: isCompactWidth(s.windowWidth) ? s.sidebarChoice : v,
          sidebarFoldedByPage: false,
        })),
      // A page folds the panel without touching the person's choice, and gives it back when a page that keeps it opens.
      foldSidebarForPage: () =>
        set((s) => {
          const next = foldForPage(panelOf(s))
          return { sidebarCollapsed: next.collapsed, sidebarFoldedByPage: next.foldedByPage }
        }),
      restoreSidebarAfterPage: () =>
        set((s) => {
          const next = restoreAfterPage(panelOf(s))
          return { sidebarCollapsed: next.collapsed, sidebarFoldedByPage: next.foldedByPage }
        }),
      setSidebarWidth: (width) => {
        const next = clampSidebarWidth(width)
        applySidebarWidth(next)
        set({ sidebarWidth: next })
      },

      setWindowWidth: (width) =>
        set((s) => {
          // Crossing into a compact window folds the sidebar; leaving it gives back the person's choice.
          const compactNow = isCompactWidth(width)
          const sidebar =
            compactNow === isCompactWidth(s.windowWidth)
              ? {}
              : { sidebarCollapsed: compactNow || s.sidebarChoice || s.sidebarFoldedByPage }
          // Keeps each open column at roughly the same proportion of the
          // window it already had, instead of a fixed pixel width that
          // would start crushing the chat pane as the window shrinks (or
          // look lost as it grows) - re-clamped to whichever range applies
          // for the current column count either way.
          const ratio = width / s.windowWidth
          const rescale = (columns: RightPanelColumn[]) => {
            if (!Number.isFinite(ratio) || ratio === 1) return columns
            return columns.map((c) => ({
              ...c,
              width: clampRightPanelWidth(c.width * ratio, width, s.sidebarCollapsed, columns.length, isWorkspaceColumn(c)),
            }))
          }

          if (rightPanelColumnLimit(width) >= RIGHT_PANEL_WIDE_COLUMN_LIMIT || s.rightColumns.length <= 1) {
            return { ...sidebar, windowWidth: width, rightColumns: rescale(s.rightColumns) }
          }
          // Window dropped below the breakpoint with 2 columns open - merge
          // everything into a single column, evicting down to 2 panels with
          // the same pin-aware rule used everywhere else, so the user always
          // lands in a valid single-column state automatically.
          const pool = flattenRightPanels(s.rightColumns).sort((a, b) => a.openedAt - b.openedAt)
          const isPinned = isRightPanelPinned
          while (pool.length > rightPanelTotalLimit(width)) {
            const victimIndex = pool.findIndex((p) => !isPinned(p))
            pool.splice(victimIndex === -1 ? 0 : victimIndex, 1)
          }
          const survivorIds = new Set(pool.map((p) => p.id))
          const mergedColumn: RightPanelColumn = {
            id: s.rightColumns[0].id,
            panels: pool,
            width: Math.max(RIGHT_PANEL_WIDTH_SOLO.min, Math.min(s.rightColumns[0].width, RIGHT_PANEL_WIDTH_SOLO.max)),
            split: s.rightColumns[0].split,
          }
          return {
            ...sidebar,
            windowWidth: width,
            rightColumns: rescale([mergedColumn]),
            maximizedPanelId: s.maximizedPanelId && survivorIds.has(s.maximizedPanelId) ? s.maximizedPanelId : null,
          }
        }),

      openRightPanel: (payload) =>
        set((s) => {
          const { readable = false, fromAgent = false, ...asked } = payload
          // What a panel is asked to show replaces what it was asked before, and counts as a new request.
          const panel = asked.focusToolId || asked.focusPath ? { ...asked, focusToolId: asked.focusToolId, focusPath: asked.focusPath, focusSeq: ++focusRequests } : asked
          const id = buildRightPanelId(panel)
          // The person is reading GitHub: what the agent does opens nothing over it.
          if (fromAgent && panel.kind !== 'github' && s.rightColumns.some(isWorkspaceColumn)) return s
          // With room for one column, the session's panel would take the place of the page the agent is browsing, which
          // only the browser shows live: a turn often makes its task list as it starts browsing.
          if (fromAgent && panel.kind === 'computer' && rightPanelColumnLimit(s.windowWidth) === 1
            && s.rightColumns.some((c) => c.panels.some((p) => p.kind === 'browser'))) return s

          // Auto-opened Computer panel tracks "the conversation you're
          // currently viewing" - without this, navigating between
          // conversations silently accumulates Computer panels (each
          // conversation's mount effect opens its own, nothing ever closes
          // the previous one) that all look identical since none show which
          // session they belong to. A Computer panel for a session that's
          // actively streaming stays put (isRightPanelPinned) so switching
          // away from a running turn doesn't lose visibility into it.
          let rightColumns = s.rightColumns
          if (panel.kind === 'computer' && panel.sessionId) {
            rightColumns = rightColumns
              .map((c) => ({
                ...c,
                panels: c.panels.filter(
                  (p) => !(p.kind === 'computer' && p.sessionId !== panel.sessionId && !isRightPanelPinned(p))
                ),
              }))
              .filter((c) => c.panels.length > 0)
          }

          // Dedup - identity match updates in place wherever it currently
          // lives, without moving it or touching its column's width/split.
          for (let ci = 0; ci < rightColumns.length; ci++) {
            const pi = rightColumns[ci].panels.findIndex((p) => p.id === id)
            if (pi === -1) continue
            const nextColumns = [...rightColumns]
            const nextPanels = [...nextColumns[ci].panels]
            nextPanels[pi] = { ...nextPanels[pi], ...panel, id }
            nextColumns[ci] = {
              ...nextColumns[ci],
              // A document opened again (at another citation) keeps the width the person gave it.
              width: DOCUMENT_PANEL_KINDS.has(panel.kind)
                ? (panel.width ?? nextColumns[ci].width)
                : READABLE_PANEL_KINDS.has(panel.kind) || readable
                  ? (panel.width ?? defaultRightPanelWidth(panel.kind, s.windowWidth, s.sidebarCollapsed, readable))
                  : nextColumns[ci].width,
              panels: nextPanels,
            }
            return { rightColumns: nextColumns }
          }

          const instance: RightPanelInstance = { ...panel, id, openedAt: Date.now() }
          const isDocument = DOCUMENT_PANEL_KINDS.has(panel.kind)
          const columnLimit = rightPanelColumnLimit(s.windowWidth)

          // A new document replaces another already-open document in
          // place (same column/slot, same width - respects a manual
          // resize made in between), leaving every non-document panel
          // (Computer, a sub-agent trace, a browser trace, ...)
          // untouched - see DOCUMENT_PANEL_KINDS. Falls through when no
          // document is currently open.
          if (isDocument) {
            for (let ci = 0; ci < rightColumns.length; ci++) {
              const pi = rightColumns[ci].panels.findIndex((p) => DOCUMENT_PANEL_KINDS.has(p.kind))
              if (pi === -1) continue
              const nextColumns = [...rightColumns]
              const nextPanels = [...nextColumns[ci].panels]
              nextPanels[pi] = instance
              nextColumns[ci] = {
                ...nextColumns[ci],
                width: panel.width ?? defaultRightPanelWidth(panel.kind, s.windowWidth, s.sidebarCollapsed, readable),
                panels: nextPanels,
              }
              return { rightColumns: nextColumns }
            }
          }

          // Keep the right side to one readable panel at a time. Opening a
          // new browser/document/monitor replaces the current panel instead
          // of splitting the column vertically into cramped halves.
          if (columnLimit === 1) {
            const column: RightPanelColumn = {
              id: rightColumns[0]?.id ?? crypto.randomUUID(),
              panels: [instance],
              width: panel.width ?? defaultRightPanelWidth(panel.kind, s.windowWidth, s.sidebarCollapsed, readable),
              split: 0.5,
            }
            return { rightColumns: [column] }
          }

          // First column, left-to-right, with room.
          const roomIndex = rightColumns.findIndex((c) => c.panels.length < RIGHT_PANEL_STACK_LIMIT)
          if (roomIndex !== -1) {
            const nextColumns = [...rightColumns]
            nextColumns[roomIndex] = { ...nextColumns[roomIndex], panels: [...nextColumns[roomIndex].panels, instance] }
            return { rightColumns: nextColumns }
          }

          // No column has room - open a new one, if under the column cap.
          // The cap itself is only 2 on wide-enough windows; smaller windows
          // stay single-column so the chat pane is never squeezed.
          if (rightColumns.length < columnLimit) {
            const defaultWidth = Math.round(
              defaultRightPanelWidth(panel.kind, s.windowWidth, s.sidebarCollapsed, readable)
            )
            const column: RightPanelColumn = {
              id: crypto.randomUUID(),
              panels: [instance],
              width: panel.width ?? defaultWidth,
              split: 0.5,
            }
            const opensSecondColumn = rightColumns.length + 1 >= RIGHT_PANEL_WIDE_COLUMN_LIMIT
            // A 2nd column just opened - re-clamp every column into the
            // tighter shared range so two columns can never crush the chat.
            const nextColumns = opensSecondColumn
              ? [...rightColumns, column].map((c) => ({
                  ...c,
                  width: Math.max(RIGHT_PANEL_WIDTH_SHARED.min, Math.min(c.width, RIGHT_PANEL_WIDTH_SHARED.max)),
                }))
              : [...rightColumns, column]
            return { rightColumns: nextColumns }
          }

          // All slots (2 columns x 2 panels) are full - evict from the
          // whole pool, not a specific column: every column is equally full
          // at this point, so any freed slot anywhere is valid room.
          // Evict the oldest panel that isn't a pinned Computer panel (its
          // session actively streaming a turn); if all of them are pinned,
          // the oldest yields anyway - same tie-break spirit as the
          // 2-panel case, generalized to the full pool.
          const isPinned = isRightPanelPinned
          const pool: { ci: number; pi: number; panel: RightPanelInstance }[] = []
          rightColumns.forEach((c, ci) => c.panels.forEach((p, pi) => pool.push({ ci, pi, panel: p })))
          pool.sort((a, b) => a.panel.openedAt - b.panel.openedAt)
          const victim = pool.find((loc) => !isPinned(loc.panel)) ?? pool[0]

          const nextColumns = rightColumns.map((c, ci) => {
            if (ci !== victim.ci) return c
            const nextPanels = [...c.panels]
            nextPanels[victim.pi] = instance
            return {
              ...c,
              width: panel.width ?? defaultRightPanelWidth(panel.kind, s.windowWidth, s.sidebarCollapsed, readable),
              panels: nextPanels,
            }
          })
          return { rightColumns: nextColumns }
        }),

      closeRightPanel: (id) =>
        set((s) => {
          const rightColumns = s.rightColumns
            .map((c) => ({ ...c, panels: c.panels.filter((p) => p.id !== id) }))
            .filter((c) => c.panels.length > 0)
          return { rightColumns, maximizedPanelId: s.maximizedPanelId === id ? null : s.maximizedPanelId }
        }),

      closeAllRightPanels: () => set({ rightColumns: [], maximizedPanelId: null }),

      closeRightPanelsForSession: (sessionId) =>
        set((s) => {
          const removedIds = new Set(flattenRightPanels(s.rightColumns).filter((p) => p.sessionId === sessionId).map((p) => p.id))
          const rightColumns = s.rightColumns
            .map((c) => ({ ...c, panels: c.panels.filter((p) => p.sessionId !== sessionId) }))
            .filter((c) => c.panels.length > 0)
          return {
            rightColumns,
            maximizedPanelId: s.maximizedPanelId && removedIds.has(s.maximizedPanelId) ? null : s.maximizedPanelId,
          }
        }),

      setRightPanelWidth: (columnId, width) =>
        set((s) => ({
          rightColumns: s.rightColumns.map((c) =>
            c.id === columnId
              ? { ...c, width: clampRightPanelWidth(width, s.windowWidth, s.sidebarCollapsed, s.rightColumns.length, isWorkspaceColumn(c)) }
              : c
          ),
        })),

      setRightPanelSplit: (columnId, ratio) =>
        set((s) => ({
          rightColumns: s.rightColumns.map((c) =>
            c.id === columnId ? { ...c, split: Math.max(0.2, Math.min(ratio, 0.8)) } : c
          ),
        })),

      toggleMaximizePanel: (id) =>
        set((s) => ({ maximizedPanelId: s.maximizedPanelId === id ? null : id })),

      setTheme: (t) => {
        set({ theme: t })
        document.documentElement.setAttribute('data-theme', t)
        document.documentElement.setAttribute('data-color-scheme', 'default')
        // Arco Design keys its own dark/light switch off body[arco-theme],
        // entirely separate from our own data-theme on <html> - never wired
        // together before now, despite AGENTS.md previously (incorrectly)
        // claiming it already was.
        document.body.setAttribute('arco-theme', t === 'dark' ? 'dark' : 'light')
      },

      toggleTheme: () => get().setTheme(get().theme === 'dark' ? 'light' : 'dark'),

      // Two-mode cycle only - "onRequest" ("Ask First") is retired, see
      // ChatInput.tsx's PERMISSION_CYCLE comment.
      togglePermissionMode: () =>
        set((s) => ({
          permissionMode: s.permissionMode === 'auto' ? 'bypass' : 'auto',
        })),

      setPermissionMode: (mode) => set({ permissionMode: mode }),

      setThinkingExpansion: (thinkingId, expanded) =>
        set((s) => ({
          thinkingExpansion: {
            ...s.thinkingExpansion,
            [thinkingId]: expanded,
          },
        })),

      setThinkingDuration: (key, seconds) =>
        set((s) => ({ thinkingDurations: keepNewestDurations({ ...s.thinkingDurations, [key]: seconds }, MAX_THINKING_DURATIONS) })),

      setTurnExpansion: (key, expanded) =>
        set((s) => {
          const next = { ...s.turnExpansion, [key]: expanded }
          const keys = Object.keys(next)
          for (const old of keys.slice(0, Math.max(0, keys.length - MAX_TURN_DURATIONS))) delete next[old]
          return { turnExpansion: next }
        }),

      setRunExpansion: (key, expanded) =>
        set((s) => {
          const next = { ...s.runExpansion, [key]: expanded }
          const keys = Object.keys(next)
          for (const old of keys.slice(0, Math.max(0, keys.length - MAX_TURN_DURATIONS))) delete next[old]
          return { runExpansion: next }
        }),

      setTurnDuration: (key, seconds) =>
        set((s) => ({ turnDurations: keepNewestDurations({ ...s.turnDurations, [key]: seconds }, MAX_TURN_DURATIONS) })),

      setCondenseChoice: (value) => set({ condenseChoice: value }),
      setStepDetailChoice: (value) => set({ stepDetailChoice: value }),

      setAskUserAnswer: (key, value) =>
        set((s) => ({
          askUserAnswers: {
            ...s.askUserAnswers,
            [key]: value,
          },
        })),

      rememberApproval: (signature) =>
        set((s) => ({
          rememberedApprovals: { ...s.rememberedApprovals, [signature]: true },
        })),

      forgetApproval: (signature) =>
        set((s) => {
          const next = { ...s.rememberedApprovals }
          delete next[signature]
          return { rememberedApprovals: next }
        }),

      clearAllApprovals: () => set({ rememberedApprovals: {} }),

      applyTheme: () => {
        const { theme } = get()
        document.documentElement.setAttribute('data-theme', theme)
        document.documentElement.setAttribute('data-color-scheme', 'default')
        document.body.setAttribute('arco-theme', theme === 'dark' ? 'dark' : 'light')
      },
    }),
    {
      name: 'seshat-prefs',
      storage: renamedStorage('seshat-ui-prefs'),
      onRehydrateStorage: () => (state) => {
        if (!state) return
        applySidebarWidth(clampSidebarWidth(state.sidebarWidth ?? SIDEBAR_DEFAULT_WIDTH))
        // The stored `sidebarCollapsed` is the person's choice; a compact window folds the sidebar whatever it is.
        const choice = state.sidebarCollapsed
        const width = typeof window !== 'undefined' ? window.innerWidth : state.windowWidth
        queueMicrotask(() => useUIStore.setState({ sidebarChoice: choice, sidebarCollapsed: isCompactWidth(width) || choice }))
      },
      partialize: (s) => ({
        theme: s.theme,
        // Stored under its old name: the choice, not what a compact window shows.
        sidebarCollapsed: s.sidebarChoice,
        sidebarWidth: s.sidebarWidth,
        permissionMode: s.permissionMode,
        thinkingExpansion: s.thinkingExpansion,
        thinkingDurations: s.thinkingDurations,
        condenseChoice: s.condenseChoice,
        stepDetailChoice: s.stepDetailChoice,
        turnExpansion: s.turnExpansion,
        runExpansion: s.runExpansion,
        turnDurations: s.turnDurations,
        askUserAnswers: s.askUserAnswers,
        rememberedApprovals: s.rememberedApprovals,
      }),
    }
  )
)
