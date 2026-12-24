import { CircleAlert, CircleCheck, type LucideIcon, TriangleAlert } from 'lucide-react'
import { useMemo } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { formatValue, TimeSeriesChart, type TrendResult, type ValueFormat } from '@/charts'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { newInsightLink } from '@/features/insights/links'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { chartInterval, common, hogql, trends } from './api'
import { PAGES } from './breakdowns'
import { seriesTable } from './breakdown-tile'
import { type TileTable, useExported } from './exports'
import { WebFilterBar } from './filter-bar'
import { IntervalPicker } from './interval-picker'
import { type Percentile, type Vital, VITALS, type WebSearch } from './search'
import { CopyTable, InsightLink, WebTile } from './tile'
import { isOn } from './toggle'
import { useWebState } from './use-search'

interface Metric {
  label: string
  good: number
  poor: number
  about: string
  /** What someone can do about it. */
  help: string
}

/** Limits are those of web.dev. Times are in milliseconds. */
export const METRICS: Record<Vital, Metric> = {
  INP: {
    label: 'Interaction to Next Paint',
    good: 200,
    poor: 500,
    about: 'Measures the time from a click, a touch or a key until the page shows what it did.',
    help: 'Long tasks in scripts are the usual cause. Split them up, and do what nobody waits for later.',
  },
  LCP: {
    label: 'Largest Contentful Paint',
    good: 2500,
    poor: 4000,
    about: 'Measures how long the main content of a page, such as its largest picture or text, takes to appear.',
    help: 'Large pictures, slow servers and files that block the page are the usual causes.',
  },
  FCP: {
    label: 'First Contentful Paint',
    good: 1800,
    poor: 3000,
    about: 'Measures how long it takes until the first text or picture appears.',
    help: 'Slow servers, and styles and fonts that block the page are the usual causes.',
  },
  CLS: {
    label: 'Cumulative Layout Shift',
    good: 0.1,
    poor: 0.25,
    about: 'Measures how much the content jumps around while the page loads. It has no unit.',
    help: 'Give pictures, ads and embedded parts their size, so that nothing moves when they arrive.',
  },
}

export const BANDS = {
  good: { label: 'Good', text: 'text-success', bar: 'bg-success', Icon: CircleCheck },
  needs_improvements: { label: 'Needs improvements', text: 'text-warning', bar: 'bg-warning', Icon: TriangleAlert },
  poor: { label: 'Poor', text: 'text-danger', bar: 'bg-danger', Icon: CircleAlert },
} as const satisfies Record<string, { label: string; text: string; bar: string; Icon: LucideIcon }>
export type Band = keyof typeof BANDS
const BAND_IDS = Object.keys(BANDS) as Band[]

export function bandOf(metric: Vital, value: number): Band {
  const { good, poor } = METRICS[metric]
  return value <= good ? 'good' : value <= poor ? 'needs_improvements' : 'poor'
}

const SHARE: Record<Percentile, number> = { p75: 0.75, p90: 0.9, p99: 0.99 }
const formatOf = (metric: Vital): ValueFormat => (metric === 'CLS' ? { kind: 'numeric', decimals: 2 } : { kind: 'duration_ms' })
const show = (metric: Vital, value: number | null) => formatValue(value, formatOf(metric))

/** The three bands side by side, each a third of the bar, with a mark at the value. */
function BandBar({ metric, value }: { metric: Vital; value: number }) {
  const { good, poor } = METRICS[metric]
  const band = bandOf(metric, value)
  // Within the last band it goes on as far as the first two together.
  const position =
    band === 'good' ? value / good / 3 : band === 'poor' ? 2 / 3 + Math.min(1, (value - poor) / poor) / 3 : 1 / 3 + (value - good) / (poor - good) / 3
  return (
    <span aria-hidden className="relative mt-1 flex h-2 w-full gap-0.5">
      {BAND_IDS.map((id) => (
        <span key={id} className={cx('flex-1 first:rounded-l-full last:rounded-r-full', BANDS[id].bar, id !== band && 'opacity-30')} />
      ))}
      <span className="absolute -top-0.5 h-3 w-1 -translate-x-1/2 rounded-full border border-surface bg-text" style={{ left: `${Math.min(99, Math.max(1, position * 100))}%` }} />
    </span>
  )
}

function MetricCard({ metric, value }: { metric: Vital; value: number | null }) {
  const { search, change } = useWebState()
  const isActive = metric === (search.metric ?? 'INP')
  const band = value === null ? null : BANDS[bandOf(metric, value)]
  return (
    <button
      type="button"
      aria-pressed={isActive}
      onClick={() => change({ metric })}
      className={cx('flex h-full w-full flex-col gap-1 rounded-md border bg-surface p-4 text-left hover:bg-sunken', isActive ? 'border-accent' : 'border-line')}
    >
      <span className="flex w-full items-baseline justify-between gap-2">
        <span className="font-medium">
          <span className="hidden sm:inline">{METRICS[metric].label} </span>
          <span className="text-muted">({metric})</span>
        </span>
      </span>
      <span className={cx('text-2xl font-semibold tabular-nums', band?.text)}>{show(metric, value)}</span>
      {value !== null && <BandBar metric={metric} value={value} />}
      {band && <span className="text-xs text-muted">{band.label}</span>}
    </button>
  )
}

function Explanation({ metric, value, percentile }: { metric: Vital; value: number | null; percentile: Percentile }) {
  const { label, about, help, good, poor } = METRICS[metric]
  const band = value === null ? null : bandOf(metric, value)
  const share = Math.round(SHARE[percentile] * 100)
  return (
    <section aria-label={label} className="flex w-full flex-col gap-3 rounded-md border border-line bg-surface p-4 sm:w-[30%]">
      <h2 className="text-lg font-semibold">{label}</h2>
      {value !== null && band && (
        <p>
          <strong className={BANDS[band].text}>{BANDS[band].label}: </strong>
          {share}% of measurements are {show(metric, value)} or less.{' '}
          {band === 'good' ? `This is within the limit of ${show(metric, good)}.` : `They should be ${show(metric, good)} or less, and more than ${show(metric, poor)} is poor.`}
        </p>
      )}
      <p className="text-muted">{about}</p>
      {band !== 'good' && <p className="text-muted">{help}</p>}
    </section>
  )
}

const chartQuery = (metric: Vital, percentile: Percentile, search: WebSearch) => {
  const series = {
    kind: 'EventsNode',
    event: '$web_vitals',
    custom_name: metric,
    math: percentile,
    math_property: `$web_vitals_${metric}_value`,
  }
  return trends('vitals chart', [series], { ...search, compare: 'none' })
}

function MetricChart({ metric, percentile }: { metric: Vital; percentile: Percentile }) {
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const query = chartQuery(metric, percentile, search)
  const run = useQueryRun<TrendResult[]>(team.id, { query })
  const { data } = run
  const table = useMemo(() => (data ? seriesTable(data.results) : null), [data])
  const { label, good, poor } = METRICS[metric]
  useExported(label, table)
  return (
    <section aria-label={`${label} over time`} className="flex min-w-0 flex-1 flex-col rounded-md border border-line bg-surface">
      <div className="flex justify-end px-4 pt-3">
        <IntervalPicker />
      </div>
      <QueryView run={run} minHeight="20rem">
        {({ results, last_refresh }) => {
          if (results.every((line) => line.data.every((value) => !value))) {
            return (
              <EmptyState title="No web vitals in this time">
                The web SDK sends them if “Web vitals” is on in the settings of the project, under Autocapture.
              </EmptyState>
            )
          }
          // Trends give 0 for a period without measurements. Only a shift can really be 0.
          const gaps = metric === 'CLS' ? results : results.map((line) => ({ ...line, data: line.data.map((value) => value || null) }))
          return (
            <div className="p-4">
              <TimeSeriesChart
                title={label}
                results={gaps}
                interval={chartInterval(search)}
                timezone={team.timezone}
                computedAt={last_refresh}
                format={formatOf(metric)}
                goalLines={[
                  { label: 'Good', value: good },
                  { label: 'Poor', value: poor, displayIfCrossed: true },
                ]}
                height={280}
              />
            </div>
          )
        }}
      </QueryView>
      <div className="flex justify-end gap-2 p-4 pt-0">
        <CopyTable title={label} table={table} />
        <InsightLink href={newInsightLink(team.id, query, { name: `${label} (${percentile})` })} />
      </div>
    </section>
  )
}

type PathItem = { path: string; value: number; count: number }
type PathResults = Record<Band, PathItem[]>[]

const pathTable = (results: PathResults): TileTable => ({
  columns: ['Path', 'Band', 'Value', 'Measurements'],
  rows: BAND_IDS.flatMap((band) => (results[0]?.[band] ?? []).map(({ path, value, count }) => [path, BANDS[band].label, value, count])),
})

const PATH = PAGES[0]!

function Paths({ metric, percentile }: { metric: Vital; percentile: Percentile }) {
  const teamId = useTeamId()
  const { search, drill } = useWebState()
  const { good, poor } = METRICS[metric]
  const { compareFilter: _, conversionGoal: __, ...rest } = common(search)
  const run = useQueryRun<PathResults>(teamId, {
    query: { ...rest, kind: 'WebVitalsPathBreakdownQuery', metric, percentile, thresholds: [good, poor] },
  })
  const { data } = run
  const table = useMemo(() => (data ? pathTable(data.results) : null), [data])
  useExported('Path breakdown', table)
  const limits: Record<Band, string> = {
    good: `≤ ${show(metric, good)}`,
    needs_improvements: `${show(metric, good)} – ${show(metric, poor)}`,
    poor: `> ${show(metric, poor)}`,
  }
  return (
    <WebTile
      title="Path breakdown"
      about="The slowest 20 paths of each band. A click on one filters the page by it."
      buttons={<CopyTable title="Path breakdown" table={table} />}
    >
      <QueryView run={run}>
        {({ results }) => (
          <div className="grid min-h-60 grid-cols-1 divide-y divide-line md:grid-cols-3 md:divide-x md:divide-y-0">
            {BAND_IDS.map((band) => {
              const items = results[0]?.[band] ?? []
              const { label, text, Icon } = BANDS[band]
              const largest = Math.max(...items.map(({ value }) => value))
              return (
                <section key={band} aria-label={label} className="p-4">
                  <h3 className="flex items-center justify-between gap-2 pb-4">
                    <span className={cx('flex items-center gap-1 font-semibold', text)}>
                      <Icon size={20} aria-hidden />
                      {label}
                    </span>
                    <span className="text-muted">{limits[band]}</span>
                  </h3>
                  {items.length === 0 && <p className="text-center text-muted">No scores in this band</p>}
                  <ul className="flex flex-col gap-1">
                    {items.map(({ path, value, count }) => {
                      const row = PATH.drill!(path, search.clean ?? true)
                      const isActive = row.filters.every((filter) => isOn(search.filters ?? [], filter))
                      return (
                        <li key={path} className="relative flex items-center justify-between gap-2 px-2 py-1">
                          <span aria-hidden className="absolute inset-y-0 left-0 rounded-sm bg-sunken" style={{ width: `${largest > 0 ? (value / largest) * 100 : 0}%` }} />
                          <button
                            type="button"
                            title={path}
                            aria-pressed={isActive}
                            onClick={() => drill(row)}
                            className={cx('relative min-w-0 flex-1 truncate text-left hover:underline', isActive && 'font-semibold')}
                          >
                            {path}
                          </button>
                          <span className="relative shrink-0 tabular-nums" title={`${formatNumber(count)} measurements`}>
                            {show(metric, value)}
                          </span>
                        </li>
                      )
                    })}
                  </ul>
                </section>
              )
            })}
          </div>
        )}
      </QueryView>
    </WebTile>
  )
}

export function VitalsPage() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const metric = search.metric ?? 'INP'
  const percentile = search.percentile ?? 'p90'
  const values = VITALS.map((name) => `quantile(${SHARE[percentile]})(toFloat(properties.$web_vitals_${name}_value))`)
  const totals = useQueryRun<(number | null)[][]>(teamId, {
    query: hogql('vitals', `SELECT ${values.join(', ')} FROM events WHERE event = '$web_vitals' AND {filters}`, search),
  })
  const valueOf = (name: Vital) => totals.data?.results[0]?.[VITALS.indexOf(name)] ?? null
  return (
    <>
      <WebFilterBar parts={['reload', 'percentile', 'presets', 'filters']} />
      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-1">
          <QueryView run={totals} minHeight="7.5rem" quiet>
            {() => (
              <ul aria-label="Web vitals" className="grid grid-cols-2 gap-2 xl:grid-cols-4">
                {VITALS.map((name) => (
                  <li key={name}>
                    <MetricCard metric={name} value={valueOf(name)} />
                  </li>
                ))}
              </ul>
            )}
          </QueryView>
          <p className="self-end text-xs text-muted">Over the whole time of the page.</p>
        </div>
        <div className="flex flex-col gap-2 sm:flex-row">
          <Explanation metric={metric} value={valueOf(metric)} percentile={percentile} />
          <MetricChart metric={metric} percentile={percentile} />
        </div>
        <Paths metric={metric} percentile={percentile} />
      </div>
    </>
  )
}
