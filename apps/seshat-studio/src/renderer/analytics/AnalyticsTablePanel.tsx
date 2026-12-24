// The table viewer of the right panel (phase 33, 33.3b): the whole result of a query, scrolled, its columns typed. The conversation keeps a short
// preview; a click on it opens the result here.
import { useRef } from 'react'
import { useTranslation } from 'react-i18next'
import { useState } from 'react'
import { rowsPhrase } from './stepLabel'
import { ResultTable } from './ResultTable'
import { CHUNK, nextShown } from './tableChunks'
import { useStoredResult } from './useStoredResult'

export function AnalyticsTablePanel({ project, id }: { project: string; id: string }) {
  const { t } = useTranslation('chat')
  const { data, error } = useStoredResult(project, id)
  const [shown, setShown] = useState(CHUNK)
  const box = useRef<HTMLDivElement>(null)

  if (error) return <div className="p-3 text-xs text-app-text-muted">{t('chat.analytics.resultUnavailable', { message: error })}</div>
  if (!data) return <div className="p-3 text-xs text-app-text-muted">…</div>

  const total = data.rows.length
  const onScroll = () => {
    const el = box.current
    if (el && shown < total && el.scrollTop + el.clientHeight >= el.scrollHeight - 80) setShown((current) => nextShown(current, total))
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="shrink-0 px-1 pb-2 text-[11px] text-app-text-muted">
        {rowsPhrase(total)}
        {data.truncated ? ` · ${t('chat.analytics.truncated')}` : ''} · <code>{data.id}</code>
      </div>
      <div ref={box} onScroll={onScroll} className="min-h-0 flex-1 overflow-auto rounded-[8px] border border-app-border-subtle">
        <ResultTable data={data} rows={shown} />
      </div>
    </div>
  )
}
