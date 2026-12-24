import { useQuery } from '@tanstack/react-query'

import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { DateRangePicker } from '@/components/date-range-picker'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { ErrorState, Skeleton } from '@/components/states'
import { formatNumber } from '@/lib/format'
import { toLocalInput } from '@/lib/zoned'

import { exportMetricsQuery, type MetricInterval, type MetricPoint, type MetricRange, metricsQuery } from './api'
import { formatBytes } from './bytes'

export interface MetricsProps {
  id: string
  range: MetricRange
  onRange: (next: { from?: string | undefined; to?: string | undefined; interval?: MetricInterval | undefined }) => void
}

interface Card {
  label: string
  hint: string
  value: string | undefined
  tone?: 'danger' | 'success' | 'warning'
}

const INK = { danger: 'text-danger', success: 'text-success', warning: 'text-warning' }

interface FrameProps extends Omit<MetricsProps, 'id'> {
  cards: Card[]
  charts: { title: string; results: TrendResult[] | undefined }[]
  error: Error | null
  onRetry: () => void
  isIdle: boolean
}

function Frame({ range, onRange, cards, charts, error, onRetry, isIdle }: FrameProps) {
  const { team } = useCurrentProject()
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-end gap-2">
        <DateRangePicker value={range} onChange={({ date_from, date_to }) => onRange({ from: date_from ?? 'all', to: date_to ?? undefined })} />
        <Select<MetricInterval>
          inline
          aria-label="Interval"
          value={range.interval}
          options={[
            { value: 'hour', label: 'Hour' },
            { value: 'day', label: 'Day' },
            { value: 'week', label: 'Week' },
          ]}
          onChange={(interval) => onRange({ interval })}
        />
      </div>
      <dl className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {cards.map(({ label, hint, value, tone }) => (
          <div key={label} className="rounded-lg border border-line bg-surface px-4 py-3">
            <dt className="text-muted" title={hint}>
              {label}
            </dt>
            <dd className={`text-xl font-semibold tabular-nums ${tone && value !== '0' ? INK[tone] : ''}`}>{value ?? (error ? '–' : <Skeleton className="my-1 h-5 w-16" />)}</dd>
          </div>
        ))}
      </dl>
      {error ? (
        <ErrorState error={error} onRetry={onRetry} />
      ) : (
        charts.map(({ title, results }) => (
          <Panel key={title} title={title}>
            {!results ? (
              <Skeleton className="h-64" />
            ) : isIdle ? (
              <p className="py-12 text-center text-muted">Nothing happened in this time.</p>
            ) : (
              <TimeSeriesChart title={title} results={results} interval={range.interval} timezone={team.timezone} height={280} display="bar" stacked />
            )}
          </Panel>
        ))
      )}
    </div>
  )
}

const LENGTH = { hour: 3_600_000, day: 86_400_000, week: 7 * 86_400_000 }

/**
 * The numbers of each hour, day or week from the first to the last one, as charts need them: the
 * server leaves out those without any. `days` are on the clock of the project.
 */
export function withGaps<Point extends { at: string }>(points: readonly Point[], interval: MetricInterval, timezone: string) {
  const byTime = new Map(points.map((point) => [toLocalInput(point.at, timezone).slice(0, interval === 'hour' ? 13 : 10), point]))
  const [first, last] = [[...byTime.keys()][0], [...byTime.keys()].at(-1)]
  const all: { day: string; point: Point | undefined }[] = []
  if (first === undefined || last === undefined) return all
  // As if the clock were in UTC, where every day has 24 hours.
  const read = (time: string) => Date.parse(time.length > 10 ? `${time}:00:00Z` : `${time}T00:00:00Z`)
  for (let time = read(first); time <= read(last) && all.length < 5000; time += LENGTH[interval]) {
    const key = new Date(time).toISOString().slice(0, first.length)
    all.push({ day: interval === 'hour' ? `${key.replace('T', ' ')}:00:00` : key, point: byTime.get(key) })
  }
  return all
}

function lineOf<Point extends { at: string }>(points: ReturnType<typeof withGaps<Point>>, label: string, order: number, read: (point: Point) => number): TrendResult {
  const data = points.map(({ point }) => (point ? read(point) : 0))
  return { label, order, days: points.map(({ day }) => day), data, count: data.reduce((sum, value) => sum + value, 0) }
}
const shown = (line: TrendResult | undefined) => line && formatNumber(line.count)

/** What became of the events, one line for each. */
export function linesOf(data: readonly MetricPoint[], interval: MetricInterval, timezone: string): TrendResult[] {
  const points = withGaps(data, interval, timezone)
  return [
    lineOf(points, 'Success', 0, (point) => point.sent),
    lineOf(points, 'Failure', 1, (point) => point.failed),
    lineOf(points, 'Skipped', 2, (point) => point.skipped),
    lineOf(points, 'Waiting', 3, (point) => point.pending),
  ]
}

export function DestinationMetrics({ id, range, onRange }: MetricsProps) {
  const { team } = useCurrentProject()
  const { data, error, refetch } = useQuery(metricsQuery(team.id, id, range))
  const lines = data && linesOf(data, range.interval, team.timezone)
  const [sent, failed, skipped, pending] = lines ?? []
  return (
    <Frame
      range={range}
      onRange={onRange}
      error={error}
      onRetry={() => void refetch()}
      isIdle={lines?.every(({ count }) => count === 0) ?? false}
      cards={[
        { label: 'Success', hint: 'The other service has taken them.', value: shown(sent), tone: 'success' },
        { label: 'Failure', hint: 'Given up after all attempts.', value: shown(failed), tone: 'danger' },
        { label: 'Skipped', hint: 'Left out, for example because they are too large.', value: shown(skipped), tone: 'warning' },
        { label: 'Waiting', hint: 'On their way, or before another attempt.', value: shown(pending) },
      ]}
      charts={[{ title: 'Events over time', results: lines }]}
    />
  )
}

export function ExportMetrics({ id, range, onRange }: MetricsProps) {
  const { team } = useCurrentProject()
  const { data, error, refetch } = useQuery(exportMetricsQuery(team.id, id, range))
  const points = data && withGaps(data, range.interval, team.timezone)
  const lines = points && [
    lineOf(points, 'Success', 0, (point) => point.done),
    lineOf(points, 'Failure', 1, (point) => point.failed),
    lineOf(points, 'Cancelled', 2, (point) => point.cancelled),
  ]
  const [done, failed] = lines ?? []
  const rows = points && lineOf(points, 'Events', 0, (point) => point.rows)
  return (
    <Frame
      range={range}
      onRange={onRange}
      error={error}
      onRetry={() => void refetch()}
      isIdle={lines?.every(({ count }) => count === 0) ?? false}
      cards={[
        { label: 'Success', hint: 'Files that were written.', value: shown(done), tone: 'success' },
        { label: 'Failure', hint: 'Files that could not be written after all attempts.', value: shown(failed), tone: 'danger' },
        { label: 'Events exported', hint: 'In all files.', value: shown(rows) },
        { label: 'Bytes exported', hint: 'Of all files, as they are stored.', value: data && formatBytes(data.reduce((sum, { bytes }) => sum + bytes, 0)) },
      ]}
      charts={[
        { title: 'Files over time', results: lines },
        { title: 'Events exported over time', results: rows && [rows] },
      ]}
    />
  )
}
