import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import {
  formatDuration,
  formatShare,
  HeatTable,
  type RetentionResult,
  RetentionTable,
  TimeSeriesChart,
  type TrendResult,
} from '@/charts'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { common, hogql, intervalOf, type OverviewItem, type Pair, trends } from './api'
import { BreakdownPanel } from './breakdown-panel'
import { DEVICES, PAGES, PLACES, SOURCES } from './breakdowns'
import { Change } from './change'
import { FilterBar } from './filter-bar'
import { rangeOf } from './search'
import { useWebState } from './use-search'

const IS_PAGE = "event IN ('$pageview', '$screen')"

/** The numbers that the chart can show, and how trends count them. */
const CHARTS = { visitors: 'dau', views: 'total', sessions: 'unique_session' } as const
type Chart = keyof typeof CHARTS
const isChart = (key: string): key is Chart => key in CHARTS

const LABELS: Record<string, string> = {
  visitors: 'Visitors',
  views: 'Page views',
  sessions: 'Sessions',
  'session duration': 'Session duration',
  'bounce rate': 'Bounce rate',
  'total conversions': 'Conversions',
  'unique conversions': 'Converted visitors',
  'conversion rate': 'Conversion rate',
}

function showItem({ kind, value }: Pick<OverviewItem, 'kind' | 'value'>): string {
  if (value === null) return '–'
  if (kind === 'duration_s') return formatDuration(value)
  return kind === 'percentage' ? formatShare(value / 100) : formatNumber(value)
}

function Numbers({ items, chart, onChart }: { items: OverviewItem[]; chart: Chart; onChart: (chart: Chart) => void }) {
  return (
    <ul className={cx('grid grid-cols-2 gap-px overflow-hidden bg-line', items.length === 4 ? 'lg:grid-cols-4' : 'lg:grid-cols-5')}>
      {items.map((item) => {
        const { key, value, previous, isIncreaseBad } = item
        const content = (
          <>
            <span className="text-muted">{LABELS[key] ?? key}</span>
            <span className="flex flex-wrap items-baseline gap-x-2">
              <span className="text-xl font-semibold tabular-nums">{showItem(item)}</span>
              <Change now={value} before={previous} moreIsBad={isIncreaseBad ?? false} />
            </span>
            {previous !== null && <span className="text-xs text-muted">before: {showItem({ ...item, value: previous })}</span>}
          </>
        )
        const box = 'flex h-full w-full flex-col gap-0.5 px-4 py-3 text-left'
        return (
          <li key={key} className="bg-surface last:odd:col-span-2 lg:last:odd:col-span-1">
            {isChart(key) ? (
              <button
                type="button"
                aria-pressed={key === chart}
                onClick={() => onChart(key)}
                className={cx(box, 'border-b-2 outline-offset-[-2px] hover:bg-sunken', key === chart ? 'border-accent' : 'border-transparent')}
              >
                {content}
              </button>
            ) : (
              <div className={box}>{content}</div>
            )}
          </li>
        )
      })}
    </ul>
  )
}

function VisitsChart({ chart }: { chart: Chart }) {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const title = LABELS[chart]!
  // Apps send screens and sites send pages.
  const nodes = ['$pageview', '$screen'].map((event) => ({ kind: 'EventsNode', event, name: event }))
  const series = [{ kind: 'GroupNode', operator: 'OR', nodes, custom_name: title, math: CHARTS[chart] }]
  const run = useQueryRun<TrendResult[]>(teamId, { query: trends('chart', series, search) })
  return (
    <QueryView run={run} minHeight="23rem">
      {({ results, last_refresh }) => (
        <div className="p-4">
          <TimeSeriesChart
            title={`${title} over time`}
            results={results}
            interval={intervalOf(rangeOf(search))}
            timezone={team.timezone}
            computedAt={last_refresh}
            height={280}
          />
        </div>
      )}
    </QueryView>
  )
}

function Summary() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const [chart, setChart] = useState<Chart>('visitors')
  const run = useQueryRun<OverviewItem[]>(teamId, { query: { ...common(search), kind: 'WebOverviewQuery' } })
  return (
    <section aria-label="Summary" className="min-w-0 overflow-hidden rounded-lg border border-line bg-surface">
      <QueryView run={run} minHeight="8rem">
        {({ results }) => <Numbers items={results} chart={chart} onChart={setChart} />}
      </QueryView>
      <div className="border-t border-line">
        <VisitsChart chart={chart} />
      </div>
    </section>
  )
}

type GoalRow = [name: string, people: Pair, total: Pair, rate: Pair]
const GOAL_ORDER: Record<string, string> = { people: 'ConvertingUsers', total: 'TotalConversions', rate: 'ConversionRate' }

function Goals() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const [sort, setSort] = useState<Sort>({ column: 'people', descending: true })
  const { conversionGoal: _, ...rest } = common(search)
  const orderBy = [GOAL_ORDER[sort.column], sort.descending ? 'DESC' : 'ASC']
  const run = useQueryRun<GoalRow[]>(teamId, { query: { ...rest, kind: 'WebGoalsQuery', orderBy } })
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
    <Panel title="Goals" description="How many visitors did each action. The five changed last are shown." flush>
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
    </Panel>
  )
}

const WEEKS = 8
/** Earlier visits in this time mean that someone is not new. */
const LOOK_BACK = '-26w'

function Retention() {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const sql = `SELECT first, dateDiff('week', first, seen) AS week, count() AS people
FROM (
    SELECT person_id, toStartOfWeek(min(timestamp)) AS first, arrayJoin(groupUniqArray(toStartOfWeek(timestamp))) AS seen
    FROM events
    WHERE ${IS_PAGE} AND {filters}
    GROUP BY person_id
)
WHERE first >= toStartOfWeek(now()) - INTERVAL ${WEEKS - 1} WEEK
GROUP BY first, week
ORDER BY first, week`
  const query = hogql('retention', sql, search, { date_from: LOOK_BACK, date_to: null })
  const run = useQueryRun<[string, number, number][]>(teamId, { query })
  return (
    <Panel
      title="Retention"
      description="Of the people who came for the first time in a week, how many came back in the weeks after. First means not seen in the half year before."
      flush
    >
      <QueryView run={run}>
        {({ results, last_refresh }) => {
          const firsts = [...new Set(results.map(([first]) => first))]
          const newest = Math.max(...results.map(([first]) => Date.parse(first)))
          const cohorts = firsts.map((date): RetentionResult => {
            const weeks = Math.round((newest - Date.parse(date)) / (7 * 86_400_000))
            const own = new Map(results.filter(([first]) => first === date).map(([, week, people]) => [week, people]))
            const values = Array.from({ length: weeks + 1 }, (_, week) => ({ count: own.get(week) ?? 0, label: `Week ${week}` }))
            return { date, label: date.slice(0, 10), values }
          })
          if (cohorts.length === 0) return <EmptyState title="Nobody new in these weeks" />
          return (
            <div className="p-4">
              <RetentionTable
                title="Retention by week"
                results={cohorts}
                interval="week"
                timezone={team.timezone}
                computedAt={last_refresh}
              />
            </div>
          )
        }}
      </QueryView>
    </Panel>
  )
}

const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']
const HOURS = Array.from({ length: 24 }, (_, hour) => hour)

function ActiveHours() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const sql = `SELECT toDayOfWeek(timestamp) AS day, toHour(timestamp) AS hour, uniq(person_id) AS people
FROM events
WHERE ${IS_PAGE} AND {filters}
GROUP BY day, hour`
  const run = useQueryRun<[number, number, number][]>(teamId, { query: hogql('hours', sql, search) })
  return (
    <Panel title="Active hours" description="Visitors by day and hour, in the time zone of the project." flush>
      <QueryView run={run}>
        {({ results }) => {
          if (results.length === 0) return <EmptyState title="No visits in this time" />
          const people = new Map(results.map(([day, hour, count]) => [day * 24 + hour, count]))
          return (
            <div className="p-4">
              <HeatTable
                title="Visitors by day and hour"
                name="Day"
                columns={HOURS.map((hour) => ({ label: String(hour).padStart(2, '0') }))}
                rows={DAYS.map((label, index) => ({
                  label,
                  values: HOURS.map((hour) => people.get((index + 1) * 24 + hour) ?? 0),
                }))}
                sortable={false}
              />
            </div>
          )
        }}
      </QueryView>
    </Panel>
  )
}

export function OverviewPage() {
  const { search, change } = useWebState()
  return (
    <>
      <FilterBar />
      <div className="flex flex-col gap-4">
        <Summary />
        <div className="grid gap-4 2xl:grid-cols-2">
          <BreakdownPanel title="Paths" choices={PAGES} open={search.pages} onOpen={(pages) => change({ pages })} />
          <BreakdownPanel title="Sources" choices={SOURCES} open={search.sources} onOpen={(sources) => change({ sources })} />
          <BreakdownPanel title="Devices" choices={DEVICES} open={search.devices} onOpen={(devices) => change({ devices })} />
          <BreakdownPanel title="Geography" choices={PLACES} open={search.places} onOpen={(places) => change({ places })} />
        </div>
        <Goals />
        <Retention />
        <ActiveHours />
      </div>
    </>
  )
}
