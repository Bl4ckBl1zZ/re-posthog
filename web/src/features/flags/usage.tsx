import { lazy, Suspense, useState } from 'react'

import { type QuerySpec, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import type { TrendResult } from '@/charts/types'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { EmptyState, LoadingState } from '@/components/states'
import { DataTable } from '@/components/table'
import { formatNumber } from '@/lib/format'

const Chart = lazy(() => import('@/charts').then(({ TimeSeriesChart }) => ({ default: TimeSeriesChart })))

const RANGES = [
  { value: '7', label: 'Last 7 days' },
  { value: '30', label: 'Last 30 days' },
  { value: '90', label: 'Last 90 days' },
] as const

type Row = [day: string | null, response: string, calls: number, people: number]

/** SDKs send this event the first time that somebody gets a result. */
export const usageQuery = (key: string, days: number): QuerySpec => ({
  query: {
    kind: 'HogQLQuery',
    // The totals have no day: somebody who comes on two days is still one person.
    query: `SELECT toString(toDate(timestamp)) AS day, coalesce(toString(properties.$feature_flag_response), 'none') AS response,
  count() AS calls, count(DISTINCT person_id) AS people
FROM events
WHERE event = '$feature_flag_called' AND properties.$feature_flag = {key} AND timestamp >= toStartOfDay(now()) - toIntervalDay({days})
GROUP BY day, response
UNION ALL
SELECT NULL AS day, coalesce(toString(properties.$feature_flag_response), 'none') AS response,
  count() AS calls, count(DISTINCT person_id) AS people
FROM events
WHERE event = '$feature_flag_called' AND properties.$feature_flag = {key} AND timestamp >= toStartOfDay(now()) - toIntervalDay({days})
GROUP BY response
LIMIT 10000`,
    values: { key, days: days - 1 },
  },
})

const names: Record<string, string> = { true: 'On', false: 'Off', none: 'No answer' }
const nameOf = (response: string) => names[response] ?? response

/** One line per result, with a 0 for each day without calls. */
export function toSeries(rows: readonly Row[], days: number, today: string): TrendResult[] {
  const end = Date.parse(`${today}T00:00:00Z`)
  const dates = Array.from({ length: days }, (_, index) =>
    new Date(end - (days - 1 - index) * 86_400_000).toISOString().slice(0, 10),
  )
  return rows
    .filter(([day]) => day === null)
    .toSorted((a, b) => b[2] - a[2])
    .map(([, response, count], order) => {
      const calls = new Map(rows.filter((row) => row[1] === response).map((row) => [row[0], row[2]]))
      return { label: nameOf(response), data: dates.map((date) => calls.get(date) ?? 0), days: dates, count, order }
    })
}

export function FlagUsage({ flagKey }: { flagKey: string }) {
  const { team } = useCurrentProject()
  const [range, setRange] = useState<(typeof RANGES)[number]['value']>('30')
  const days = Number(range)
  const run = useQueryRun<Row[]>(team.id, usageQuery(flagKey, days))
  const today = new Intl.DateTimeFormat('en-CA', { timeZone: team.timezone }).format()
  return (
    <Panel
      flush
      title="Calls"
      description="How often apps asked for this flag, by what they got. An app reports a result once per person until it changes."
      actions={<Select inline aria-label="Time range" options={RANGES} value={range} onChange={setRange} />}
    >
      <QueryView run={run} minHeight="24rem">
        {({ results, timezone, last_refresh }) => {
          const totals = results.filter(([day]) => day === null)
          const all = totals.reduce((sum, [, , calls]) => sum + calls, 0)
          if (all === 0) {
            return (
              <EmptyState title="No calls in this time">
                Either no app asks for this flag, or the SDK does not send <code>$feature_flag_called</code> events.
              </EmptyState>
            )
          }
          return (
            <>
              <div className="p-4">
                <Suspense fallback={<LoadingState />}>
                  <Chart title="Calls per day" results={toSeries(results, days, today)} interval="day" timezone={timezone} computedAt={last_refresh} />
                </Suspense>
              </div>
              <DataTable
                label="Results"
                rows={totals}
                rowKey={([, response]) => response}
                defaultSort={{ column: 'calls', descending: true }}
                columns={[
                  { id: 'result', header: 'Result', cell: ([, response]) => nameOf(response) },
                  { id: 'calls', header: 'Calls', align: 'right', sortValue: (row) => row[2], cell: (row) => formatNumber(row[2]) },
                  { id: 'share', header: 'Share', align: 'right', cell: (row) => `${((row[2] / all) * 100).toFixed(1)}%` },
                  { id: 'people', header: 'People', align: 'right', sortValue: (row) => row[3], cell: (row) => formatNumber(row[3]) },
                ]}
              />
            </>
          )
        }}
      </QueryView>
    </Panel>
  )
}
