import { toolFilePath } from '@renderer/lib/toolFilePath'
import { useState } from 'react'
import { Down } from '@icon-park/react'
import type { ToolViewProps } from '../types'
import type { ToolStatus } from '@renderer/api/types'
import { useUIStore } from '@renderer/stores/ui'
import { useSessionStore } from '@renderer/stores/session'
import { PlanArtifactCard } from '@renderer/components/chat/messages/PlanArtifactCard'
import { isPastedTextFilename } from '@renderer/components/chat/composer/pastedTextFilename'
import { basename } from '../helpers'
import { categoryIcon, isFileTool, renderToolBody, toolLabel } from '../toolDisplay'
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

type Props = ToolViewProps & { status: ToolStatus; snippet: string }

function humanizeSlug(slug: string): string {
  return slug.replace(/-/g, ' ').replace(/\b\w/g, (c) => c.toUpperCase())
}

// submit_plan's own tool call carries no interesting input/output to show -
// what the user actually wants here is the plan's name, clickable straight
// to the review panel, instead of a generic "Submit Plan" label (see
// PlanArtifactCard, which already does this for the chat-level card; this
// is the same affordance for the tool-call line itself).
function submitPlanInfo(tool: Props['tool'], result: Props['result']): { name: string; planId: string } {
  const slug = typeof tool.input.slug === 'string' ? (tool.input.slug as string) : ''
  // submit_plan's Go tool puts plan_id in ResultMetadata.Additional, but the
  // engine/backend always flatten Additional's keys onto the metadata object
  // it sends over the wire (see toolResultMetadata/buildToolResultMessages/
  // buildToolResultSSE) - there is no nested `metadata.additional` on any
  // event type. plan_id lives at metadata.plan_id directly.
  const metadata = result?.metadata as Record<string, unknown> | undefined
  const planId =
    (typeof tool.input.plan_id === 'string' && tool.input.plan_id) ||
    (typeof metadata?.plan_id === 'string' ? (metadata.plan_id as string) : '') ||
    ''
  return { name: slug ? humanizeSlug(slug) : 'Submit Plan', planId }
}

export function SilentToolView({ tool, result, status, snippet, sessionId }: Props) {
  // A web tool opens inline under its row, and only there: the session panel does not show it. It stays closed while the tool runs,
  // and when it fails (the red "failed" label says it), until a click opens it.
  const { t } = useTranslation('chat')
  const [opened, setOpened] = useState(false)
  const isError = result?.isError === true || status === 'failed'
  const isRunning = status === 'running' || status === 'pending'
  const isSubmitPlan = tool.name === 'submit_plan'
  const { name: planName, planId } = isSubmitPlan
    ? submitPlanInfo(tool, result)
    : { name: '', planId: '' }
  const canOpenPlan = isSubmitPlan && !isError && !!planId && !!sessionId
  // Once the plan document has synced into the store, submit_plan gets the
  // exact same document-card look as the chat-level PlanArtifactCard
  // (icon, name, live status badge) instead of a plain text line - clicking
  // it always reopens the panel, read-only once no longer pending, so
  // scrolling back to this tool call stays a way to reread the plan forever.
  const livePlan = useSessionStore((s) => (canOpenPlan ? s.getPlan(sessionId!, planId) : undefined))
  if (isSubmitPlan && livePlan && sessionId) {
    return <PlanArtifactCard plan={livePlan} sessionId={sessionId} readOnly />
  }

  const label = isSubmitPlan ? planName : toolLabel(tool.name)

  // A Read of the user's own pasted-text attachment isn't "a file" worth a
  // Files tab - the content is already right there as the attachment chip on
  // their message. Nothing to open, so this tool call just isn't clickable.
  const filePath = toolFilePath(tool.input)
  const isPastedFile = isFileTool(tool.name) && isPastedTextFilename(basename(filePath))

  // Every call opens right here, under its own line: the Session panel is for
  // the session, not for one tool, and a panel of its own put the result far
  // from the turn that explains it.
  // A file opens in Files, unless its call failed: what it answered is read here.
  const opensFile = isFileTool(tool.name) && !result?.isError
  const canExpand = !isPastedFile && !opensFile && Boolean(result)
  const expanded = opened

  function handleClick() {
    if (canOpenPlan) {
      useUIStore.getState().openRightPanel({ kind: 'plan', title: planName, sessionId: sessionId!, planId })
      return
    }
    if (isPastedFile) return
    // A file still opens in Files, where it can be read beside the
    // conversation - same rule as ToolLineItem's own toggle().
    if (opensFile) {
      useUIStore.getState().openRightPanel({ kind: 'files', title: t('chat.tools.renderers.silentToolView.files'), sessionId, focusToolId: tool.id })
      return
    }
    setOpened((value) => !value)
  }

  const clickable = canOpenPlan || canExpand || (!isPastedFile && opensFile)

  const line = (
    <div
      className={cx(
        'inline-flex w-full select-none items-center gap-1.5 rounded-md py-[3px] pr-[5px] text-[10.5px] leading-snug text-app-text-muted',
        clickable ? 'cursor-pointer hover:bg-[color-mix(in_srgb,var(--surface-panel)_42%,transparent)] hover:text-app-text-secondary' : 'cursor-default',
      )}
      role={clickable ? 'button' : undefined}
      tabIndex={clickable ? 0 : undefined}
      onClick={clickable ? handleClick : undefined}
      onKeyDown={clickable ? (e) => { if (e.key === 'Enter' || e.key === ' ') handleClick() } : undefined}
      aria-expanded={canExpand ? expanded : undefined}
    >
      <span className="inline-flex size-3.5 shrink-0 items-center justify-center">
        {lineIcon(tool.name, isRunning, isError)}
      </span>
      <span className="shrink-0 font-medium not-italic text-inherit">{label}</span>
      {isError && <span className="shrink-0 text-[9px] font-bold leading-none text-app-error">{t('chat.tools.renderers.silentToolView.failed')}</span>}
      {snippet && <span className="min-w-0 flex-1 truncate font-mono text-[10px] opacity-[0.62]">{snippet}</span>}
      {canExpand && (
        <span className={cx('ml-auto inline-flex shrink-0 items-center opacity-45 transition-transform duration-150', expanded && 'rotate-180')}>
          <Down size={10} />
        </span>
      )}
    </div>
  )

  return (
    <div className="flex flex-col">
      {line}
      {expanded && <div className="pt-1">{renderToolBody({ tool, result, status, sessionId }, undefined)}</div>}
    </div>
  )
}
