import { getRouteApi } from '@tanstack/react-router'
import { RefreshCw } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'

import { type QuerySpec, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import type { Interval, TrendResult } from '@/charts/types'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { DateRangePicker } from '@/components/date-range-picker'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { LoadingState } from '@/components/states'
import { DataTable } from '@/components/table'
import { PersonName } from '@/features/persons/person-card'
import type { DateRange } from '@/lib/date-range'
import { formatDateTime, formatNumber } from '@/lib/format'
import { plainText } from '@/lib/plain-text'

import type { FeatureFlag } from './api'

const Chart = lazy(() => import('@/charts').then(({ TimeSeriesChart }) => ({ default: TimeSeriesChart })))
const route = getRouteApi('/signed-in/project/$teamId/feature_flags/$flagId')

const LAST_MONTH: DateRange = { date_from: '-30d', date_to: null }
const ofFlag = (key: string) => [{ type: 'event', key: '$feature_flag', operator: 'exact', value: key }]

/** SDKs send this event the first time that somebody gets a result. */
export const callsQuery = (key: string, dateRange: DateRange, math: 'total' | 'dau'): QuerySpec => ({
  query: {
    kind: 'TrendsQuery',
    series: [{ kind: 'EventsNode', event: '$feature_flag_called', name: '$feature_flag_called', math, properties: ofFlag(key) }],
    breakdownFilter: { breakdown: '$feature_flag_response', breakdown_type: 'event' },
    dateRange,
    interval: 'day',
  },
})

type Row = [response: string, calls: number, people: number]

/** Somebody who comes on two days is still one person. */
export const totalsQuery = (key: string, dateRange: DateRange): QuerySpec => ({
  query: {
    kind: 'HogQLQuery',
    query: `SELECT coalesce(toString(properties.$feature_flag_response), 'none') AS response,
  count() AS calls, count(DISTINCT person_id) AS people
FROM events
WHERE event = '$feature_flag_called' AND properties.$feature_flag = {key} AND {filters}
GROUP BY response
ORDER BY calls DESC
LIMIT 100`,
    values: { key },
    filters: { dateRange },
  },
})

const names: Record<string, string> = { true: 'Enabled', false: 'Disabled', none: 'No answer', $$_posthog_breakdown_null_$$: 'No answer' }
export const nameOf = (response: string) => names[response] ?? response

const named = (results: readonly TrendResult[]) =>
  results.map((result) => ({ ...result, label: nameOf(String(result.breakdown_value ?? result.label)) }))

/** How often apps asked for the flag, what they got, and each single call. */
export function FlagUsage({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const { date_from: from, date_to: to } = route.useSearch()
  const navigate = route.useNavigate()
  const range: DateRange = from === undefined && to === undefined ? LAST_MONTH : { date_from: from ?? null, date_to: to ?? null }
  const isOff = flag.deleted
  const calls = useQueryRun<TrendResult[]>(team.id, isOff ? null : callsQuery(flag.key, range, 'total'))
  const people = useQueryRun<TrendResult[]>(team.id, isOff ? null : callsQuery(flag.key, range, 'dau'))
  const totals = useQueryRun<Row[]>(team.id, isOff ? null : totalsQuery(flag.key, range))
  const all = [calls, people, totals]
  if (isOff) return <Banner>Usage data is not shown for a deleted feature flag.</Banner>
  const charts = [
    { run: calls, title: 'Total volume', about: `Shows the number of total calls made on feature flag with key: ${flag.key}` },
    { run: people, title: 'Total unique users', about: `Shows the number of total unique users that called feature flag with key: ${flag.key}` },
  ]
  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center gap-2">
        <DateRangePicker
          value={range}
          onChange={({ date_from, date_to }) =>
            void navigate({ search: (before) => ({ ...before, date_from: date_from ?? undefined, date_to: date_to ?? undefined }), replace: true })
          }
        />
        <Button icon={<RefreshCw size={14} aria-hidden />} loading={all.some(({ isRunning }) => isRunning)} onClick={() => all.forEach(({ refresh }) => refresh())}>
          Reload
        </Button>
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        {charts.map(({ run, title, about }) => (
          <Panel key={title} flush title={title} description={about}>
            <QueryView run={run} minHeight="20rem">
              {({ results, timezone, last_refresh: computedAt }) => (
                <div className="p-4">
                  {results.length === 0 ? (
                    <p className="py-10 text-center text-muted">No calls in this time. Try widening the date range.</p>
                  ) : (
                    <Suspense fallback={<LoadingState />}>
                      <Chart title={title} results={named(results)} interval={'day' satisfies Interval} timezone={timezone} computedAt={computedAt} />
                    </Suspense>
                  )}
                </div>
              )}
            </QueryView>
          </Panel>
        ))}
      </div>
      <Panel flush title="Results">
        <QueryView run={totals} minHeight="8rem" quiet>
          {({ results }) => {
            const sum = results.reduce((before, [, count]) => before + count, 0)
            return (
              <DataTable
                label="Results"
                rows={results}
                rowKey={([response]) => response}
                defaultSort={{ column: 'calls', descending: true }}
                empty={
                  <p className="px-4 py-6 text-muted">
                    Either no app asks for this flag, or the SDK does not send <code>$feature_flag_called</code> events.
                  </p>
                }
                columns={[
                  { id: 'result', header: 'Result', cell: ([response]) => nameOf(response) },
                  { id: 'calls', header: 'Calls', align: 'right', sortValue: (row) => row[1], cell: (row) => formatNumber(row[1]) },
                  { id: 'share', header: 'Share', align: 'right', cell: (row) => `${((row[1] / sum) * 100).toFixed(1)}%` },
                  { id: 'people', header: 'Users', align: 'right', sortValue: (row) => row[2], cell: (row) => formatNumber(row[2]) },
                ]}
              />
            )
          }}
        </QueryView>
      </Panel>
      <div>
        <h2 className="text-base font-semibold">Log</h2>
        <p className="text-muted">Feature flag calls for “{flag.key}” will appear here</p>
      </div>
      <Calls flagKey={flag.key} range={range} />
    </div>
  )
}

type Call = [
  uuid: string,
  timestamp: string,
  distinctId: string,
  response: unknown,
  url: string | null,
  library: string | null,
  properties: string | Record<string, unknown>,
]
const STEP = 100
const MOST = 1000

/** The single calls, newest first, with who made them and what they got. */
function Calls({ flagKey, range }: { flagKey: string; range: DateRange }) {
  const { team } = useCurrentProject()
  const [limit, setLimit] = useState(STEP)
  const run = useQueryRun<Call[]>(team.id, {
    query: {
      kind: 'EventsQuery',
      select: ['uuid', 'timestamp', 'distinct_id', 'properties.$feature_flag_response', 'properties.$current_url', 'properties.$lib', 'properties'],
      event: '$feature_flag_called',
      properties: ofFlag(flagKey),
      orderBy: ['timestamp DESC'],
      after: range.date_from ?? 'all',
      ...(range.date_to !== null && { before: range.date_to }),
      limit,
    },
  })
  return (
    <Panel flush>
      <QueryView run={run} minHeight="12rem">
        {({ results, hasMore }) => (
          <>
            <DataTable
              label="Feature flag calls"
              rows={results}
              rowKey={([uuid]) => uuid}
              empty={<p className="px-4 py-6 text-muted">No feature flag calls. Try widening the date range.</p>}
              expand={([, , , , , , properties]) => (
                <div className="p-3">
                  <CodeBlock label="Properties" code={JSON.stringify(typeof properties === 'string' ? JSON.parse(properties) : properties, null, 2)} />
                </div>
              )}
              columns={[
                { id: 'person', header: 'Person', cell: ([, , distinctId]) => <PersonName person={{ distinctId }} /> },
                { id: 'response', header: 'Response', cell: ([, , , response]) => nameOf(plainText(response ?? 'none')) },
                { id: 'url', header: 'URL / Screen', belowOnPhone: true, cell: ([, , , , url]) => <span className="wrap-anywhere">{url}</span> },
                { id: 'library', header: 'Library', belowOnPhone: true, cell: ([, , , , , library]) => library },
                {
                  id: 'time',
                  header: 'Time',
                  belowOnPhone: true,
                  cell: ([, timestamp]) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(timestamp, team.timezone)}</span>,
                },
              ]}
            />
            {hasMore && limit < MOST && (
              <div className="flex justify-center border-t border-line py-2">
                <Button size="sm" loading={run.isRunning} onClick={() => setLimit(Math.min(MOST, limit * 3))}>
                  Load more
                </Button>
              </div>
            )}
          </>
        )}
      </QueryView>
    </Panel>
  )
}
