import { revealHidden } from '@renderer/lib/revealHidden'
import { toolFilePath } from '@renderer/lib/toolFilePath'
import { useState } from 'react'
import { connectorKind, serverLabel } from './connectorNames'
import { CheckOne, Down, Share } from '@icon-park/react'
import { Code } from '@renderer/components/ui/Code'
import { CopyButton } from '@renderer/components/ui/CopyButton'
import { plainQuestion } from '@renderer/lib/questionText'
import { isShellTool, shellCommand, shellLanguage } from './shellTools'
import { Tooltip } from '@renderer/components/ui/Tooltip'
import { useUIStore } from '@renderer/stores/ui'
import type { ToolUseBlock } from '@renderer/api/types'
import { boardCall, isBoardTool } from '@renderer/lib/boardTools'
import { boardRow } from './boardRow'
import { CommandFiles } from './CommandFiles'
import { ErrorPre } from './common'
import { DiffView, resolveDiffRows } from './DiffView'
import { basename, fmtDuration, parseAskUserAnswers, resolveAskUserQuestions } from './helpers'
import { summarizeTool, toolResultSubtitle, toolStatus } from './quietGroupPhrase'
import { isPastedTextFilename } from '@renderer/components/chat/composer/pastedTextFilename'
import { categoryIcon, isEditTool, isFileTool, isWriteTool, renderToolBody, toolLabel } from './toolDisplay'
import { htmlArtifactPanel, isHtmlPath } from '@renderer/lib/htmlArtifact'
import type { ToolBlockProps } from './types'
import { useTranslation } from 'react-i18next'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

function lineIcon(toolName: string, isRunning: boolean, isError: boolean) {
  if (isRunning) {
    return <span className="size-2.5 shrink-0 animate-spin rounded-full border-[1.5px] border-[rgba(239,124,47,0.2)] border-t-[var(--accent-primary)]" />
  }
  return (
    <span className={cx('relative inline-flex shrink-0 items-center justify-center text-app-text-muted', isError && 'text-app-text-secondary')}>
      {categoryIcon(toolName)}
      {isError && <span className="absolute -right-0.5 -top-0.5 size-[5px] rounded-full bg-app-error" />}
    </span>
  )
}

// The single terse, foldable line used for every non-silent tool call,
// whether it's shown standalone (ToolBlock, one lone tool with no
// simultaneous neighbor) or nested inside a shared group (QuietToolGroup,
// 2+ tools running back-to-back with no text between them) - both surfaces
// render the exact same row so they can never visually drift apart.
export function ToolLineItem({ tool, sessionId, autoExpand = false, onSubmitPrompt }: {
  tool: ToolUseBlock
  sessionId?: string
  autoExpand?: boolean
  onSubmitPrompt?: ToolBlockProps['onSubmitPrompt']
}) {
  // web_search/web_fetch/read_url/read_document_url used to render here too,
  // but are now silent (see toolDisplay.tsx) and never reach this component.
  // bash stays here (unlike those) since it still needs to open
  // inline on error or on a click - but it gets the same static-label + detail
  // split as the other preview tools instead of one long sentence, just
  // without their bigger card (isBigRow below).
  const { t } = useTranslation('chat')
  const isShell = isShellTool(tool.name)
  const board = isBoardTool(tool.name) ? boardRow(boardCall(tool), t) : null
  const isPreviewTool =
    isShell ||
    board !== null ||
    tool.name === 'ask_user_question' ||
    tool.name === 'mcp' ||
    tool.name.startsWith('mcp__')
  const isBigRow = isPreviewTool && !isShell && !board
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const status = toolStatus(tool)
  const isRunning = status === 'running' || status === 'pending'
  const isError = status === 'failed'
  const isCompleted = status === 'completed'
  // A row stays closed while its tool runs, so a long turn does not fill the screen with output. A failed row stays closed too: the red
  // "failed" label says it, and a forced-open row could not be closed again. Only a question waiting for its answer opens by itself. A
  // bash row can be opened and closed by a click (see toggle() below), the other tools open their own panel instead.
  const [opened, setOpened] = useState(false)
  const awaitingAnswer = isRunning && tool.name === 'ask_user_question'
  const expanded = autoExpand || awaitingAnswer || opened
  const label = board ? board.label : isPreviewTool ? toolLabel(tool.name) : summarizeTool(tool)
  const detail = board ? board.detail : isPreviewTool ? previewDetail(tool) : ''
  const meta = board ? board.meta : isPreviewTool ? previewMeta(tool) : ''
  const isDiffTool = isEditTool(tool.name) || isWriteTool(tool.name)
  // The label above already reads "Wrote foo.py +12 -3" - a "12 lines"
  // subtitle under it for a diff tool is pure repetition (and once
  // expanded, DiffView's own path/stats strip repeats it a third time).
  // Still surface "failed" though, same as every other tool - it's the one
  // subtitle worth seeing without expanding.
  const subtitle = isDiffTool && status !== 'failed' ? null : toolResultSubtitle(tool)
  const copyText = tool._result?.content || JSON.stringify(tool.input, null, 2)

  // A click opens the result under the row, except where a panel is the
  // reader itself: browser_* opens the live page, and a read opens the file in
  // Files (see FilesPanel.tsx), unless it failed. A write or an edit unfolds its
  // differences here (25.3), with a way to the file in Files.
  function toggle() {
    if (isShell) {
      setOpened((value) => !value)
      return
    }
    if (tool.name.startsWith('browser_')) {
      openRightPanel({ kind: 'browser', title: t('chat.tools.toolLineItem.browser'), sessionId })
      return
    }
    if (isFileTool(tool.name) && !isDiffTool && !isError) {
      const filePath = toolFilePath(tool.input)
      // The user's own pasted-text attachment isn't "a file" worth a Files
      // tab - see SilentToolView's identical guard on Read.
      if (isPastedTextFilename(basename(filePath))) return
      openRightPanel({ kind: 'files', title: t('chat.tools.toolLineItem.files'), sessionId, focusToolId: tool.id })
      return
    }
    // Everything else unfolds under its own line: the turn around it is what
    // explains the call, and a panel of one tool's own pulled the two apart.
    setOpened((value) => !value)
  }

  return (
    <div className="flex flex-col">
      {/* A real <button> for copy can't nest inside another <button>, so the
          row itself is a div with button semantics instead. */}
      <div
        className={cx(
          // No border, no resting background - a flat row like
          // SilentToolView's (List Directory, Read, ...), not a boxed card.
          // Its expanded body below keeps its own full border/corners
          // (HeaderCard, DiffView already supply that) instead of the row
          // and body pretending to share one continuous outline.
          'group inline-flex min-h-0 w-full cursor-pointer items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-[10.5px] leading-snug text-app-text-muted transition-colors duration-150 hover:bg-[color-mix(in_srgb,var(--surface-panel)_42%,transparent)] hover:text-app-text-secondary',
          isBigRow && 'min-h-10',
        )}
        role="button"
        tabIndex={0}
        onClick={toggle}
        onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle() } }}
        aria-expanded={expanded}
      >
        <span className="inline-flex size-3.5 shrink-0 items-center justify-center">
          {lineIcon(tool.name, isRunning, isError)}
        </span>
        <span className="min-w-0 flex-none overflow-hidden text-ellipsis whitespace-nowrap font-medium text-app-text-secondary">{label}</span>
        {detail && (
          // The line is cut to the row's width; the bubble gives the whole command (or question, or MCP tool) under it.
          <Tooltip label={detail} side="bottom" multiline className={board ? '' : "font-['JetBrains_Mono','Fira_Code',monospace]"}>
            {isShell && detail === shellCommand(tool.input) ? (
              // The command itself, in code colours, on the row's one line.
              <span className="min-w-0 flex-1 overflow-hidden text-ellipsis whitespace-nowrap font-['JetBrains_Mono','Fira_Code',monospace] text-[11px] font-normal">
                <Code code={revealHidden(detail.replace(/\s+/g, ' ').slice(0, 300))} language={shellLanguage(tool)} inline />
              </span>
            ) : (
              <span className="min-w-0 flex-1 overflow-hidden text-ellipsis whitespace-nowrap font-medium text-app-text">{detail}</span>
            )}
          </Tooltip>
        )}
        {isError && <span className="shrink-0 text-[9px] font-bold leading-none text-app-error">{t('chat.tools.toolLineItem.failed')}</span>}
        {meta && <span className="ml-auto shrink-0 text-[10px] text-app-text-muted">{meta}</span>}
        {isCompleted && (
          <span className="inline-flex size-4 shrink-0 items-center justify-center rounded-full bg-[color-mix(in_srgb,var(--accent-success)_12%,var(--surface-root))] text-app-success" title={t('chat.tools.toolLineItem.completed')} aria-label={t('chat.tools.toolLineItem.completed')}>
            <CheckOne size={10} />
          </span>
        )}
        <CopyButton
          text={copyText}
          label={t('chat.tools.toolLineItem.copy')}
          className="inline-flex size-[18px] shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent text-app-text-muted opacity-0 transition duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text group-hover:opacity-100"
          stopPropagation
        />
        <span className={cx('inline-flex shrink-0 items-center opacity-45 transition-transform duration-150', expanded && 'rotate-180')}>
          <Down size={10} />
        </span>
      </div>

      {subtitle && !isError && !isPreviewTool && (
        <div className={cx('pb-0.5 pl-[22px] text-[9px] text-app-text-muted opacity-65', isError && 'text-app-error opacity-85')}>{subtitle}</div>
      )}

      {isShell && <CommandFiles metadata={tool._result?.metadata} sessionId={sessionId} />}

      {/* Every dedicated *ToolView (and GenericToolView) already renders its
          own "Error" section from result.content when isError - showing it
          again here duplicated the same text under every failed tool call.
          See BashToolView/WebSearchToolView for the two that were missing
          that section until this pass. */}
      {expanded && (
        // The opened body keeps the row's own horizontal inset: wider than the
        // line it belongs to, it read as a different, floating block.
        <div className="px-2 pt-1">
          {isDiffTool ? (
            <DiffContent tool={tool} sessionId={sessionId} />
          ) : (
            renderToolBody({ tool, result: tool._result, status, sessionId }, onSubmitPrompt)
          )}
        </div>
      )}
    </div>
  )
}

// "Does tool._message read like a real backend-authored sentence" (e.g.
// "Found full AcceptInvitation implementation") vs. a bare echoed value (a
// file path, a short pattern) that shouldn't stand in for the detail text.
function looksLikeSentence(message: string): boolean {
  const trimmed = message.trim()
  return trimmed.length >= 12 && trimmed.includes(' ')
}

function previewDetail(tool: ToolUseBlock): string {
  if (isShellTool(tool.name)) {
    // description is the tool call's own input (a required field) - the
    // authoritative, model-authored summary of intent. _message is a
    // separate runtime progress string that isn't always present; the raw
    // command is the last resort, since a long one reads poorly collapsed
    // into one line.
    if (typeof tool.input.description === 'string' && tool.input.description) return tool.input.description
    if (tool._message && looksLikeSentence(tool._message)) return tool._message
    return shellCommand(tool.input)
  }
  if (tool.name === 'ask_user_question') {
    // Answered: the answer itself when there was one question (what the person chose is what matters), else how many.
    const answers = parseAskUserAnswers(tool._result?.content)
    if (answers.size === 1) return [...answers.values()][0]
    if (answers.size > 1) return `${answers.size} answers`
    if (tool._prompt?.message) return plainQuestion(tool._prompt.message)
    if (typeof tool.input.question === 'string') return tool.input.question
    if (Array.isArray(tool.input.questions) && tool.input.questions.length > 0) {
      const first = tool.input.questions[0]
      if (first && typeof first === 'object' && 'question' in first && typeof first.question === 'string') {
        return first.question
      }
    }
    return ''
  }
  if (tool.name === 'mcp' || tool.name.startsWith('mcp__')) {
    const parsed = parseMcpPreview(tool)
    if (parsed.tool) return parsed.tool
    return typeof tool.input.tool === 'string' ? tool.input.tool : ''
  }
  return ''
}

function previewMeta(tool: ToolUseBlock): string {
  const result = tool._result
  const parts: string[] = []
  if (tool.name === 'ask_user_question') {
    const questions = resolveAskUserQuestions(tool.input, tool._prompt)
    const answers = parseAskUserAnswers(result?.content)
    if (answers.size > 0 && questions.length > answers.size) {
      parts.push(`${answers.size}/${questions.length}`)
    }
  }
  const provider = result?.metadata?.provider != null ? String(result.metadata.provider) : ''
  const resultCount = result?.metadata?.result_count != null ? Number(result.metadata.result_count) : NaN
  if (tool.name === 'mcp' || tool.name.startsWith('mcp__')) {
    const parsed = parseMcpPreview(tool)
    if (parsed.server) parts.push(connectorKind(parsed.server) ? serverLabel(parsed.server) : `mcp - ${parsed.server}`)
  }
  if (provider) parts.push(provider)
  if (Number.isFinite(resultCount) && resultCount > 0) {
    parts.push(`${resultCount} result${resultCount === 1 ? '' : 's'}`)
  }
  if (result?.durationMs != null) parts.push(fmtDuration(result.durationMs))
  return parts.join('  *  ')
}

function parseMcpPreview(tool: ToolUseBlock): { server: string; tool: string } {
  const dynamicName =
    tool.name.startsWith('mcp__')
      ? tool.name
      : typeof tool.input.tool === 'string' && tool.input.tool.startsWith('mcp__')
        ? tool.input.tool
        : ''
  if (dynamicName) {
    const rest = dynamicName.slice('mcp__'.length)
    const sepIndex = rest.indexOf('__')
    return sepIndex >= 0
      ? { server: rest.slice(0, sepIndex), tool: rest.slice(sepIndex + 2).replace(/_/g, ' ') }
      : { server: '', tool: rest.replace(/_/g, ' ') }
  }
  return {
    server: typeof tool.input.server === 'string' ? tool.input.server : '',
    tool: typeof tool.input.tool === 'string' ? tool.input.tool.replace(/_/g, ' ') : '',
  }
}

function DiffContent({ tool, sessionId }: { tool: ToolUseBlock; sessionId?: string }) {
  const { t } = useTranslation('chat')
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  const diff = resolveDiffRows(tool)
  const filePath = toolFilePath(tool.input)
  // The file as it stands, with what changed since the last commit; nothing to open for a call that failed.
  const openInFiles = sessionId && filePath && !tool._result?.isError ? (
    <button
      type="button"
      aria-label={t('chat.tools.toolLineItem.openInFiles')}
      title={t('chat.tools.toolLineItem.openInFiles')}
      onClick={() => openRightPanel({ kind: 'files', title: t('chat.tools.toolLineItem.files'), sessionId, focusToolId: tool.id })}
      className="flex size-5 shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent text-app-text-muted hover:bg-[var(--surface-hover)] hover:text-app-text"
    >
      <Share size={12} />
    </button>
  ) : null
  const body = (() => {
    if (diff && diff.rows.length > 0) {
      return <DiffView filePath={filePath} rows={diff.rows} addCount={diff.addCount} delCount={diff.delCount} action={openInFiles} />
    }
    // resolveDiffRows returns null for a landed, failed result (see its own
    // comment) - show the real error instead of a silently empty body, same
    // treatment WriteToolView/EditToolView give the non-grouped case.
    if (tool._result?.isError && tool._result.content) {
      return <ErrorPre content={tool._result.content} />
    }
    // No line to show (a document, a notebook): the file is still a click away.
    return openInFiles
  })()

  return (
    <>
      {body}
      <HTMLPreviewTrigger tool={tool} filePath={filePath} sessionId={sessionId} />
    </>
  )
}

// A web page the agent wrote or edited opens live in the Artifact panel, which reads the file as it stands on disk (see
// ArtifactPreviewPanel.tsx).
function HTMLPreviewTrigger({ tool, filePath, sessionId }: { tool: ToolUseBlock; filePath: string; sessionId?: string }) {
  const { t } = useTranslation('chat')
  const openRightPanel = useUIStore((s) => s.openRightPanel)
  if (!sessionId || !isHtmlPath(filePath) || !tool._result || tool._result.isError) return null

  return (
    <div className="mt-2 flex items-center gap-2">
      <button
        type="button"
        className="cursor-pointer rounded-md border border-[rgba(239,124,47,0.3)] bg-[rgba(239,124,47,0.1)] px-3 py-1.5 text-[12px] font-semibold text-[var(--accent-text)]"
        onClick={() => openRightPanel(htmlArtifactPanel(sessionId, filePath))}
      >
        {t('chat.tools.toolLineItem.preview')}
      </button>
    </div>
  )
}
