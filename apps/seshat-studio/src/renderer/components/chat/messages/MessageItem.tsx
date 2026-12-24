import { memo, useMemo, useState } from 'react'
import { Down, Time, CheckOne } from '@icon-park/react'
import { CopyButton } from '@renderer/components/ui/CopyButton'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { keepBackslashes } from '@renderer/components/chat/richblocks/view/text/keepBackslashes'
import { copyableMarkdown } from '@renderer/components/chat/richblocks/lang/toMarkdown'
import { SeshatLogo } from '@renderer/components/brand/SeshatLogo'
import { useUIStore } from '@renderer/stores/ui'
import { ToolBlock } from '../tools/ToolBlock'
import { PermissionCard } from '../tools/PermissionCard'
import { AgentCardsRow } from '../tools/AgentToolView'
import { THINKING_MARKDOWN_CLASS } from '../tools/thinkingMarkdownClass'
import { thinkingPreview } from './thinkingPreview'
import { formatThinkingDuration } from './thinkingTime'
import { useThinkingDuration } from './useThinkingDuration'
import { breaksGroup } from '../tools/quietGroupPhrase'
import { isAgentTool, isGroupable } from '../tools/toolDisplay'
import { AttachmentThumb } from '../attachments/AttachmentThumb'
import { FoldedText } from './FoldedText'
import { familyOf, isAgentControl } from '../tools/families'
import type { Message, ToolUseBlock, ToolStatus } from '@renderer/api/types'
import type { ChangedFile } from '@renderer/lib/changedFiles'
import { ChangedFiles } from './ChangedFiles'
import { InlineMedia, isInlineMedia } from './InlineMedia'
import { MessageActions } from './MessageActions'
import { edition } from '@renderer/lib/edition'
import { SourcesDisclosure } from '@renderer/components/sources/SourcesDisclosure'
import { webSourceItems } from '@renderer/components/sources/webSourceItems'
import type { WebSource } from '@renderer/lib/webSources'
import { PromptEditor } from './PromptEditor'
import type { ChatAttachment, StreamingBlock } from '@renderer/stores/session'
import { isArchivedMessage, isCompactionDivider } from '@renderer/lib/compactedHistory'
import type { AnswerExtras } from './answerExtras'
import { useTranslation } from 'react-i18next'
import { foldSteps, isToolResultOnly, shownBlocks } from './turns'
import { WorkedForGroup } from './WorkedForGroup'
import { AnalyticsResultView, analyticsQueries } from '@renderer/analytics'
import { DashboardNote } from '@renderer/analytics/DashboardNote'
import { ToolRunGroup } from './ToolRunGroup'
import { isInterruptedTurnNote } from '@renderer/lib/interruptedTurnNote'

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(' ')
}

function messageAttachments(message: Message): ChatAttachment[] {
  const value = message.metadata?.attachments
  if (!Array.isArray(value)) return []
  return value.filter((item): item is ChatAttachment => {
    if (!item || typeof item !== 'object') return false
    const candidate = item as Partial<ChatAttachment>
    return typeof candidate.id === 'string' && typeof candidate.filename === 'string'
  })
}

export function isRenderableMessage(message: Message): boolean {
  if (isToolResultOnly(message)) return false
  // The runtime's note after a stopped turn is for the model, not a message of the person.
  if (isInterruptedTurnNote(message)) return false
  if (messageAttachments(message).length > 0) return true
  return shownBlocks(message).length > 0
}

// ThinkingBlock isolates its own Zustand subscription so toggling one thinking
// block does NOT trigger re-renders in sibling MessageItems.
function ThinkingBlock({
  thinkingId,
  thinking,
  sessionId,
  live = false,
}: {
  thinkingId: string
  thinking: string
  sessionId?: string
  /** True while this is the part of the answer being written: the time is counted, and kept when it ends. */
  live?: boolean
}) {
  const { t } = useTranslation('chat')
  const storedExpansion = useUIStore((s) => s.thinkingExpansion[thinkingId])
  // A thought stays folded while it is written, whatever its length: a person opens it if they want to read it.
  const expanded = storedExpansion ?? false
  const setThinkingExpansion = useUIStore((s) => s.setThinkingExpansion)
  const preview = expanded ? '' : thinkingPreview(thinking)
  const seconds = useThinkingDuration(sessionId, thinking, live)
  return (
    <div className="flex flex-col">
      {/* Deliberately plain - no border/background box like a tool row. Just
          a quiet, italic line that expands into italic body text; the goal
          is "normal text that happens to fold", not another card. */}
      <div
        className="group inline-flex min-h-0 w-full cursor-pointer items-center gap-1.5 rounded px-1 py-1 text-left text-[11.5px] italic leading-snug text-app-text-muted transition-colors duration-150 hover:text-app-text-secondary"
        role="button"
        tabIndex={0}
        onClick={() => setThinkingExpansion(thinkingId, !expanded)}
        onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setThinkingExpansion(thinkingId, !expanded) } }}
        aria-expanded={expanded}
      >
        <span className="inline-flex size-3.5 shrink-0 items-center justify-center not-italic text-app-text-muted">
          <Time size={11} />
        </span>
        <span className="flex-none">{t('chat.messages.messageItem.thinking')}</span>
        {preview && (
          <span className="min-w-0 flex-1 overflow-hidden text-ellipsis whitespace-nowrap opacity-70">
            · {preview}
          </span>
        )}
        <span className="ml-auto inline-flex shrink-0 items-center gap-1.5">
          {seconds !== null && <span className="not-italic tabular-nums" aria-label={t('chat.messages.messageItem.timeSpentThinking')}>{formatThinkingDuration(seconds)}</span>}
          <CopyButton
            text={thinking}
            label={t('chat.messages.messageItem.copy')}
            className="inline-flex size-[18px] shrink-0 cursor-pointer items-center justify-center rounded border-0 bg-transparent not-italic text-app-text-muted opacity-0 transition duration-150 hover:bg-[var(--surface-hover)] hover:text-app-text group-hover:opacity-100"
            stopPropagation
          />
          <span className={cx('inline-flex shrink-0 items-center not-italic opacity-45 transition-transform duration-150', expanded && 'rotate-180')}>
            <Down size={10} />
          </span>
        </span>
      </div>
      {expanded && (
        <div className="py-1 pl-[19px] pr-1 text-[12px] italic leading-[1.6] text-app-text-secondary">
          {/* Reasoning-model summaries (Codex/gpt-5's own reasoning_summary
              text) come back with the model's own markdown structure - a
              bold lead-in line, sometimes a blockquote - which otherwise
              renders at full heading/blockquote weight and blows up what's
              supposed to be a small, muted, italic aside into something
              that looks like its own card. These descendant classes neutralize that
              formatting back down to the same subdued style regardless of
              what markdown the model used. */}
          <MarkdownView className={THINKING_MARKDOWN_CLASS} sessionId={sessionId}>{thinking}</MarkdownView>
        </div>
      )}
    </div>
  )
}

type Props = {
  message: Message
  sessionId?: string
  // True only for the very first message in the whole conversation - each
  // message is virtualized inside its own row wrapper (see MessageList.tsx),
  // so every MessageItem is its wrapper's :first-child; a `first:` CSS
  // variant here would match every message, not just the conversation's
  // first one, and silently override the margin below on all of them.
  isFirst?: boolean
  /** Folded behind the header of the turn this message ends: this message draws nothing of its own. */
  folded?: boolean
  /** The steps that header holds, oldest first. */
  foldedMessages?: Message[]
  /** Identity of the turn: keeps its open state and the time it took. */
  turnKey?: string
  /** True while the turn this message ends still runs. */
  liveTurn?: boolean
  compact?: boolean
  revealThinking?: boolean
  autoExpandTools?: boolean
  liveActivity?: {
    label: string
    detail?: string
  }
  justCompleted?: boolean
  /** The files the agent created or edited during the turn this message ends. */
  changedFiles?: ChangedFile[]
  onApproveTool?: (toolUseId: string, remember?: boolean) => void
  onDenyTool?: (toolUseId: string) => void
  onSubmitToolPrompt?: (promptId: string, value: unknown) => void
  // attachments carries along whatever files the original message had, so
  // retrying a failed send doesn't silently drop them - see metadata.attachments
  // below, populated by useChatStream.sendMessage on the original send.
  onRetryMessage?: (text: string, attachments?: ChatAttachment[]) => void
  // Set on an answer that can be asked again; the message list leaves it out while a turn is running.
  onRegenerate?: () => void
  // False for an assistant message that a later one of the same turn follows: the actions sit under the end of the turn only.
  endsTurn?: boolean
  webSources?: WebSource[]
  consultedPages?: WebSource[]
  // What a host surface adds to an answer: citations in its text, and something under the end of the turn (see answerExtras.ts).
  extras?: AnswerExtras
}

export { groupBlocks } from './runGrouping'
export type { QuietGroupItem } from './runGrouping'
import type { QuietGroupItem, RenderItem } from './runGrouping'
import { groupBlocks } from './runGrouping'

const LIVE_ACTIVITY_ROOT_CSS = 'mt-0.5 inline-flex min-w-0 items-center gap-[7px] text-app-text-secondary'
const LIVE_ACTIVITY_TEXT_CSS = 'min-w-0 truncate text-[12px] font-medium text-inherit [animation:msg-live-activity-fade_0.25s_ease]'

function LiveActivityBlock({ label, detail }: { label: string; detail?: string }) {
  return (
    <div className={LIVE_ACTIVITY_ROOT_CSS} aria-live="polite">
      <SeshatLogo size={16} className="shrink-0 [animation:msg-live-activity-pulse_1.8s_ease-in-out_infinite]" />
      <span className={LIVE_ACTIVITY_TEXT_CSS} key={`${label}-${detail ?? ''}`}>
        {label}{detail ? ` - ${detail}` : '...'}
      </span>
    </div>
  )
}

// Occupies the LiveActivityBlock's slot for a moment after a turn finishes -
// otherwise "done" is communicated purely by that line vanishing, with no
// acknowledgment the turn actually completed. Its parent clears justCompleted
// after ~1.5s (see Conversation.tsx), so this never needs its own timer.
function CompletionFlash() {
  const { t } = useTranslation('chat')
  return (
    <div className={cx(LIVE_ACTIVITY_ROOT_CSS, 'text-app-success [animation:msg-live-activity-fade_0.25s_ease]')} aria-live="polite">
      <CheckOne size={16} theme="filled" className="shrink-0" />
      <span className={LIVE_ACTIVITY_TEXT_CSS}>{t('chat.messages.messageItem.done')}</span>
    </div>
  )
}

function CompactionDivider({ text }: { text: string }) {
  return (
    <div className="my-[var(--message-gap)] flex w-full items-center gap-3 text-[11.5px] text-app-text-muted" role="separator" aria-label={text}>
      <span className="h-px flex-1 bg-[var(--border-soft)]" />
      <span className="max-w-[70%] text-center">{text}</span>
      <span className="h-px flex-1 bg-[var(--border-soft)]" />
    </div>
  )
}

// The text and attachments of a user message, to ask the same thing again.
export function userPrompt(message: Message): { text: string; attachments: ChatAttachment[] } {
  const text = message.content
    .map((block) => (block.type === 'text' ? block.text : ''))
    .filter(Boolean)
    .join('\n\n')
  return { text, attachments: messageAttachments(message) }
}

export const MessageItem = memo(function MessageItem({ message, sessionId, isFirst = false, folded = false, foldedMessages, turnKey, liveTurn = false, compact = false, revealThinking = false, autoExpandTools = false, liveActivity, justCompleted = false, changedFiles, onApproveTool, onDenyTool, onSubmitToolPrompt, onRetryMessage, onRegenerate, endsTurn = true, webSources, consultedPages, extras }: Props) {
  const { t } = useTranslation('chat')
  const [editing, setEditing] = useState(false)
  // The steps behind this turn's header, drawn in the order they ran.
  const foldedSteps = useMemo(() => (foldedMessages ? foldSteps(foldedMessages) : []), [foldedMessages])
  // Folded behind the header of its turn: the header draws it.
  if (folded) return null
  if (isCompactionDivider(message)) {
    const first = message.content[0]
    return <CompactionDivider text={first && first.type === 'text' ? first.text : ''} />
  }
  const archived = isArchivedMessage(message)
  const isUser = message.role === 'user'
  const attachments = messageAttachments(message)
  if (isToolResultOnly(message)) return null
  const shown = shownBlocks(message)
  if (shown.length === 0 && attachments.length === 0 && !liveActivity && !justCompleted) return null

  const writtenText = message.content
    .map((block) => {
      if (block.type === 'text') return block.text
      return ''
    })
    .filter(Boolean)
    .join('\n\n')
  // An answer's drawn blocks are copied as Markdown, so nothing unreadable is pasted elsewhere.
  const copyText = isUser ? writtenText : copyableMarkdown(writtenText)

  const renderItems = groupBlocks(shown, message.id ?? 'msg')
  // The results of the analytics engine this turn computed: drawn in the answer, not left in the folded steps (phase 32).
  const turnTools = [
    ...foldedSteps.flatMap((step) => (step.kind === 'tools' ? step.items.flatMap((item) => (item.kind === 'tool' ? [item.tool] : [])) : [])),
    ...renderItems.flatMap((item) => (item.kind === 'quiet-group' ? item.items.flatMap((entry) => (entry.kind === 'tool' ? [entry.tool] : [])) : [])),
  ]
  const analytics = analyticsQueries(turnTools)
  // The last change to the dashboard of the turn: one button to open it.
  const boards = turnTools.filter((tool) => tool.name === 'mcp__analytics__dashboard' && tool._result && !tool._result.isError).slice(-1)


  return (
    <div
      className={cx(
        'group flex w-full items-start gap-3',
        isFirst ? 'mt-0' : compact ? 'mt-2' : 'mt-[var(--message-gap)]',
        isUser && 'flex-row-reverse',
        // Archived messages are history the model no longer sees: dimmed, not hidden.
        archived && 'opacity-60',
      )}
    >
      <div className={cx('flex min-w-0 flex-1 flex-col gap-1.5', isUser && 'max-w-[85%] items-end')}>
        {foldedSteps.length > 0 && (
          <WorkedForGroup turnKey={turnKey ?? `turn-${message.id ?? ""}`} sessionId={sessionId} live={liveTurn}>
            {foldedSteps.map((folded, index) =>
              folded.kind === 'tools' ? (
                <ToolRunGroup
                  key={`${turnKey ?? 'turn'}-tools-${index}`}
                  items={folded.items}
                  sessionId={sessionId}
                  live={liveTurn && index === foldedSteps.length - 1 && renderItems.length === 0}
                  autoExpandTools={autoExpandTools}
                  onSubmitPrompt={onSubmitToolPrompt}
                />
              ) : (
                <MessageItem
                  key={folded.message.id ?? `${turnKey ?? 'turn'}-${index}`}
                  message={folded.message}
                  sessionId={sessionId}
                  compact
                  endsTurn={false}
                  autoExpandTools={autoExpandTools}
                  onApproveTool={onApproveTool}
                  onDenyTool={onDenyTool}
                  onSubmitToolPrompt={onSubmitToolPrompt}
                />
              ),
            )}
          </WorkedForGroup>
        )}

        {analytics.map((tool) => (
          <AnalyticsResultView key={tool.id} result={tool._result} sessionId={sessionId} />
        ))}
        {boards.map((tool) => (
          <DashboardNote key={tool.id} tool={tool} result={tool._result} status={tool._status ?? 'completed'} sessionId={sessionId} />
        ))}

        {attachments.length > 0 && (
          <div className="flex max-w-full flex-nowrap gap-2 overflow-x-auto justify-end px-0.5 py-[5px]">
            {attachments.map((file) => (
              <AttachmentThumb key={file.id} file={file} size={48} />
            ))}
          </div>
        )}

        {renderItems.map((item, i) => {
          if (item.kind === 'agent-group') {
            return (
              <AgentCardsRow
                key={`${message.id ?? 'msg'}-agents-${i}`}
                tools={item.tools}
                sessionId={sessionId ?? ''}
                getStatus={(tool) => {
                  const status = tool._status
                  return (status ?? (tool._result ? (tool._result.isError ? 'failed' : 'completed') : 'running')) as ToolStatus
                }}
              />
            )
          }

          if (item.kind === 'quiet-group') {
            const firstToolId = item.items.find((it) => it.kind === 'tool')?.tool.id
            return (
              <ToolRunGroup
                key={firstToolId || `${message.id ?? 'msg'}-quiet-${i}`}
                items={item.items}
                sessionId={sessionId}
                live={revealThinking && i === renderItems.length - 1}
                autoExpandTools={autoExpandTools}
                onSubmitPrompt={onSubmitToolPrompt}
              />
            )
          }

          const block = item.block
          if (block.type === 'text') {
            if (isUser && editing) {
              return (
                <PromptEditor
                  key={`${message.id ?? 'msg'}-edit-${item.index}`}
                  initialText={block.text}
                  onCancel={() => setEditing(false)}
                  onSend={(text) => {
                    setEditing(false)
                    onRetryMessage?.(text, attachments)
                  }}
                />
              )
            }
            return (
              <div
                key={`${message.id ?? 'msg'}-text-${item.index}`}
                className={cx(
                  'text-[length:var(--chat-font-size)] leading-[1.72] text-app-text',
                  isUser
                    ? 'min-w-0 max-w-full rounded-[12px_12px_4px_12px] border border-app-border-subtle bg-app-surface px-[11px] py-[7px] [overflow-wrap:anywhere]'
                    : 'rounded-none border-0 bg-transparent p-0',
                  isUser && message.status === 'sending' && 'opacity-55',
                  isUser && message.status === 'error' && 'border-app-error',
                )}
              >
                {isUser ? (
                  <FoldedText>
                    <MarkdownView streaming={false} sessionId={sessionId} math={false} sources={undefined} renderLink={undefined}>{keepBackslashes(block.text)}</MarkdownView>
                  </FoldedText>
                ) : (
                  <MarkdownView streaming={liveTurn} sessionId={sessionId} sources={edition.sources ? consultedPages : undefined} renderLink={extras?.renderLink}>{!extras?.prepare ? block.text : extras.prepare(block.text)}</MarkdownView>
                )}
                {isUser && message.status === 'error' && (
                  <button
                    type="button"
                    className="mt-1.5 block cursor-pointer border-0 bg-none p-0 text-left text-[12px] font-medium text-app-error hover:underline"
                    onClick={() => onRetryMessage?.(block.text, attachments)}
                  >
                    {t('chat.messages.messageItem.failedToSendRetry')}
                  </button>
                )}
              </div>
            )
          }
          if (block.type === 'thinking') {
            const thinkingId = `${message.id ?? 'msg'}-thinking-${item.index}`
            return <ThinkingBlock key={thinkingId} thinkingId={thinkingId} thinking={block.thinking} sessionId={sessionId} live={revealThinking && item.index === shown.length - 1} />
          }
          if (block.type === 'tool_use') {
            const key = block.id || `${message.id ?? 'msg'}-tool-${item.index}`
            if (block._status === 'awaiting_approval') {
              return (
                <PermissionCard
                  key={key}
                  tool={block}
                  onApprove={onApproveTool}
                  onDeny={onDenyTool}
                />
              )
            }
            if (isInlineMedia(block)) return <InlineMedia key={key} tool={block} sessionId={sessionId} />
            return (
              <ToolBlock
                key={key}
                tool={block}
                sessionId={sessionId}
                autoExpand={autoExpandTools}
                onSubmitPrompt={onSubmitToolPrompt}
              />
            )
          }
          if (block.type === 'tool_result') {
            return null
          }
          return null
        })}

        {changedFiles && changedFiles.length > 0 && !liveActivity && <ChangedFiles files={changedFiles} sessionId={sessionId} />}

        {webSources && webSources.length > 0 && !liveActivity && edition.sources && (
          <div className="mt-4">
            <SourcesDisclosure items={webSourceItems(webSources)} sessionId={sessionId} />
          </div>
        )}

        {extras?.footer && !liveActivity && endsTurn && !isUser && <div className="mt-4">{extras.footer}</div>}

        {liveActivity && <LiveActivityBlock label={liveActivity.label} detail={liveActivity.detail} />}
        {!liveActivity && justCompleted && <CompletionFlash />}

        {copyText && !liveActivity && !editing && (isUser || endsTurn) && (
          <MessageActions
            text={copyText}
            align={isUser ? 'end' : 'start'}
            onRegenerate={!isUser ? onRegenerate : undefined}
            onEdit={isUser && onRetryMessage ? () => setEditing(true) : undefined}
          />
        )}
      </div>
    </div>
  )
})
