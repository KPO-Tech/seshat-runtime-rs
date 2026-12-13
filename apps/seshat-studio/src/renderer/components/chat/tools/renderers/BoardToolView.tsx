import { useTranslation } from 'react-i18next'
import { CheckOne } from '@icon-park/react'
import { boardCall, type Overview } from '@renderer/lib/boardTools'
import { excerpt } from '@renderer/lib/board'
import { COLUMN_DOTS } from '@renderer/pages/projects/detail/board/columnDots'
import { MarkdownView } from '@renderer/components/ui/MarkdownView'
import { columnName } from '../boardRow'
import { ErrorPre } from '../common'
import type { ToolViewProps } from '../types'

const BOX = 'rounded-md border border-app-border-subtle bg-[color-mix(in_srgb,var(--surface-root)_72%,var(--surface-panel))]'
const LABEL = 'text-[9px] font-bold uppercase tracking-[0.04em] text-app-text-muted'
// A card's text at the size of the rows around it, without the spacing of an answer.
const SMALL_MARKDOWN =
  '!text-[11.5px] !leading-[1.55] text-app-text-secondary [&_li]:!my-0 [&_ol]:!my-0 [&_p]:!mb-1 [&_p]:!mt-0 [&_p:last-child]:!mb-0 [&_ul]:!my-0 [&_h1]:!m-0 [&_h1]:!text-[12px] [&_h2]:!m-0 [&_h2]:!text-[12px] [&_h3]:!m-0 [&_h3]:!text-[11.5px]'

// An opened call of the board (26.3): the columns and their cards for a reading, else what the call wrote on its card.
// The row above already names the card and its column.
export function BoardToolView({ tool, result }: ToolViewProps) {
  if (result?.isError) return result.content ? <ErrorPre content={result.content} /> : null
  const call = boardCall({ ...tool, _result: result })
  if (call.overview) return <Columns overview={call.overview} />
  // One card read whole: the host's lines, as they are.
  if (call.verb === 'read') return result?.content ? <div className={`${BOX} max-h-[260px] overflow-y-auto whitespace-pre-wrap break-words px-2.5 py-2 text-[11.5px] leading-[1.55] text-app-text-secondary`}>{result.content}</div> : null
  return <Written input={tool.input} />
}

function Columns({ overview }: { overview: Overview }) {
  const { t } = useTranslation('chat')
  const { milestones, board } = overview
  return (
    <div className="flex max-h-[320px] flex-col gap-1.5 overflow-y-auto [scrollbar-width:thin]">
      {milestones.length > 0 && (
        <div className={`${BOX} flex flex-col gap-1 p-2`}>
          <span className={LABEL}>{t('chat.tools.board.milestones')}</span>
          {milestones.map((milestone) => (
            <div key={milestone.id} title={milestone.start} className="flex items-center gap-1.5 text-[11px] leading-[1.45] text-app-text-secondary">
              {milestone.reached && <CheckOne size={12} className="shrink-0 text-app-success" />}
              <span className="min-w-0 flex-1 break-words">{milestone.title}</span>
              <span className="shrink-0 tabular-nums text-app-text-muted">{`${milestone.done}/${milestone.all}`}</span>
            </div>
          ))}
        </div>
      )}
      <div className="grid grid-cols-[repeat(auto-fit,minmax(150px,1fr))] gap-1.5">
      {board.map(({ column, cards }) => (
        <div key={column} className={`${BOX} flex min-w-0 flex-col gap-1 p-2`}>
          <div className="flex items-center gap-1.5 text-[11px] font-semibold text-app-text">
            <span className={`size-1.5 shrink-0 rounded-full ${COLUMN_DOTS[column]}`} />
            <span className="truncate">{columnName(column, t)}</span>
            <span className="font-normal tabular-nums text-app-text-muted">{cards.length}</span>
          </div>
          {cards.length === 0 && <div className="text-[11px] text-app-text-muted opacity-60">{t('chat.tools.board.empty')}</div>}
          {cards.map((card) => (
            <div key={card.id} title={card.start ? excerpt(card.start) : undefined} className="break-words text-[11px] leading-[1.45] text-app-text-secondary">
              {card.title}
            </div>
          ))}
        </div>
      ))}
      </div>
    </div>
  )
}

function Written({ input }: { input: Record<string, unknown> }) {
  const { t } = useTranslation('chat')
  const given = (key: string) => (typeof input[key] === 'string' ? (input[key] as string) : null)
  const text = given('text')
  const link = given('link')
  const reason = given('reason')?.trim()
  if (text === null && link === null && !reason) return null
  return (
    <div className={`${BOX} flex max-h-[260px] flex-col gap-2 overflow-y-auto px-2.5 py-2 [scrollbar-width:thin]`}>
      {reason && (
        <div className="flex flex-col gap-0.5">
          <span className={LABEL}>{t('chat.tools.board.reason')}</span>
          <span className="break-words text-[11.5px] leading-[1.55] text-app-text-secondary">{reason}</span>
        </div>
      )}
      {text !== null && (
        <div className="flex flex-col gap-0.5">
          <span className={LABEL}>{t('chat.tools.board.text')}</span>
          {text ? (
            <MarkdownView className={SMALL_MARKDOWN}>{text}</MarkdownView>
          ) : (
            <span className="text-[11.5px] text-app-text-muted">{t('chat.tools.board.cleared')}</span>
          )}
        </div>
      )}
      {link !== null && (
        <div className="flex flex-col gap-0.5">
          <span className={LABEL}>{t('chat.tools.board.link')}</span>
          {/* Shown, not opened from here: the card on the board is where a link is followed. */}
          <span className="break-all text-[11.5px] text-app-text-secondary">{link || t('chat.tools.board.cleared')}</span>
        </div>
      )}
    </div>
  )
}
