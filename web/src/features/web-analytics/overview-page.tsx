import { useMemo, useState } from 'react'

import { type QueryNode, type QueryRun, useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import {
  formatDuration,
  formatShare,
  type RetentionResult,
  RetentionTable,
  TimeSeriesChart,
  type TrendResult,
  WeekHeatmap,
  type WeekResult,
} from '@/charts'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { newInsightLink } from '@/features/insights/links'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { chartInterval, common, goalSeries, isCompared, type OverviewItem, type Pair, trends, views } from './api'
import { BreakdownTile, seriesTable, SingleTile, useTold } from './breakdown-tile'
import { DEVICES, FRUSTRATION, PAGES, PLACES, SOURCES } from './breakdowns'
import { Change } from './change'
import { ErrorsTile, RecordingsTile } from './cross-tiles'
import { type TileTable, useExported, type Value } from './exports'
import { WebFilterBar } from './filter-bar'
import { IntervalPicker } from './interval-picker'
import { LargeView } from './large-view'
import type { Goal, WebSearch } from './search'
import { CopyTable, InsightLink, MoreButton, TileTabs, WebTile } from './tile'
import { useWebState } from './use-search'
import { WhenSeen } from './when-seen'

const LABELS: Record<string, string> = {
  visitors: 'Visitors',
  views: 'Page views',
  sessions: 'Sessions',
  'session duration': 'Session duration',
  'bounce rate': 'Bounce rate',
  'total conversions': 'Total conversions',
  'unique conversions': 'Unique conversions',
  'conversion rate': 'Conversion rate',
}

function showItem({ kind, value }: Pick<OverviewItem, 'kind' | 'value'>): string {
  if (value === null) return '–'
  if (kind === 'duration_s') return formatDuration(value)
  return kind === 'percentage' ? formatShare(value / 100) : formatNumber(value)
}

export interface Chart {
  id: string
  tab: string
  title: string
  /** The number at the top that shows it. */
  item: string
  query: (search: WebSearch) => QueryNode
}

const counted = (id: string, tab: string, title: string, math: string): Chart => ({
  id,
  tab,
  title,
  item: id,
  query: (search) => trends('chart', [views(math, title)], search),
})
const VISITORS = counted('visitors', 'Visitors', 'Unique visitors', 'dau')
const CHARTS = [VISITORS, counted('views', 'Views', 'Page views', 'total'), counted('sessions', 'Sessions', 'Unique sessions', 'unique_session')]

const goalCharts = (goal: Goal): Chart[] => [
  VISITORS,
  {
    id: 'unique-conversions',
    tab: 'Unique conversions',
    title: 'Unique conversions',
    item: 'unique conversions',
    query: (search) => trends('chart', [goalSeries(goal, 'dau', 'Unique conversions')], search),
  },
  {
    id: 'total-conversions',
    tab: 'Total conversions',
    title: 'Total conversions',
    item: 'total conversions',
    query: (search) => trends('chart', [goalSeries(goal, 'total', 'Total conversions')], search),
  },
  {
    id: 'conversion-rate',
    tab: 'Conversion rate',
    title: 'Conversion rate',
    item: 'conversion rate',
    query: (search) =>
      trends('chart', [goalSeries(goal, 'dau', 'Unique conversions'), views('dau', 'Unique visitors')], search, {
        trendsFilter: { formulaNodes: [{ formula: 'A / B', custom_name: 'Conversion rate' }], aggregationAxisFormat: 'percentage_scaled' },
      }),
  },
]

/** With a goal there are other charts. */
export const chartsOf = ({ goal }: WebSearch) => (goal ? goalCharts(goal) : CHARTS)
export const chartOf = (search: WebSearch) => chartsOf(search).find(({ id }) => id === search.chart) ?? VISITORS

function Numbers({ items }: { items: OverviewItem[] }) {
  const { search, change } = useWebState()
  const charts = chartsOf(search)
  const chosen = chartOf(search)
  return (
    <ul className="grid grid-cols-[repeat(auto-fit,minmax(10rem,1fr))] gap-2">
      {items.map((item) => {
        const { key, value, previous, isIncreaseBad } = item
        const chart = charts.find((one) => one.item === key)
        const content = (
          <>
            <span className="py-0.5 text-xs font-bold text-muted uppercase">{LABELS[key] ?? key}</span>
            <span className="flex flex-1 items-center text-2xl font-semibold tabular-nums">{showItem(item)}</span>
            <span className="flex min-h-5 flex-wrap items-center justify-center gap-x-1.5 text-xs text-muted">
              <Change now={value} before={previous} moreIsBad={isIncreaseBad ?? false} />
              {previous !== null && <span>before: {showItem({ ...item, value: previous })}</span>}
            </span>
          </>
        )
        const box = 'flex h-30 w-full flex-col items-center justify-between rounded-md border bg-surface p-2 text-center'
        return (
          <li key={key}>
            {chart ? (
              <button
                type="button"
                title={`Show ${chart.title.toLowerCase()} in the chart`}
                aria-pressed={chart.id === chosen.id}
                onClick={() => change({ chart: chart.id })}
                className={cx(box, 'hover:bg-sunken', chart.id === chosen.id ? 'border-accent' : 'border-line')}
              >
                {content}
              </button>
            ) : (
              <div className={cx(box, 'border-line')}>{content}</div>
            )}
          </li>
        )
      })}
    </ul>
  )
}

function overviewTable(items: readonly OverviewItem[]): TileTable {
  return { columns: ['Metric', 'Current', 'Previous'], rows: items.map(({ key, value, previous }): Value[] => [LABELS[key] ?? key, value, previous]) }
}

function Summary() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const run = useQueryRun<OverviewItem[]>(teamId, { query: { ...common(search), kind: 'WebOverviewQuery' } })
  const { data } = run
  const table = useMemo(() => (data ? overviewTable(data.results) : null), [data])
  useExported('Overview', table)
  return (
    <section aria-label="Summary" className="col-span-full min-w-0">
      <QueryView run={run} minHeight="7.5rem" quiet>
        {({ results }) => <Numbers items={results} />}
      </QueryView>
    </section>
  )
}

interface VisitsChartProps {
  chart: Chart
  search: WebSearch
  height: number
  onTable: (table: TileTable | null) => void
}

export function VisitsChart({ chart, search, height, onTable }: VisitsChartProps) {
  const { team } = useCurrentProject()
  const run = useQueryRun<TrendResult[]>(team.id, { query: chart.query(search) })
  const { data } = run
  const table = useMemo(() => (data ? seriesTable(data.results) : null), [data])
  useTold(table, onTable)
  return (
    <>
      <div className="flex justify-end px-4 pt-3">
        <IntervalPicker />
      </div>
      <QueryView run={run} minHeight={`${height + 80}px`}>
        {({ results, last_refresh }) => (
          <div className="px-4 pt-2 pb-4">
            <TimeSeriesChart
              title={`${chart.title} over time`}
              results={results}
              interval={chartInterval(search)}
              timezone={team.timezone}
              computedAt={last_refresh}
              {...(chart.id === 'conversion-rate' && { format: { kind: 'percentage_scaled' } as const })}
              height={height}
            />
          </div>
        )}
      </QueryView>
    </>
  )
}

function ChartTile() {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const [table, setTable] = useState<TileTable | null>(null)
  const [isLarge, setLarge] = useState(false)
  const chart = chartOf(search)
  const insight = newInsightLink(teamId, chart.query(search), { name: chart.title })
  useExported(chart.title, table)
  return (
    <WebTile
      title={chart.title}
      className="md:col-span-2 2xl:order-1"
      tabs={<TileTabs label="Chart" options={chartsOf(search)} value={chart.id} onChange={(id) => change({ chart: id })} />}
      buttons={
        <>
          <CopyTable title={chart.title} table={table} />
          <InsightLink href={insight} />
          <MoreButton title={chart.title} onClick={() => setLarge(true)} />
        </>
      }
    >
      <VisitsChart chart={chart} search={search} height={300} onTable={setTable} />
      {isLarge && (
        <LargeView title={chart.title} insight={insight} onClose={() => setLarge(false)}>
          {(onTable) => <VisitsChart chart={chart} search={search} height={520} onTable={onTable} />}
        </LargeView>
      )}
    </WebTile>
  )
}

type GoalRow = [name: string, people: Pair, total: Pair, rate: Pair]
const GOAL_ORDER: Record<string, string> = { people: 'ConvertingUsers', total: 'TotalConversions', rate: 'ConversionRate' }
const GOAL_COLUMNS = ['Converting visitors', 'Total conversions', 'Conversion rate']

function goalTable(rows: readonly GoalRow[], compared: boolean): TileTable {
  return {
    columns: ['Action', ...GOAL_COLUMNS.flatMap((name) => (compared ? [`${name} (current)`, `${name} (previous)`] : [name]))],
    rows: rows.map(([name, ...numbers]): Value[] => [name, ...numbers.flatMap(([now, before]) => (compared ? [now, before] : [now]))]),
  }
}

function GoalsContent({ onTable }: { onTable: (table: TileTable | null) => void }) {
  const teamId = useTeamId()
  const { search } = useWebState()
  const [sort, setSort] = useState<Sort>({ column: 'people', descending: true })
  const { conversionGoal: _, ...rest } = common(search)
  const orderBy = [GOAL_ORDER[sort.column], sort.descending ? 'DESC' : 'ASC']
  const run = useQueryRun<GoalRow[]>(teamId, { query: { ...rest, kind: 'WebGoalsQuery', orderBy } })
  const { data } = run
  const compared = isCompared(search)
  const table = useMemo(() => (data ? goalTable(data.results, compared) : null), [data, compared])
  useTold(table, onTable)
  const number = (id: string, header: string, at: 1 | 2 | 3, show: (value: number) => string): Column<GoalRow> => ({
    id,
    header,
    align: 'right',
    belowOnPhone: at !== 1,
    sortValue: (row) => row[at][0],
    cell: (row) => {
      const [now, before] = row[at]
      return (
        <span className="inline-flex items-baseline gap-1.5">
          <Change now={now} before={before} />
          <span>{now === null ? '–' : show(now)}</span>
        </span>
      )
    },
  })
  return (
    <QueryView run={run} minHeight="12rem">
      {({ results }) => (
        <DataTable
          label="Goals"
          columns={[
            { id: 'name', header: 'Action', cell: ([name]) => name },
            number('people', 'Converting visitors', 1, formatNumber),
            number('total', 'Total', 2, formatNumber),
            number('rate', 'Rate', 3, (value) => formatShare(value)),
          ]}
          rows={results}
          rowKey={([name]) => name}
          sort={sort}
          onSortChange={setSort}
          empty={<EmptyState title="No actions yet">Actions of this project show up here as goals.</EmptyState>}
        />
      )}
    </QueryView>
  )
}

function GoalsTile() {
  const [table, setTable] = useState<TileTable | null>(null)
  useExported('Goals', table)
  return (
    <WebTile
      title="Goals"
      about="How many visitors did each action. Pinned actions come first, and five are shown."
      className="md:col-span-2 2xl:order-12"
      buttons={<CopyTable title="Goals" table={table} />}
    >
      <WhenSeen>
        <GoalsContent onTable={setTable} />
      </WhenSeen>
    </WebTile>
  )
}

function retentionQuery(search: WebSearch): QueryNode {
  const { dateRange, properties, filterTestAccounts } = common(search)
  const retentionFilter = { retentionType: 'retention_first_time', retentionReference: 'total', totalIntervals: 8, period: 'Week' }
  return { kind: 'RetentionQuery', dateRange, properties, filterTestAccounts, retentionFilter, tags: { productKey: 'web_analytics' } }
}

function retentionTable(results: readonly RetentionResult[]): TileTable {
  const weeks = Math.max(0, ...results.map(({ values }) => values.length))
  return {
    columns: ['Week', ...Array.from({ length: weeks }, (_, week) => `Week ${week}`)],
    rows: results.map(({ date, values }): Value[] => [date, ...Array.from({ length: weeks }, (_, week) => values[week]?.count ?? null)]),
  }
}

function RetentionContent({ onTable }: { onTable: (table: TileTable | null) => void }) {
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const run = useQueryRun<RetentionResult[]>(team.id, { query: retentionQuery(search) })
  const { data } = run
  const table = useMemo(() => (data ? retentionTable(data.results) : null), [data])
  useTold(table, onTable)
  return (
    <QueryView run={run}>
      {({ results, last_refresh }) =>
        results.every(({ values }) => !values[0]?.count) ? (
          <EmptyState title="Nobody new in these weeks" />
        ) : (
          <div className="p-4">
            <RetentionTable title="Retention by week" results={results} interval="week" timezone={team.timezone} computedAt={last_refresh} />
          </div>
        )
      }
    </QueryView>
  )
}

function RetentionTile() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const [table, setTable] = useState<TileTable | null>(null)
  useExported('Retention', table)
  return (
    <WebTile
      title="Retention"
      about="Of the people who saw a page for the first time in a week, how many came back in the weeks after."
      className="col-span-full 2xl:order-12"
      buttons={
        <>
          <CopyTable title="Retention" table={table} />
          <InsightLink href={newInsightLink(teamId, retentionQuery(search), { name: 'Retention' })} />
        </>
      }
    >
      <WhenSeen>
        <RetentionContent onTable={setTable} />
      </WhenSeen>
    </WebTile>
  )
}

const HOURS = [
  { id: 'users', tab: 'Unique users', math: 'dau', title: 'Active hours: unique users' },
  { id: 'views', tab: 'Total pageviews', math: 'total', title: 'Active hours: total pageviews' },
] as const
type Hours = (typeof HOURS)[number]

const hoursQuery = ({ math, title }: Hours, search: WebSearch) =>
  trends('hours', [views(math, title)], { ...search, compare: 'none' }, { trendsFilter: { display: 'CalendarHeatmap' } })

const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
const weekTable = ({ data }: WeekResult): TileTable => ({
  columns: ['Day', 'Hour', 'Count'],
  rows: data.map(({ row, column, value }): Value[] => [DAYS[row - 1] ?? row, column, value]),
})

type WeekAnswer = { calendar_heatmap_data?: WeekResult }[]

function ActiveHoursContent({ hours, onTable }: { hours: Hours; onTable: (table: TileTable | null) => void }) {
  const teamId = useTeamId()
  const { search } = useWebState()
  const run: QueryRun<WeekAnswer> = useQueryRun<WeekAnswer>(teamId, { query: hoursQuery(hours, search) })
  const week = run.data?.results[0]?.calendar_heatmap_data
  const table = useMemo(() => (week ? weekTable(week) : null), [week])
  useTold(table, onTable)
  return (
    <QueryView run={run}>
      {({ results }) => {
        const result = results[0]?.calendar_heatmap_data
        if (!result || result.data.length === 0) return <EmptyState title="No visits in this time" />
        return (
          <div className="p-4">
            <WeekHeatmap title={hours.title} result={result} />
          </div>
        )
      }}
    </QueryView>
  )
}

function ActiveHoursTile() {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const [table, setTable] = useState<TileTable | null>(null)
  const hours = HOURS.find(({ id }) => id === search.hours) ?? HOURS[0]
  useExported(hours.title, table)
  return (
    <WebTile
      title="Active hours"
      about="When people are on your site, by day and hour, in the time zone of the project."
      className="col-span-full 2xl:order-12"
      tabs={<TileTabs label="Active hours by" options={HOURS} value={hours.id} onChange={(id) => change({ hours: id })} />}
      buttons={
        <>
          <CopyTable title={hours.title} table={table} />
          <InsightLink href={newInsightLink(teamId, hoursQuery(hours, search), { name: hours.title })} />
        </>
      }
    >
      <WhenSeen>
        <ActiveHoursContent hours={hours} onTable={setTable} />
      </WhenSeen>
    </WebTile>
  )
}

export function OverviewPage() {
  const { search } = useWebState()
  return (
    <>
      <WebFilterBar />
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 2xl:grid-cols-3">
        <Summary />
        <ChartTile />
        {/* In one column of narrow windows the paths come before the sources. On wide ones the sources are beside the chart. */}
        <BreakdownTile place="pages" label="Paths" choices={PAGES} withGraph className="md:col-span-2 2xl:order-4" />
        <BreakdownTile place="sources" label="Sources" choices={SOURCES} splits={[2]} withGraph className="2xl:order-2" />
        <BreakdownTile place="devices" label="Devices" choices={DEVICES} withGraph className="2xl:order-3" />
        <BreakdownTile place="places" label="Geography" choices={PLACES} className="col-span-full 2xl:order-12" />
        <ErrorsTile className="col-span-full 2xl:order-12" />
        <RetentionTile />
        <ActiveHoursTile />
        <GoalsTile />
        <RecordingsTile className="md:col-span-2 2xl:order-12 2xl:col-span-1" />
        <SingleTile breakdown={FRUSTRATION} search={search} className="col-span-full 2xl:order-12" />
      </div>
    </>
  )
}
