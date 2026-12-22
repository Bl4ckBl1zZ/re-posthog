import { barPath } from './BarChart'
import { cell } from './core/csv'
import { formatDuration, formatShare, formatTicks, formatValue } from './core/format'
import { textWidth } from './core/measure'
import { linearScale } from './core/scale'
import { PREVIOUS_ALPHA, slotColor } from './core/slots'
import type { ChartProps, FunnelTimeToConvertResult } from './types'
import { Frame } from './ui/Frame'
import { MarkPlot, type Mark } from './ui/Plot'

export interface TimeToConvertChartProps extends ChartProps {
  /** One result, or one per period with `compare_label`. Both must have the same bins. */
  results: FunnelTimeToConvertResult | readonly FunnelTimeToConvertResult[]
  onPointClick?: (bin: { from: number; to: number; count: number; compare_label: 'current' | 'previous' }) => void
}

const measure = (text: string) => textWidth(text)
const NOTHING: FunnelTimeToConvertResult = { bins: [], average_conversion_time: null, median_conversion_time: null }

/** How long people took to convert, as a histogram. */
export function TimeToConvertChart({ results, onPointClick, ...props }: TimeToConvertChartProps) {
  const { locale } = props
  const list: readonly FunnelTimeToConvertResult[] = 'bins' in results ? [results] : results
  const own = list.find(({ compare_label }) => compare_label !== 'previous') ?? NOTHING
  const before = list.find(({ compare_label }) => compare_label === 'previous')
  const starts = [...new Set([own, before ?? NOTHING].flatMap(({ bins }) => bins.map(([start]) => start)))].sort((a, b) => a - b)
  const periods = [own, ...(before ? [before] : [])].map((result, index) => {
    const byStart = new Map(result.bins)
    const counts = starts.map((start) => byStart.get(start) ?? 0)
    return { ...result, previous: index === 1, counts, total: counts.reduce((sum, count) => sum + count, 0) }
  })
  const size = starts.length > 1 ? starts[1]! - starts[0]! : 60
  const end = (index: number) => starts[index + 1] ?? starts[index]! + size
  const time = (seconds: number) => formatDuration(seconds, locale)
  const range = (index: number) => `${time(starts[index]!)} – ${time(end(index))}`
  const number = (count: number) => formatValue(count, undefined, { locale })
  const share = (count: number, total: number) => (total ? count / total : null)
  const median = own.median_conversion_time
  const compared = periods.length > 1
  return (
    <Frame
      chart={props}
      empty={periods.every(({ total }) => !total)}
      table={() => ({
        columns: [
          'Time to convert',
          'From (seconds)',
          'To (seconds)',
          ...periods.flatMap(({ previous }) => ['Converted', 'Share'].map((name) => (previous ? `${name} (previous)` : name))),
        ],
        rows: starts.map((from, index) => [
          cell(range(index)),
          cell(from),
          cell(end(index)),
          ...periods.flatMap(({ counts, total }) => {
            const part = share(counts[index]!, total)
            return [cell(counts[index]!, number(counts[index]!)), cell(part, formatShare(part, locale))]
          }),
        ]),
      })}
      notes={periods.flatMap(({ previous, median_conversion_time: middle, average_conversion_time: average }) => [
        previous && 'Faded: previous period',
        middle !== null && `${previous ? 'Previous median' : 'Median'} ${time(middle)}`,
        average !== null && `${previous ? 'Previous average' : 'Average'} ${time(average)}`,
      ])}
    >
      {(width, height) => {
        const bottom = height - 26
        const most = Math.max(...periods.flatMap(({ counts }) => counts))
        const y = linearScale(0, most, bottom, 20, Math.max(1, Math.floor(height / 60)))
        const labels = formatTicks(y.ticks, undefined, locale)
        const left = Math.max(...labels.map(measure)) + 10
        // Half of the last label stands past the last bar.
        const right = width - Math.max(14, measure(time(end(starts.length - 1))) / 2 + 4)
        const slot = (right - left) / starts.length
        const part = slot / periods.length
        const bars = starts.flatMap((from, index) =>
          periods.map(({ previous, counts, total }, period) => {
            const count = counts[index]!
            const x = left + index * slot + period * part
            const top = y.at(count)
            const inner = compared ? 0.5 : 1
            const bar = {
              x: x + (period === 0 ? 1 : inner),
              y: top,
              width: Math.max(1, part - 1 - inner),
              height: bottom - top,
            }
            const mark: Mark = {
              x,
              y: 0,
              width: part,
              height: bottom,
              path: barPath(bar, 'up'),
              anchor: { x: x + part / 2, y: top },
              tip: () => ({
                title: range(index) + (previous ? ' (previous)' : ''),
                rows: [
                  { key: 'count', label: 'Converted', value: number(count) },
                  { key: 'share', label: 'Share', value: formatShare(share(count, total), locale) },
                ],
              }),
              pick: () =>
                onPointClick?.({ from, to: end(index), count, compare_label: previous ? 'previous' : 'current' }),
            }
            return { bar, mark, previous }
          }),
        )
        const first = starts[0]!
        const last = end(starts.length - 1)
        // Labels stand at the edges between bars, where the times apply.
        const edges = [...starts, last]
        const every = Math.max(1, Math.ceil((Math.max(...edges.map((edge) => measure(time(edge)))) + 14) / slot))
        const lineAt = median !== null && median >= first && median <= last ? left + ((median - first) / (last - first)) * (right - left) : null
        return (
          <MarkPlot
            width={width}
            height={height}
            label={`${props.title}. ${starts.length} groups${median === null ? '' : `, median ${time(median)}`}.`}
            marks={bars.map(({ mark }) => mark)}
            pickable={!!onPointClick}
          >
            <svg width={width} height={height} aria-hidden="true">
              {y.ticks.map((tick, index) => (
                <g key={tick}>
                  <path
                    d={`M${left} ${Math.round(y.at(tick)) + 0.5}H${right}`}
                    stroke={tick === 0 ? 'var(--chart-axis)' : 'var(--chart-grid)'}
                  />
                  <text className="muted" x={left - 8} y={y.at(tick)} textAnchor="end" dominantBaseline="central">
                    {labels[index]}
                  </text>
                </g>
              ))}
              {bars.map(
                ({ bar, previous }, index) =>
                  bar.height > 0 && (
                    <path key={index} d={barPath(bar, 'up')} fill={slotColor(0)} opacity={previous ? PREVIOUS_ALPHA : 1} />
                  ),
              )}
              {edges.map((edge, index) =>
                index % every ? null : (
                  <text key={index} className="muted" x={left + index * slot} y={height - 8} textAnchor="middle">
                    {time(edge)}
                  </text>
                ),
              )}
              {lineAt !== null && (
                <>
                  <path d={`M${lineAt} 16V${bottom}`} stroke="var(--color-muted)" strokeWidth="1.5" strokeDasharray="6 4" />
                  <text x={lineAt} y={11} textAnchor={lineAt > width / 2 ? 'end' : 'start'}>
                    Median {time(median!)}
                  </text>
                </>
              )}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}
