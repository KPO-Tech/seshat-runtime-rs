import { memo, useEffect, useMemo, useRef } from 'react'
import type { Message } from '@renderer/api/types'
import type { ChatAttachment } from '@renderer/stores/session'
import { changedFilesByTurnEnd } from '@renderer/lib/changedFiles'
import { webSourcesByTurnEnd, webSourcesSoFar } from '@renderer/lib/webSources'
import { useStableEntries } from '@renderer/lib/stableEntries'
import { MessageItem, userPrompt } from '@renderer/components/chat/messages/MessageItem'
import { LiveMessageItem } from '@renderer/components/chat/messages/LiveMessageItem'
import { JumpToLatest } from '@renderer/components/chat/conversation/JumpToLatest'
import { useConversationScroll } from '@renderer/components/chat/conversation/useConversationScroll'
import { layoutTurns, listRows, type ListRow } from '@renderer/components/chat/messages/turns'
import { useUIStore } from '@renderer/stores/ui'
import { useCondenseTurns } from '@renderer/lib/condenseTurns'
import { takeFinishedTurn } from '@renderer/lib/turnClock'
import { useSessionStore } from '@renderer/stores/session'
import type { AnswerExtras } from '@renderer/components/chat/messages/answerExtras'
import { useTranslation } from 'react-i18next'

type LiveActivity = {
  label: string
  detail?: string
}

type MessageListProps = {
  sessionId?: string
  messages: Message[]
  blurred?: boolean
  isStreaming: boolean
  /** A turn runs on the host that this page does not stream: the end of the conversation is followed as its work is read in. */
  followEnd?: boolean
  pendingPermission: unknown
  pendingAskUser: unknown
  liveActivity: LiveActivity
  justCompleted: boolean
  onApproveTool: (toolUseId: string, remember?: boolean) => void
  onDenyTool: (toolUseId: string) => void
  onSubmitToolPrompt: (promptId: string, value: unknown) => void
  onRetryMessage: (text: string, attachments?: ChatAttachment[]) => void
  // What a host surface adds under message i (see answerExtras.ts); the chat adds nothing.
  extrasFor?: (index: number) => AnswerExtras | undefined
}

/** What a message carries, moved onto the row that draws it. */
function byRow<T>(rows: ListRow[], perMessage: Map<number, T>): Map<number, T> {
  const out = new Map<number, T>()
  rows.forEach((row, index) => {
    if (row.merged) return
    for (const messageIndex of row.indexes) {
      const value = perMessage.get(messageIndex)
      if (value !== undefined) out.set(index, value)
    }
  })
  return out
}

// Memoized, and owner of its scroll: the page around it (composer, panels) draws again for its own reasons, and the list draws only when
// its messages, its live answer or its scroll change. The arrow back to the end is drawn here too, after the list.
export const MessageList = memo(function MessageList({
  sessionId,
  messages,
  blurred = false,
  isStreaming,
  followEnd,
  pendingPermission,
  pendingAskUser,
  liveActivity,
  justCompleted,
  onApproveTool,
  onDenyTool,
  onSubmitToolPrompt,
  onRetryMessage,
  extrasFor,
}: MessageListProps) {
  // The files each turn created or edited, listed under the message that ends the turn.
  // Each list is kept identical while its content does not change, so that a streamed token only draws the message it lands in.
  const { t } = useTranslation('chat')
  // Virtual list: only the rows near the viewport are drawn.
  const { scrollRef, rowVirtualizer, away, scrollToBottom } = useConversationScroll({ messageCount: messages.length, following: isStreaming || Boolean(followEnd) })
  // A message the person has just sent is shown, even when they had scrolled up: the answer, and any card it asks for, come after it. A
  // message sent from a button elsewhere (a dashboard's "propose") would otherwise run out of sight.
  const lastAsked = messages.findLast((message) => message.role === 'user')?.id
  const askedRef = useRef(lastAsked)
  useEffect(() => {
    const before = askedRef.current
    askedRef.current = lastAsked
    if (before && lastAsked && before !== lastAsked) scrollToBottom()
  }, [lastAsked, scrollToBottom])
  // The runtime writes a message per step. The consecutive ones that hold nothing but
  // calls are drawn as one row, so their calls read as a single run.
  const rows = useMemo(() => listRows(messages), [messages])
  const changedFiles = useStableEntries(useMemo(() => byRow(rows, changedFilesByTurnEnd(messages, isStreaming)), [rows, messages, isStreaming]))
  // The web pages behind each answer, listed under it.
  const webSources = useStableEntries(useMemo(() => byRow(rows, webSourcesByTurnEnd(messages, isStreaming)), [rows, messages, isStreaming]))
  // The pages consulted so far in the turn, to tell which links of an answer are citations.
  const consulted = useStableEntries(useMemo(() => byRow(rows, webSourcesSoFar(messages)), [rows, messages]))
  // Which steps of each turn fold behind its "Worked for ..." header. In the Home chat they fold unless the reader chose otherwise;
  // in a project nothing folds until they ask for it: in a coding session the trace of the turn is often what they are reading.
  const sessionProject = useSessionStore((state) => state.sessions.find((item) => item.id === sessionId)?.projectPath)
  const condenseTurns = useCondenseTurns(sessionProject)
  // Turns are laid out on the rows the list draws, not on the raw messages: a step merged into an earlier
  // row draws nothing, so a fold hung on it would hide the whole run.
  const turnLayout = useMemo(() => {
    if (!condenseTurns) return []
    const drawn = rows.map((row, index) => ({ row, index })).filter((entry) => !entry.row.merged)
    const layout = layoutTurns(drawn.map((entry) => entry.row.message))
    const out: Array<(typeof layout)[number] | undefined> = rows.map(() => undefined)
    drawn.forEach((entry, position) => {
      const item = layout[position]
      out[entry.index] = { ...item, turnStart: drawn[item.turnStart]?.index ?? entry.index }
    })
    return out
  }, [condenseTurns, rows])
  // The row that holds the newest message, and the last row an assistant draws: where the live turn is.
  const lastMessageRow = rows.findIndex((row) => row.indexes.includes(messages.length - 1))
  let lastAssistantRow = -1
  rows.forEach((row, index) => { if (!row.merged && row.message.role === 'assistant') lastAssistantRow = index })
  // The row of the answer being written, drawn from the stream (LiveMessageItem): the last message, while a turn runs.
  const liveRow = isStreaming && messages[messages.length - 1]?.role === 'assistant' && !rows[lastMessageRow]?.merged ? lastMessageRow : -1

  // A turn that has just ended keeps the time its conversation's clock measured, under its header's key: the clock ran whatever was
  // on screen, so an hour of work reads as an hour even if this list was not drawn while it ran (see turnClock).
  const setTurnDuration = useUIStore((state) => state.setTurnDuration)
  const lastTurnKey = `${sessionId ?? ''}:turn-${turnLayout[lastAssistantRow]?.turnStart ?? lastAssistantRow}`
  useEffect(() => {
    if (isStreaming || lastAssistantRow < 0) return
    const seconds = takeFinishedTurn(sessionId)
    if (seconds !== undefined) setTurnDuration(lastTurnKey, seconds)
  }, [isStreaming, lastAssistantRow, lastTurnKey, sessionId, setTurnDuration])

  // The last answer can be asked again from the prompt before it, unless a turn is running: the new one takes its place. An
  // older answer offers nothing, because asking it again would have to drop everything that came after it.
  const regenerators = useMemo(() => {
    const out = new Map<number, () => void>()
    if (isStreaming) return out
    let lastAnswer = -1
    for (let index = 0; index < messages.length; index++) {
      if (messages[index].role === 'assistant') lastAnswer = index
    }
    for (let i = lastAnswer - 1; i >= 0; i--) {
      if (messages[i].role !== 'user') continue
      const { text, attachments } = userPrompt(messages[i])
      if (!text.trim()) continue
      out.set(lastAnswer, () => onRetryMessage(text, attachments))
      break
    }
    return out
  }, [messages, isStreaming, onRetryMessage])

  if (messages.length === 0) {
    return (
      <div className={`conv-messages${blurred ? ' conv-messages--blurred' : ''}`} ref={scrollRef}>
        <div className="conv-empty">
          <p className="m-0 text-[13px] text-app-text-muted">{t('chat.messages.messageList.sendAMessageToStart')}</p>
        </div>
      </div>
    )
  }

  return (
    <>
    <div className={`conv-messages${blurred ? ' conv-messages--blurred' : ''}`} ref={scrollRef}>
      <div
        className="conv-messages-inner"
        style={{ height: `${rowVirtualizer.getTotalSize()}px`, position: 'relative' }}
      >
        {rowVirtualizer.getVirtualItems().map((virtualRow) => {
          const row = rows[virtualRow.index]
          const msg = row.message
          const i = virtualRow.index
          const revealThinking = isStreaming && msg.role === 'assistant' && i === lastMessageRow
          const showLiveActivity = revealThinking && !pendingPermission && !pendingAskUser
          const showCompleted = justCompleted && msg.role === 'assistant' && i === lastMessageRow && !pendingPermission && !pendingAskUser
          const turn = turnLayout[i]
          const RowItem = i === liveRow ? LiveMessageItem : MessageItem
          return (
            <div
              key={virtualRow.key}
              data-index={virtualRow.index}
              ref={rowVirtualizer.measureElement}
              className="conv-virtual-row"
              style={{ position: 'absolute', top: 0, left: 0, right: 0, transform: `translateY(${virtualRow.start}px)` }}
            >
              <RowItem
                message={msg}
                sessionId={sessionId}
                isFirst={i === 0}
                folded={turn?.folded || row.merged}
                foldedMessages={turn?.foldedMessages}
                turnKey={`${sessionId ?? ''}:turn-${turn?.turnStart ?? i}`}
                liveTurn={isStreaming && i === lastAssistantRow}
                compact={msg.role === 'assistant' && i > 0 && messages[i - 1]?.role === 'assistant'}
                revealThinking={revealThinking}
                liveActivity={showLiveActivity ? liveActivity : undefined}
                justCompleted={showCompleted}
                changedFiles={changedFiles.get(i)}
                webSources={webSources.get(i)}
                consultedPages={consulted.get(i)}
                extras={extrasFor?.(i)}
                onApproveTool={onApproveTool}
                onDenyTool={onDenyTool}
                onSubmitToolPrompt={onSubmitToolPrompt}
                onRetryMessage={onRetryMessage}
                onRegenerate={regenerators.get(i)}
                endsTurn={messages[i + 1]?.role !== 'assistant'}
              />
            </div>
          )
        })}
      </div>
    </div>
    <JumpToLatest away={away} onJump={scrollToBottom} />
    </>
  )
})
