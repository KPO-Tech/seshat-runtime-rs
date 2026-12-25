// What a tile of the dashboard shows: its figure, its chart or its table, from the tile's own copy of the result.
import { useTranslation } from 'react-i18next'
import { RichBlock } from '@renderer/components/chat/richblocks/view/RichBlock'
import { ChartFitContext } from '@renderer/components/chat/richblocks/view/charts/chartFit'
import type { Tile } from './dashboardLayout'
import { chartProgram } from './resultToDsl'
import { ResultTable } from './ResultTable'
import { allMidnight, columnKind, dayOnly, figureText, isNumber } from './tableChunks'
import { useStoredResult } from './useStoredResult'

const TILE_ROWS = 100

/** `height` is what a chart has to fill; `figure` sizes a key figure. */
export function TileBody({ project, tile, version, height, figure = 'text-[28px]' }: { project: string; tile: Tile; version: number; height: number; figure?: string }) {
  const { t, i18n } = useTranslation('chat')
  const { data, error } = // A tile not saved yet has no copy of its own: it draws the result itself.
  useStoredResult(project, tile.data || (tile.result ?? ''), version)
  if (error) return <div className="text-xs text-app-text-muted">{t('chat.analytics.resultUnavailable', { message: error })}</div>
  if (!data) return <div className="text-xs text-app-text-muted">…</div>
  if (tile.kind === 'figure') {
    const at = Math.max(0, tile.column ? data.columns.indexOf(tile.column) : data.types.findIndex(isNumber))
    const value = data.rows[0]?.[at]
    const day = columnKind(data.types[at] ?? '') === 'date' && allMidnight([value])
    return <div className={`flex h-full items-center font-semibold leading-none tabular-nums ${figure}`}>{day ? dayOnly(value) : figureText(value, data.columns[at] ?? '', i18n.language)}</div>
  }
  // The tile carries the title: the chart is drawn without one, at the tile's height.
  const chart = tile.kind === 'chart' ? chartProgram({ ...data, title: '' }) : null
  if (chart) {
    return (
      <ChartFitContext.Provider value={height}>
        <div className="[&_.seshat-ui]:my-0">
          <RichBlock code={`root = Stack([${chart}])`} streaming={false} fallback={<pre className="text-xs">{chart}</pre>} />
        </div>
      </ChartFitContext.Provider>
    )
  }
  return <ResultTable data={data} rows={TILE_ROWS} />
}
