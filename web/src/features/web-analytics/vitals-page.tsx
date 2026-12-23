import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { formatValue, TimeSeriesChart, type TrendResult, type ValueFormat } from '@/charts'
import { Badge } from '@/components/badge'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { common, hogql, intervalOf, trends } from './api'
import { FilterBar } from './filter-bar'
import { rangeOf } from './search'
import { useWebState } from './use-search'

/** Limits are those of web.dev. Times are in milliseconds. */
const METRICS = {
  INP: { label: 'Interaction to Next Paint', good: 200, poor: 500, about: 'How fast the page reacts to clicks and keys.' },
  LCP: { label: 'Largest Contentful Paint', good: 2500, poor: 4000, about: 'When the largest part of the page is there.' },
  CLS: { label: 'Cumulative Layout Shift', good: 0.1, poor: 0.25, about: 'How much the page jumps while it loads.' },
  FCP: { label: 'First Contentful Paint', good: 1800, poor: 3000, about: 'When the first text or image is there.' },
} as const
type Metric = keyof typeof METRICS
const NAMES = Object.keys(METRICS) as Metric[]

const PERCENTILES = [
  { value: 'p75', label: 'p75: three of four are faster' },
  { value: 'p90', label: 'p90' },
  { value: 'p99', label: 'p99' },
] as const
type Percentile = (typeof PERCENTILES)[number]['value']
const SHARE: Record<Percentile, number> = { p75: 0.75, p90: 0.9, p99: 0.99 }

const BANDS = {
  good: { label: 'Good', tone: 'success' },
  needs_improvements: { label: 'Needs improvement', tone: 'warning' },
  poor: { label: 'Poor', tone: 'danger' },
} as const
type Band = keyof typeof BANDS

function bandOf(metric: Metric, value: number): Band {
  const { good, poor } = METRICS[metric]
  return value <= good ? 'good' : value <= poor ? 'needs_improvements' : 'poor'
}

const formatOf = (metric: Metric): ValueFormat =>
  metric === 'CLS' ? { kind: 'numeric', decimals: 2 } : { kind: 'duration_ms' }

type PathItem = { path: string; value: number; count: number }

export function VitalsPage() {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const [metric, setMetric] = useState<Metric>('INP')
  const [percentile, setPercentile] = useState<Percentile>('p75')
  const interval = intervalOf(rangeOf(search))
  const values = NAMES.map((name) => `quantile(${SHARE[percentile]})(toFloat(properties.$web_vitals_${name}_value))`)
  const from = "FROM events WHERE event = '$web_vitals' AND {filters}"
  const totals = useQueryRun<(number | null)[][]>(teamId, {
    query: hogql('vitals', `SELECT ${values.join(', ')} ${from}`, search),
  })
  const series = {
    kind: 'EventsNode',
    event: '$web_vitals',
    custom_name: metric,
    math: percentile,
    math_property: `$web_vitals_${metric}_value`,
  }
  const chart = useQueryRun<TrendResult[]>(teamId, { query: trends('vitals chart', [series], { ...search, compare: 'none' }) })
  const { good, poor, label, about } = METRICS[metric]
  const { compareFilter: _, conversionGoal: __, ...rest } = common(search)
  const paths = useQueryRun<Record<Band, PathItem[]>[]>(teamId, {
    query: { ...rest, kind: 'WebVitalsPathBreakdownQuery', metric, percentile, thresholds: [good, poor] },
  })
  const format = formatOf(metric)
  return (
    <>
      <FilterBar parts={[]}>
        <Select aria-label="Percentile" inline options={PERCENTILES} value={percentile} onChange={setPercentile} />
      </FilterBar>
      <div className="flex flex-col gap-4">
        <section aria-label="Web vitals" className="overflow-hidden rounded-lg border border-line bg-surface">
          <QueryView run={totals} minHeight="8rem">
            {({ results }) => (
              <ul className="grid grid-cols-2 gap-px bg-line lg:grid-cols-4">
                {NAMES.map((name, index) => {
                  const value = results[0]?.[index] ?? null
                  const band = value === null ? null : BANDS[bandOf(name, value)]
                  return (
                    <li key={name} className="bg-surface">
                      <button
                        type="button"
                        aria-pressed={name === metric}
                        onClick={() => setMetric(name)}
                        className={cx(
                          'flex h-full w-full flex-col items-start gap-1 border-b-2 px-4 py-3 text-left outline-offset-[-2px] hover:bg-sunken',
                          name === metric ? 'border-accent' : 'border-transparent',
                        )}
                      >
                        <span className="text-muted">{METRICS[name].label}</span>
                        <span className="text-xl font-semibold tabular-nums">{formatValue(value, formatOf(name))}</span>
                        {band && <Badge tone={band.tone}>{band.label}</Badge>}
                      </button>
                    </li>
                  )
                })}
              </ul>
            )}
          </QueryView>
        </section>
        <Panel title={label} description={about} flush>
          <QueryView run={chart} minHeight="20rem">
            {({ results, last_refresh }) => {
              if (results.every(({ data }) => data.every((value) => !value))) {
                return <EmptyState title="No web vitals in this time">The web SDK sends them if “Web vitals” is on in the settings of the project, under Autocapture.</EmptyState>
              }
              // Trends give 0 for a period without measurements. Only a shift can really be 0.
              const gaps = metric === 'CLS' ? results : results.map((line) => ({ ...line, data: line.data.map((value) => value || null) }))
              return (
                <div className="p-4">
                  <TimeSeriesChart
                    title={label}
                    results={gaps}
                    interval={interval}
                    timezone={team.timezone}
                    computedAt={last_refresh}
                    format={format}
                    goalLines={[
                      { label: 'Good', value: good },
                      { label: 'Poor', value: poor, displayIfCrossed: true },
                    ]}
                    height={260}
                  />
                </div>
              )
            }}
          </QueryView>
        </Panel>
        <Panel title="By path" description="The slowest 20 of each kind." flush>
          <QueryView run={paths}>
            {({ results }) => (
              <div className="grid gap-px bg-line md:grid-cols-3">
                {(Object.keys(BANDS) as Band[]).map((band) => {
                  const items = results[0]?.[band] ?? []
                  return (
                    <div key={band} className="bg-surface p-4">
                      <h3 className="pb-2">
                        <Badge tone={BANDS[band].tone}>{BANDS[band].label}</Badge>
                      </h3>
                      {items.length === 0 && <p className="text-muted">No paths</p>}
                      <ul className="flex flex-col gap-1.5">
                        {items.map(({ path, value, count }) => (
                          <li key={path} className="flex items-baseline justify-between gap-3">
                            <span className="min-w-0 wrap-anywhere">{path}</span>
                            <span className="shrink-0 text-right tabular-nums">
                              {formatValue(value, format)} <span className="text-xs text-muted">of {formatNumber(count)}</span>
                            </span>
                          </li>
                        ))}
                      </ul>
                    </div>
                  )
                })}
              </div>
            )}
          </QueryView>
        </Panel>
      </div>
    </>
  )
}
