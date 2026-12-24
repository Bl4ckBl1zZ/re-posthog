import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ExternalLink } from 'lucide-react'
import type { ReactNode } from 'react'

import { type QueryAnswer, type QueryRun, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { formatShare, type Interval, Sparkline, TimeSeriesChart, type TrendResult } from '@/charts'
import { DateRangePicker } from '@/components/date-range-picker'
import type { PropertyFilter } from '@/components/property-filter'
import { QueryView } from '@/components/query-view'
import { SceneHeader } from '@/components/scene'
import { EmptyState, Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { Tooltip } from '@/components/tooltip'
import { quickProperties, readChoices, writeChoices } from '@/features/dashboards/quick-filters'
import { newInsightLink } from '@/features/insights/links'
import { cx } from '@/lib/cx'
import { type DateRange, isAbsoluteDate, parseRolling } from '@/lib/date-range'
import { formatCompact, formatNumber } from '@/lib/format'

import { ErrorPages } from './parts'
import { QuickFilters, quickFiltersQuery } from './quick-filters'
import type { InsightsSearch } from './routes'
import { rangeOf, ScopeFilters, scopeOf } from './scope-bar'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/insights')

/** Hours for a day or less, else days. */
export function intervalOf({ date_from, date_to }: DateRange): Interval {
  const rolling = parseRolling(date_from)
  if (rolling && date_to === null) {
    const hours = { M: 1 / 60, h: 1, d: 24 }[rolling.unit as 'M' | 'h' | 'd'] ?? Infinity
    return rolling.count * hours <= 25 ? 'hour' : 'day'
  }
  if (date_from === 'dStart' || (date_from === '-1dStart' && date_to === '-1dEnd')) return 'hour'
  if (isAbsoluteDate(date_from) && isAbsoluteDate(date_to)) {
    // Without a time, the last day counts as a whole.
    const end = Date.parse(date_to) + (date_to.length === 10 ? 86_400_000 : 0)
    return end - Date.parse(date_from) <= 25 * 3_600_000 ? 'hour' : 'day'
  }
  return 'day'
}

interface Common {
  dateRange: DateRange
  properties: unknown
  filterTestAccounts: boolean
}

const EXCEPTION = '$exception'
const VERSION = '$app_version'
const APP = '$app_namespace'

const trends = (common: Common, interval: Interval, series: object[], more: object = {}) => ({
  kind: 'TrendsQuery',
  series: series.map((one) => ({ kind: 'EventsNode', ...one })),
  interval,
  ...common,
  ...more,
})

/** The five numbers of the tiles. Crash-free sessions come from two of them. */
const MEASURES = [
  { event: EXCEPTION, custom_name: 'Exceptions' },
  { event: EXCEPTION, custom_name: 'Affected users', math: 'dau' },
  { event: null, custom_name: 'Sessions', math: 'unique_session' },
  { event: EXCEPTION, custom_name: 'Sessions with a crash', math: 'unique_session' },
  {
    event: EXCEPTION,
    custom_name: 'Releases',
    math: 'hogql',
    math_hogql: `uniqIf(tuple(coalesce(toString(properties.${APP}), ''), coalesce(toString(properties.${VERSION}), '')), coalesce(toString(properties.${VERSION}), '') != '')`,
  },
]
const [EXCEPTIONS, , SESSIONS, CRASHES] = MEASURES

/** Issues by the time of their first exception. Filters choose the issues, and do not change when one began. */
const issuesCreated = (common: Common, interval: Interval) => {
  const { dateRange, properties, filterTestAccounts } = common
  return {
    kind: 'HogQLQuery',
    query: `SELECT toString(${interval === 'hour' ? 'toStartOfHour' : 'toStartOfDay'}(first)) AS period, count() AS issues
FROM (
  SELECT issue_id, min(timestamp) AS first
  FROM events
  WHERE event = '$exception'
    AND issue_id IN (SELECT issue_id FROM events WHERE event = '$exception' AND {filters})
  GROUP BY issue_id
)
WHERE first >= {filters.dateRange.from}
GROUP BY period
ORDER BY period
LIMIT 10000`,
    filters: { dateRange, properties, filterTestAccounts },
  }
}

export function InsightsPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const quick = useQuery(quickFiltersQuery(team.id)).data ?? []
  const choices = readChoices(search.quick)
  const change = (next: InsightsSearch) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })

  const scope = scopeOf(search, quickProperties(quick, choices))
  const interval = intervalOf(rangeOf(search))
  const common: Common = {
    dateRange: scope.date_range,
    // Filters of which one is enough are a group, and an insight has groups inside of a group.
    properties: 'values' in scope.filters && scope.filters.type === 'OR' ? { type: 'AND', values: [scope.filters] } : scope.filters,
    filterTestAccounts: scope.filter_test_accounts,
  }
  const volume = trends(common, interval, [EXCEPTIONS!], { trendsFilter: { display: 'ActionsBar' } })
  const users = trends(common, interval, [MEASURES[1]!], { trendsFilter: { display: 'ActionsLineGraph' } })
  const crashFree = trends(common, interval, [SESSIONS!, CRASHES!], {
    trendsFilter: {
      display: 'ActionsLineGraph',
      formulaNodes: [{ formula: '(A - B) / A * 100', custom_name: 'Crash-free sessions' }],
      aggregationAxisPostfix: '%',
    },
  })
  const created = issuesCreated(common, interval)
  const volumeRun = useQueryRun<TrendResult[]>(team.id, { query: volume })
  const createdRun = useQueryRun<[period: string, issues: number][]>(team.id, { query: created })
  const days = volumeRun.data?.results[0]?.days
  const byFilter = (property: string, value: string | null) => {
    const others = (search.filters ?? []).filter(({ type, key }) => type !== 'event' || key !== property)
    const filter: PropertyFilter =
      value === null ? { type: 'event', key: property, operator: 'is_not_set' } : { type: 'event', key: property, operator: 'exact', value: [value] }
    change({ filters: [...others, filter] })
  }

  return (
    <>
      <SceneHeader name="Error tracking" description="Exceptions from your apps, grouped into issues." />
      <ErrorPages />
      <div role="group" aria-label="Filters" className="sticky top-0 z-10 -mx-1 mb-3 flex flex-wrap items-center gap-2 bg-page px-1 py-2 max-md:static">
        <DateRangePicker
          value={rangeOf(search)}
          onChange={({ date_from, date_to }) => change({ date_from: date_from ?? undefined, date_to: date_to ?? undefined })}
        />
        <QuickFilters filters={quick} choices={choices} onChange={(next) => change({ quick: writeChoices(next) })} />
        <ScopeFilters search={search} onChange={change} />
        <span className="flex-1" />
        <Switch
          label="Leave out internal and test users"
          checked={search.external ?? false}
          onChange={(external) => change({ external: external || undefined })}
        />
      </div>
      <div className="flex flex-col gap-6">
        <Section title="Key metrics">
          <Tiles common={common} interval={interval} />
        </Section>
        <Section title="Trends">
          <div className="grid gap-4 xl:grid-cols-2">
            <Card title="Exception volume" description="Exceptions over time" query={volume}>
              <Trend run={volumeRun} title="Exception volume" interval={interval} display="bar" />
            </Card>
            <Card title="Issues created" description="Issues with their first exception in this time" query={created}>
              <Created run={createdRun} days={days} interval={interval} />
            </Card>
            <Card title="Affected users" description="Different people who ran into an exception" query={users}>
              <OwnTrend query={users} title="Affected users" interval={interval} />
            </Card>
            <Card title="Crash-free sessions" description="Share of the sessions without any exception" query={crashFree}>
              <OwnTrend query={crashFree} title="Crash-free sessions" interval={interval} isPercent />
            </Card>
          </div>
        </Section>
        <Section title="Releases">
          <div className="grid gap-4 xl:grid-cols-2">
            <Releases title="Exceptions by release" column="Release" property={VERSION} common={common} interval={interval} onPick={byFilter} />
            <Releases title="Exceptions by app" column="App" property={APP} common={common} interval={interval} onPick={byFilter} />
          </div>
        </Section>
      </div>
    </>
  )
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title}>
      <h2 className="mb-3 text-lg font-semibold">{title}</h2>
      {children}
    </section>
  )
}

function Card({ title, description, query, children }: { title: string; description: string; query: object; children: ReactNode }) {
  const { team } = useCurrentProject()
  return (
    <section aria-label={title} className="flex min-w-0 flex-col rounded-lg border border-line bg-surface">
      <header className="flex items-start gap-2 px-4 pt-3">
        <div className="min-w-0 flex-1">
          <h3 className="font-semibold">{title}</h3>
          <p className="text-xs text-muted">{description}</p>
        </div>
        <Tooltip content="Open as insight">
          <a
            href={newInsightLink(team.id, query, { name: title })}
            target="_blank"
            rel="noopener"
            aria-label={`Open ${title} as insight`}
            className="inline-flex size-7 items-center justify-center rounded-md text-muted hover:bg-sunken hover:text-text"
          >
            <ExternalLink size={14} aria-hidden />
          </a>
        </Tooltip>
      </header>
      {children}
    </section>
  )
}

// --- Numbers -------------------------------------------------------------------------

const totalOf = ({ aggregated_value, count }: TrendResult) => aggregated_value ?? count
const crashFreeOf = (sessions: number, crashes: number) => (sessions > 0 ? ((sessions - crashes) / sessions) * 100 : null)
/** Never rounded up to 100%, which would say that there was no crash at all. */
const percent = (value: number) => `${formatNumber(Math.floor(value * 10) / 10)}%`

interface Tile {
  label: string
  value: number | null
  previous: number | null
  line: (number | null)[]
  /** Whether more of it is good news. */
  isGood: boolean
  format: (value: number) => string
}

function readTiles(totals: readonly TrendResult[], lines: readonly TrendResult[] | undefined): Tile[] {
  const at = (order: number, isPrevious: boolean) => {
    const found = totals.find((one) => (one.order ?? 0) === order && (one.compare_label === 'previous') === isPrevious)
    return found ? totalOf(found) : null
  }
  const lineAt = (order: number) => lines?.find((one) => (one.order ?? 0) === order)?.data ?? []
  const simple = (label: string, order: number, isGood = false): Tile => ({
    label,
    value: at(order, false) ?? 0,
    previous: at(order, true),
    line: lineAt(order),
    isGood,
    format: formatCompact,
  })
  const [before, beforeCrashes] = [at(2, true), at(3, true)]
  return [
    simple('Exceptions', 0),
    simple('Affected users', 1),
    simple('Sessions', 2, true),
    simple('Sessions with a crash', 3),
    {
      label: 'Crash-free sessions',
      value: crashFreeOf(at(2, false) ?? 0, at(3, false) ?? 0),
      previous: before === null ? null : crashFreeOf(before, beforeCrashes ?? 0),
      line: lineAt(2).map((sessions, index) => crashFreeOf(sessions ?? 0, lineAt(3)[index] ?? 0) ?? 100),
      isGood: true,
      format: percent,
    },
    simple('Releases', 4, true),
  ]
}

function Tiles({ common, interval }: { common: Common; interval: Interval }) {
  const { team } = useCurrentProject()
  // Somebody who comes on two days is one person, so the totals are no sums of the days.
  const totals = useQueryRun<TrendResult[]>(team.id, {
    query: trends(common, interval, MEASURES, {
      trendsFilter: { display: 'BoldNumber' },
      ...(common.dateRange.date_from !== 'all' && { compareFilter: { compare: true } }),
    }),
  })
  const lines = useQueryRun<TrendResult[]>(team.id, { query: trends(common, interval, MEASURES, { trendsFilter: { display: 'ActionsLineGraph' } }) })
  return (
    <QueryView run={totals} minHeight="9rem">
      {({ results }) => (
        <dl className="grid grid-cols-2 gap-4 md:grid-cols-3 2xl:grid-cols-6">
          {readTiles(results, lines.data?.results).map((tile) => (
            <TileCard key={tile.label} tile={tile} isLoading={lines.isRunning && !lines.data} isOpen={common.dateRange.date_to === null} />
          ))}
        </dl>
      )}
    </QueryView>
  )
}

function TileCard({ tile, isLoading, isOpen }: { tile: Tile; isLoading: boolean; isOpen: boolean }) {
  const { label, value, previous, line, isGood, format } = tile
  const change = value === null || previous === null || previous === 0 ? null : ((value - previous) / previous) * 100
  const rounded = change === null ? 0 : Math.round(change)
  return (
    <div className="flex min-w-0 flex-col rounded-lg border border-line bg-surface p-3">
      <dt className="flex items-start justify-between gap-2 font-medium">
        <span className="min-w-0 truncate">{label}</span>
        {rounded !== 0 && previous !== null && (
          <Tooltip content={`${format(previous)} in the time before`}>
            <span
              tabIndex={0}
              className={cx('shrink-0 rounded-sm text-xs font-normal tabular-nums', rounded > 0 === isGood ? 'text-success' : 'text-danger')}
            >
              {rounded > 0 ? '+' : '−'}
              {formatNumber(Math.abs(rounded))}%
            </span>
          </Tooltip>
        )}
      </dt>
      <dd className="mt-1 text-2xl font-semibold tabular-nums">{value === null ? '–' : format(value)}</dd>
      <dd className="mt-2">
        {isLoading ? <Skeleton className="h-10 w-full" /> : <Sparkline title={`${label} over time`} data={line} width={180} height={40} incomplete={isOpen} />}
      </dd>
    </div>
  )
}

// --- Charts --------------------------------------------------------------------------

interface TrendProps {
  title: string
  interval: Interval
  display?: 'line' | 'bar'
  isPercent?: boolean
}

function Trend({ run, title, interval, display = 'line', isPercent = false }: TrendProps & { run: QueryRun<TrendResult[]> }) {
  return (
    <QueryView run={run} minHeight="19rem">
      {({ results, timezone, last_refresh }) => (
        <div className="px-4 pt-2">
          <TimeSeriesChart
            title={title}
            height={240}
            toolbar={false}
            legend={false}
            results={results}
            interval={interval}
            display={display}
            timezone={timezone}
            computedAt={last_refresh}
            {...(isPercent && { format: { kind: 'percentage' } })}
          />
        </div>
      )}
    </QueryView>
  )
}

function OwnTrend({ query, ...props }: TrendProps & { query: ReturnType<typeof trends> }) {
  const { team } = useCurrentProject()
  return <Trend {...props} run={useQueryRun<TrendResult[]>(team.id, { query })} />
}

/** With a 0 for each period without a new issue. The periods are those of the chart beside it. */
function Created({ run, days, interval }: { run: QueryRun<[string, number][]>; days: string[] | undefined; interval: Interval }) {
  const short = (day: string) => day.replace('T', ' ').slice(0, interval === 'hour' ? 13 : 10)
  return (
    <QueryView run={run} minHeight="19rem">
      {({ results, timezone, last_refresh }: QueryAnswer<[string, number][]>) => {
        const found = new Map(results.map(([period, issues]) => [short(period), issues]))
        const all = days ?? results.map(([period]) => short(period))
        const data = all.map((day) => found.get(short(day)) ?? 0)
        const series: TrendResult = { label: 'Issues created', data, days: all, count: data.reduce((sum, value) => sum + value, 0), order: 0 }
        return (
          <div className="px-4 pt-2">
            <TimeSeriesChart
              title="Issues created"
              height={240}
              toolbar={false}
              legend={false}
              results={[series]}
              interval={interval}
              display="bar"
              timezone={timezone}
              computedAt={last_refresh}
            />
          </div>
        )
      }}
    </QueryView>
  )
}

// --- Releases ------------------------------------------------------------------------

const NONE = '$$_posthog_breakdown_null_$$'
const OTHER = '$$_posthog_breakdown_other_$$'
const SHOWN = 10

interface ReleasesProps {
  title: string
  column: string
  property: string
  common: Common
  interval: Interval
  /** Null for exceptions that do not say it. */
  onPick: (property: string, value: string | null) => void
}

/** Which version or app the exceptions come from, over time and as a list. A click on a row filters by it. */
function Releases({ title, column, property, common, interval, onPick }: ReleasesProps) {
  const { team } = useCurrentProject()
  const query = trends(common, interval, [EXCEPTIONS!], {
    trendsFilter: { display: 'ActionsBar' },
    breakdownFilter: { breakdown: property, breakdown_type: 'event', breakdown_limit: SHOWN },
  })
  const run = useQueryRun<TrendResult[]>(team.id, { query })
  const nameOf = ({ breakdown_value: value }: TrendResult) =>
    value === OTHER ? 'Others' : value === NONE || value === '' || value == null ? 'Unknown' : String(value)
  return (
    <Card title={title} description={`The ${SHOWN} with the most exceptions`} query={query}>
      <QueryView run={run} minHeight="24rem">
        {({ results, timezone, last_refresh }) => {
          const total = results.reduce((sum, { count }) => sum + count, 0)
          if (total === 0) return <EmptyState title="No exceptions in this time" />
          const columns: Column<TrendResult>[] = [
            {
              id: 'name',
              header: column,
              cell: (one) =>
                one.breakdown_value === OTHER ? (
                  <span className="text-muted">Others</span>
                ) : (
                  <button
                    type="button"
                    title="Filter by it"
                    onClick={() => onPick(property, nameOf(one) === 'Unknown' ? null : nameOf(one))}
                    className="rounded-sm text-left wrap-anywhere hover:text-accent hover:underline"
                  >
                    {nameOf(one)}
                  </button>
                ),
            },
            { id: 'count', header: 'Exceptions', align: 'right', cell: ({ count }) => formatNumber(count), sortValue: ({ count }) => count },
            { id: 'share', header: 'Share', align: 'right', cell: ({ count }) => formatShare(count / total) },
          ]
          return (
            <>
              <div className="px-4 pt-2">
                <TimeSeriesChart
                  title={title}
                  height={200}
                  toolbar={false}
                  legend={false}
                  stacked
                  results={results.map((one) => ({ ...one, label: nameOf(one) }))}
                  interval={interval}
                  display="bar"
                  timezone={timezone}
                  computedAt={last_refresh}
                />
              </div>
              <DataTable
                label={title}
                columns={columns}
                rows={results}
                rowKey={(one) => String(one.breakdown_value ?? '')}
                defaultSort={{ column: 'count', descending: true }}
              />
            </>
          )
        }}
      </QueryView>
    </Card>
  )
}
