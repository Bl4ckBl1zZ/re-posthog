import { useState } from 'react'

import { type QueryRun, useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { formatDuration, formatShare, PlacesCredit, WorldMap } from '@/charts'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { formatNumber } from '@/lib/format'

import { common, type Pair } from './api'
import { type Breakdown, showValue } from './breakdowns'
import { Change } from './change'
import { useWebState } from './use-search'
import { WhenSeen } from './when-seen'

interface Row {
  value: unknown
  numbers: Record<string, Pair>
  share: number | null
}

interface Measure {
  label: string
  /** In `orderBy`. */
  order: string
  show: (value: number) => string
  moreIsBad?: boolean
}

const MEASURES: Record<string, Measure> = {
  visitors: { label: 'Visitors', order: 'Visitors', show: formatNumber },
  views: { label: 'Views', order: 'Views', show: formatNumber },
  clicks: { label: 'Clicks', order: 'Clicks', show: formatNumber },
  avg_time_on_page: { label: 'Time on page', order: 'AvgTimeOnPage', show: (value) => formatDuration(value) },
  bounce_rate: { label: 'Bounce rate', order: 'BounceRate', show: (value) => formatShare(value), moreIsBad: true },
  total_conversions: { label: 'Conversions', order: 'TotalConversions', show: formatNumber },
  unique_conversions: { label: 'Converted', order: 'UniqueConversions', show: formatNumber },
  conversion_rate: { label: 'Rate', order: 'ConversionRate', show: (value) => formatShare(value) },
  rage_clicks: { label: 'Rage clicks', order: 'RageClicks', show: formatNumber, moreIsBad: true },
  dead_clicks: { label: 'Dead clicks', order: 'DeadClicks', show: formatNumber, moreIsBad: true },
  errors: { label: 'Errors', order: 'Errors', show: formatNumber, moreIsBad: true },
}

/** Rows by the names of their columns, since every breakdown has other ones. */
function readRows(columns: readonly string[], results: readonly (readonly unknown[])[]): { names: string[]; rows: Row[] } {
  const keys = columns.map((name) => name.replace('context.columns.', ''))
  const names = keys.filter((key) => key in MEASURES)
  const share = keys.indexOf('ui_fill_fraction')
  const rows = results.map((row) => ({
    value: row[0],
    numbers: Object.fromEntries(names.map((name) => [name, row[keys.indexOf(name)] as Pair])),
    share: share < 0 ? null : (row[share] as number | null),
  }))
  return { names, rows }
}

type Results = unknown[][]

function useBreakdown(breakdown: Breakdown, sort: Sort | undefined, limit: number): QueryRun<Results> {
  const teamId = useTeamId()
  const { search } = useWebState()
  const { id, withBounces, withTime } = breakdown
  const order = sort && MEASURES[sort.column]
  const query = {
    ...common(search),
    ...(id === 'ExternalClicks'
      ? { kind: 'WebExternalClicksTableQuery', stripQueryParams: true }
      : {
          kind: 'WebStatsTableQuery',
          breakdownBy: id === 'Map' ? 'Country' : id,
          includeBounceRate: withBounces ?? false,
          includeAvgTimeOnPage: withTime ?? false,
        }),
    ...(order && { orderBy: [order.order, sort.descending ? 'DESC' : 'ASC'] }),
    limit,
  }
  return useQueryRun<Results>(teamId, { query })
}

function BreakdownTable({ breakdown }: { breakdown: Breakdown }) {
  const { search, drill } = useWebState()
  const [sort, setSort] = useState<Sort>()
  const [limit, setLimit] = useState(10)
  const run = useBreakdown(breakdown, sort, limit)
  const filters = breakdown.filters
  return (
    <QueryView run={run} minHeight="24rem">
      {({ results, columns: found, hasMore }) => {
        const { names, rows } = readRows(found ?? [], results)
        const columns: Column<Row>[] = [
          {
            id: 'value',
            header: breakdown.name,
            cell: ({ value, share }) => {
              const text = showValue(breakdown.id, value)
              return (
                <span className="relative flex min-w-32 items-center">
                  <span
                    aria-hidden
                    className="absolute -inset-y-0.5 -left-1.5 rounded-sm bg-accent-soft"
                    style={{ width: `${Math.min(100, (share ?? 0) * 100)}%` }}
                  />
                  {filters ? (
                    <button
                      type="button"
                      title={`Show only ${text}`}
                      className="relative rounded-sm text-left wrap-anywhere hover:underline"
                      onClick={() => drill(filters(value, search.clean ?? true))}
                    >
                      {text}
                    </button>
                  ) : (
                    <span className="relative wrap-anywhere">{text}</span>
                  )}
                </span>
              )
            },
          },
          ...names.map((name): Column<Row> => {
            const { label, show, moreIsBad = false } = MEASURES[name]!
            return {
              id: name,
              header: label,
              align: 'right',
              belowOnPhone: name !== names[0],
              sortValue: ({ numbers }) => numbers[name]?.[0],
              cell: ({ numbers }) => {
                const [now, before] = numbers[name] ?? [null, null]
                return (
                  <span className="inline-flex items-baseline gap-1.5">
                    <Change now={now} before={before} moreIsBad={moreIsBad} />
                    <span>{now === null ? '–' : show(now)}</span>
                  </span>
                )
              },
            }
          }),
        ]
        return (
          <>
            <DataTable
              label={breakdown.label}
              columns={columns}
              rows={rows}
              rowKey={({ value }) => JSON.stringify(value)}
              sort={sort}
              // The largest first, which is what people look for.
              onSortChange={(next) => setSort(next.column === sort?.column ? next : { ...next, descending: true })}
              empty={<EmptyState title="Nothing in this time">Try a longer time range or fewer filters.</EmptyState>}
            />
            {hasMore && (
              <button type="button" className="px-4 py-2 text-left text-accent hover:underline" onClick={() => setLimit(limit * 5)}>
                Show more
              </button>
            )}
          </>
        )
      }}
    </QueryView>
  )
}

function CountryMap({ breakdown }: { breakdown: Breakdown }) {
  const { drill } = useWebState()
  const run = useBreakdown(breakdown, undefined, 300)
  return (
    <QueryView run={run} minHeight="24rem">
      {({ results }) => (
        <div className="p-4">
          <WorldMap
            title="Visitors by country"
            results={results.map(([code, visitors]) => {
              const [now] = visitors as Pair
              return { label: showValue('Country', code), breakdown_value: code as string | null, count: now ?? 0, data: [], days: [] }
            })}
            onPointClick={({ result }) => {
              if (typeof result.breakdown_value === 'string') drill(breakdown.filters?.(result.breakdown_value, false) ?? [])
            }}
          />
        </div>
      )}
    </QueryView>
  )
}

/** One panel for breakdowns of one kind. */
export function BreakdownPanel({
  title,
  choices,
  open,
  onOpen,
}: {
  title: string
  choices: readonly Breakdown[]
  open: string | undefined
  onOpen: (id: string) => void
}) {
  const breakdown = choices.find(({ id }) => id === open) ?? choices[0]!
  return (
    <section className="min-w-0 rounded-lg border border-line bg-surface">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-4 py-3">
        <h2 className="text-base font-semibold">{title}</h2>
        <Select
          aria-label={`${title} by`}
          inline
          options={choices.map(({ id, label }) => ({ value: id, label }))}
          value={breakdown.id}
          onChange={onOpen}
        />
      </div>
      <WhenSeen>
        {breakdown.id === 'Map' ? (
          <CountryMap breakdown={breakdown} />
        ) : (
          <BreakdownTable key={breakdown.id} breakdown={breakdown} />
        )}
        {['Country', 'Region', 'City'].includes(breakdown.id) && (
          <p className="px-4 py-2 text-xs text-muted">
            <PlacesCredit />
          </p>
        )}
      </WhenSeen>
    </section>
  )
}
