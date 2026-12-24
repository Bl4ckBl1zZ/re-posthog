import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { QueryView } from '@/components/query-view'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import type { DestinationFilters, Masking } from './api'
import { completeFilters } from './filters'

/** The filters as a question about the past. */
export function volumeQuery(filters: DestinationFilters) {
  const { events = [], actions = [], properties = [], filter_test_accounts: withoutTests = false } = completeFilters(filters)
  const conditions = (part: { properties?: unknown[] }) => (part.properties?.length ? { properties: part.properties } : {})
  const series = [
    ...events.map((event) => ({ kind: 'EventsNode', event: event.id, name: event.id ?? 'All events', ...conditions(event) })),
    ...actions.map((action) => ({ kind: 'ActionsNode', id: action.id, name: action.name ?? `Action ${action.id}`, ...conditions(action) })),
  ]
  return {
    kind: 'TrendsQuery',
    dateRange: { date_from: '-7d', date_to: null },
    interval: 'day',
    filterTestAccounts: withoutTests,
    properties,
    series: series.length > 0 ? series : [{ kind: 'EventsNode', event: null, name: 'All events' }],
    trendsFilter: { display: 'ActionsBar' },
  }
}

/** How many events of the last week the filters fit, before somebody floods a channel. */
export function Volume({ filters, masking }: { filters: DestinationFilters; masking: Masking | null }) {
  const { team } = useCurrentProject()
  const query = useSettled(JSON.stringify(volumeQuery(filters)), 800)
  const run = useQueryRun<TrendResult[]>(team.id, { query: JSON.parse(query) as ReturnType<typeof volumeQuery> })
  return (
    <section aria-label="Expected volume" className="rounded-lg border border-line bg-surface p-4">
      <h2 className="text-base font-semibold">Expected volume</h2>
      <QueryView run={run} minHeight="9rem">
        {({ results }) => {
          const count = results.reduce((sum, result) => sum + result.count, 0)
          return (
            <>
              <p className="mb-2 text-muted">
                {count === 0 ? (
                  'No event of the last 7 days fits these filters.'
                ) : (
                  <>
                    <strong className="text-text">{formatNumber(count)}</strong> events of the last 7 days fit these filters, about {formatNumber(Math.ceil(count / 7))} a day.
                    {results.length > 1 && ' One that fits several is counted for each.'}
                    {masking && ' Fewer are sent, because of the trigger options.'}
                  </>
                )}
              </p>
              {count > 0 && <TimeSeriesChart title="Events that fit" results={results} interval="day" timezone={team.timezone} height={120} display="bar" stacked />}
            </>
          )
        }}
      </QueryView>
    </section>
  )
}
