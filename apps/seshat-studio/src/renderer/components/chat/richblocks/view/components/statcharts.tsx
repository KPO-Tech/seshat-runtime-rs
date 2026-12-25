import type { ComponentType } from 'react'
import type { ComponentProps } from '../NodeView'
import { Axes, plotArea } from '../charts/Axes'
import { ChartShell, type LegendItem } from '../charts/ChartShell'
import { finite, numbers, readSeries, strings, text, withUnit } from '../charts/readers'
import { formatTick, linear, niceDomain, niceTicks } from '../charts/scale'
import { seriesAccent } from '../charts/seriesTone'
import { boxStats, ecdf, qqPoints } from '../charts/statistics'

// The charts of a statistical analysis (phase 32, A5): distributions by group, cumulative curves, normality, estimates with their
// uncertainty. Drawn from numbers the host supplies (see the `data(...)` references), never from numbers the model typed.

function Empty({ what }: { what: string }) {
  return <div className="my-3 rounded-lg border border-dashed border-app-border-subtle px-3 py-2 text-xs text-app-text-muted">{what}</div>
}

function BoxPlot({ props }: ComponentProps) {
  const groups = strings(props.groups)
  const raw = Array.isArray(props.values) ? props.values : []
  const boxes = groups.map((_, index) => boxStats(numbers(raw[index])))
  const unit = text(props.unit)
  if (groups.length === 0 || boxes.every((box) => box === null)) return <Empty what="A box plot needs group names and, for each, a list of numbers." />
  const drawn = boxes.filter((box) => box !== null)
  const [low, high] = niceDomain(Math.min(...drawn.map((box) => Math.min(box.min, box.low))), Math.max(...drawn.map((box) => Math.max(box.max, box.high))))
  const accent = seriesAccent(0, props.tone)

  return (
    <ChartShell title={text(props.title)} ratio={0.5} minHeight={220}>
      {(size) => {
        const area = plotArea(size, { xLabel: text(props.xLabel), yLabel: text(props.yLabel) })
        const y = linear([low, high], [area.top + area.height, area.top])
        const band = area.width / groups.length
        const half = Math.min(band * 0.3, 34)
        return (
          <svg width={size.width} height={size.height} role="img" aria-label={text(props.title) ?? 'Box plot'}>
            <Axes
              area={area}
              size={size}
              xLabel={text(props.xLabel)}
              yLabel={text(props.yLabel)}
              y={{ scale: y, ticks: niceTicks(low, high, 6) }}
              categories={groups.map((label, i) => ({ label, at: area.left + band * (i + 0.5) }))}
            />
            {boxes.map((box, i) => {
              if (!box) return null
              const cx = area.left + band * (i + 0.5)
              return (
                <g key={i} className={accent} stroke="currentColor" fill="none" strokeWidth="1.6">
                  <title>{`${groups[i]} (n = ${box.n}): min ${withUnit(box.min, unit)}, Q1 ${withUnit(box.q1, unit)}, median ${withUnit(box.median, unit)}, Q3 ${withUnit(box.q3, unit)}, max ${withUnit(box.max, unit)}`}</title>
                  <line x1={cx} x2={cx} y1={y(box.high)} y2={y(box.q3)} />
                  <line x1={cx} x2={cx} y1={y(box.q1)} y2={y(box.low)} />
                  <line x1={cx - half / 2} x2={cx + half / 2} y1={y(box.high)} y2={y(box.high)} />
                  <line x1={cx - half / 2} x2={cx + half / 2} y1={y(box.low)} y2={y(box.low)} />
                  <rect x={cx - half} y={y(box.q3)} width={half * 2} height={Math.max(1, y(box.q1) - y(box.q3))} fill="currentColor" fillOpacity="0.18" rx="2" />
                  <line x1={cx - half} x2={cx + half} y1={y(box.median)} y2={y(box.median)} strokeWidth="2.6" />
                  <circle cx={cx} cy={y(box.mean)} r="3" fill="var(--surface, #fff)" />
                  {box.outliers.slice(0, 60).map((value, k) => (
                    <circle key={k} cx={cx} cy={y(value)} r="2.4" fill="currentColor" fillOpacity="0.55" stroke="none">
                      <title>{withUnit(value, unit)}</title>
                    </circle>
                  ))}
                </g>
              )
            })}
          </svg>
        )
      }}
    </ChartShell>
  )
}

function Ecdf({ props }: ComponentProps) {
  const series = readSeries(props.series).map((item) => ({ ...item, steps: ecdf(item.values) })).filter((item) => item.steps.length > 0)
  if (series.length === 0) return <Empty what="An ECDF needs at least one series of numbers." />
  const all = series.flatMap((item) => item.steps.map(([x]) => x))
  const [xLow, xHigh] = niceDomain(Math.min(...all), Math.max(...all))
  const legend: LegendItem[] = series.length > 1 ? series.map((item, i) => ({ label: `${item.name} (n = ${item.values.length})`, accent: seriesAccent(i, item.tone), swatch: 'line' })) : []

  return (
    <ChartShell title={text(props.title)} legend={legend} ratio={0.55} minHeight={220}>
      {(size) => {
        const area = plotArea(size, { xLabel: text(props.xLabel), yLabel: text(props.yLabel) ?? 'Share at or below' })
        const x = linear([xLow, xHigh], [area.left, area.left + area.width])
        const y = linear([0, 1], [area.top + area.height, area.top])
        return (
          <svg width={size.width} height={size.height} role="img" aria-label={text(props.title) ?? 'Cumulative distribution'}>
            <Axes area={area} size={size} xLabel={text(props.xLabel)} yLabel={text(props.yLabel) ?? 'Share at or below'} x={{ scale: x, ticks: niceTicks(xLow, xHigh, 7) }} y={{ scale: y, ticks: [0, 0.25, 0.5, 0.75, 1], format: (v) => `${Math.round(v * 100)}%` }} />
            {series.map((item, s) => {
              let path = `M${x(item.steps[0][0]).toFixed(1)} ${y(0).toFixed(1)}`
              let before = 0
              for (const [value, share] of item.steps) {
                path += ` L${x(value).toFixed(1)} ${y(before).toFixed(1)} L${x(value).toFixed(1)} ${y(share).toFixed(1)}`
                before = share
              }
              path += ` L${x(xHigh).toFixed(1)} ${y(1).toFixed(1)}`
              return <path key={s} d={path} className={seriesAccent(s, item.tone)} fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" />
            })}
          </svg>
        )
      }}
    </ChartShell>
  )
}

function QQPlot({ props }: ComponentProps) {
  const { points, line } = qqPoints(numbers(props.values))
  if (points.length < 3) return <Empty what="A Q-Q plot needs at least three numbers." />
  const [xLow, xHigh] = niceDomain(points[0][0], points[points.length - 1][0])
  const ys = points.map(([, v]) => v)
  const [yLow, yHigh] = niceDomain(Math.min(...ys), Math.max(...ys))
  const accent = seriesAccent(0, props.tone)

  return (
    <ChartShell title={text(props.title)} ratio={0.7} minHeight={240} maxHeight={420}>
      {(size) => {
        const area = plotArea(size, { xLabel: text(props.xLabel) ?? 'Normal quantiles', yLabel: text(props.yLabel) ?? 'Values' })
        const x = linear([xLow, xHigh], [area.left, area.left + area.width])
        const y = linear([yLow, yHigh], [area.top + area.height, area.top])
        return (
          <svg width={size.width} height={size.height} role="img" aria-label={text(props.title) ?? 'Normal Q-Q plot'}>
            <Axes area={area} size={size} xLabel={text(props.xLabel) ?? 'Normal quantiles'} yLabel={text(props.yLabel) ?? 'Values'} x={{ scale: x, ticks: niceTicks(xLow, xHigh, 7) }} y={{ scale: y, ticks: niceTicks(yLow, yHigh, 6) }} />
            {line && <line x1={x(line[0][0])} y1={y(line[0][1])} x2={x(line[1][0])} y2={y(line[1][1])} className="stroke-app-text-muted" strokeWidth="1.4" strokeDasharray="5 4" />}
            <g className={accent}>
              {points.map(([px, py], i) => (
                <circle key={i} cx={x(px)} cy={y(py)} r="2.8" fill="currentColor" opacity="0.7" />
              ))}
            </g>
          </svg>
        )
      }}
    </ChartShell>
  )
}

/** Estimates with their interval, one line each: a rate and its 95% confidence interval, a mean and its error bar. */
function ErrorBars({ props }: ComponentProps) {
  const labels = strings(props.labels)
  const values = numbers(props.values)
  const lows = numbers(props.lows)
  const highs = numbers(props.highs)
  const unit = text(props.unit)
  const rows = labels.map((label, i) => ({ label, value: values[i], low: lows[i], high: highs[i] })).filter((row) => Number.isFinite(row.value))
  if (rows.length === 0) return <Empty what="Error bars need labels, values, and the lower and upper end of each interval." />
  const reference = finite(props.reference)
  const ends = rows.flatMap((row) => [row.value, Number.isFinite(row.low) ? row.low : row.value, Number.isFinite(row.high) ? row.high : row.value])
  if (reference !== undefined) ends.push(reference)
  const [low, high] = niceDomain(Math.min(...ends), Math.max(...ends))
  const accent = seriesAccent(0, props.tone)

  return (
    <ChartShell title={text(props.title)} ratio={Math.min(0.9, 0.1 * rows.length + 0.2)} minHeight={140}>
      {(size) => {
        const area = plotArea(size, { xLabel: text(props.xLabel), left: Math.min(150, 8 + Math.max(...rows.map((row) => row.label.length)) * 6.2) })
        const x = linear([low, high], [area.left, area.left + area.width])
        const band = area.height / rows.length
        return (
          <svg width={size.width} height={size.height} role="img" aria-label={text(props.title) ?? 'Estimates with intervals'}>
            <Axes
              area={area}
              size={size}
              xLabel={text(props.xLabel)}
              horizontal
              y={{ scale: linear([0, 1], [0, 0]), ticks: [] }}
              x={{ scale: x, ticks: niceTicks(low, high, 6) }}
              categories={rows.map((row, i) => ({ label: row.label, at: area.top + band * (i + 0.5) }))}
            />
            {reference !== undefined && <line x1={x(reference)} x2={x(reference)} y1={area.top} y2={area.top + area.height} className="stroke-app-text-muted" strokeWidth="1.2" strokeDasharray="4 3" />}
            {rows.map((row, i) => {
              const cy = area.top + band * (i + 0.5)
              const hasBar = Number.isFinite(row.low) && Number.isFinite(row.high)
              return (
                <g key={i} className={accent} stroke="currentColor" strokeWidth="1.8">
                  <title>{`${row.label}: ${withUnit(row.value, unit)}${hasBar ? ` (${formatTick(row.low)} to ${formatTick(row.high)})` : ''}`}</title>
                  {hasBar && (
                    <>
                      <line x1={x(row.low)} x2={x(row.high)} y1={cy} y2={cy} />
                      <line x1={x(row.low)} x2={x(row.low)} y1={cy - 5} y2={cy + 5} />
                      <line x1={x(row.high)} x2={x(row.high)} y1={cy - 5} y2={cy + 5} />
                    </>
                  )}
                  <circle cx={x(row.value)} cy={cy} r="4.4" fill="currentColor" stroke="none" />
                </g>
              )
            })}
          </svg>
        )
      }}
    </ChartShell>
  )
}

export const statChartComponents: Record<string, ComponentType<ComponentProps>> = { BoxPlot, ECDF: Ecdf, QQPlot, ErrorBars }
