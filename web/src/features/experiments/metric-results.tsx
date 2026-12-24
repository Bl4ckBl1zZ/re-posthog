import { type ReactNode, useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { QueryView } from '@/components/query-view'
import { type Column, DataTable } from '@/components/table'
import { breakdownIcons } from '@/features/insights/breakdown-icons'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { type ComparedVariant, type Experiment, type Metric, type MetricResult, resultSpec, type VariantResult } from './api'
import { History } from './history'
import { metricName } from './metric'
import { changeOf, formatChance, formatChange, formatMetric, formatP, intervalOf, valueOf, verdict, whyNot } from './results'

/** In place of numbers. */
export function OldMetricNote({ children }: { children?: ReactNode }) {
  return (
    <div className="p-4">
      <Banner tone="warning">This metric is from an older version of PostHog and cannot be calculated here. {children}</Banner>
    </div>
  )
}

/** The result of each variant, calculated when it is shown. */
export function MetricResults({ experiment, metric }: { experiment: Experiment; metric: Metric }) {
  const teamId = useTeamId()
  const [byDay, setByDay] = useState(false)
  const relative = isRelative(experiment)
  const run = useQueryRun<MetricResult>(teamId, resultSpec(experiment, metric))
  return (
    <>
      <QueryView run={run} minHeight="9rem">
        {({ results }) => (
          <>
            <ResultTable metric={metric} result={results} relative={relative} />
            <ResultParts metric={metric} result={results} relative={relative} />
          </>
        )}
      </QueryView>
      {metric.converted_from !== undefined && (
        <p className="border-t border-line px-4 py-3 text-muted">
          Converted from an older kind of metric. The numbers can differ from those PostHog showed before:{' '}
          {metric.metric_type === 'funnel'
            ? 'now they are a share of everybody who saw a variant, before of those who did the first step.'
            : 'now all events of a person count from the first time they saw a variant, before only events that carried the variant.'}
        </p>
      )}
      {metric.uuid !== undefined && (
        <div className="border-t border-line">
          <Button size="sm" variant="ghost" aria-expanded={byDay} onClick={() => setByDay(!byDay)}>
            {byDay ? 'Hide days' : 'Day by day'}
          </Button>
          {byDay && <History experiment={experiment} metric={metric} relative={relative} />}
        </div>
      )}
    </>
  )
}

/** The same for parts of the people. */
export function ResultParts({ metric, result, relative }: { metric: Metric; result: MetricResult; relative: boolean }) {
  const icons = breakdownIcons(metric.breakdownFilter)
  return (result.breakdown_results ?? []).map(({ breakdown_value: value, baseline, variants }) => {
    const part = value.map((name) => (name === NO_VALUE ? '(none)' : name)).join(', ')
    return (
      <section key={part} aria-label={part} className="border-t border-line pt-2">
        <p className="px-4 text-xs font-medium">
          {icons?.(value)}
          {part}
        </p>
        <ResultTable metric={metric} result={{ baseline, variant_results: variants }} relative={relative} part={part} />
      </section>
    )
  })
}

const NO_VALUE = '$$_posthog_breakdown_null_$$'

export function isRelative({ stats_config: config }: Experiment) {
  const own = (config.method === 'frequentist' ? config.frequentist : config.bayesian) as { difference_type?: string } | undefined
  return own?.difference_type !== 'ABSOLUTE'
}

type Row = VariantResult & Partial<ComparedVariant>

interface ResultTableProps {
  metric: Metric
  result: MetricResult
  relative: boolean
  /** Which people these are, if not all. */
  part?: string
}

function ResultTable({ metric, result, relative, part }: ResultTableProps) {
  const { baseline, variant_results: others } = result
  const isFrequentist = others[0]?.method === 'frequentist'
  // One scale for all variants of the metric, with zero in the middle.
  const reach = Math.max(...others.flatMap((other) => intervalOf(other)?.map(Math.abs) ?? []), 0)
  const compared = (row: Row) => (row.key === baseline.key ? undefined : (row as ComparedVariant))
  const columns: Column<Row>[] = [
    {
      id: 'variant',
      header: 'Variant',
      cell: (row) => (
        <span className="inline-flex flex-wrap items-center gap-2">
          <span className="font-mono text-xs">{row.key}</span>
          {row.key === baseline.key && <Badge>Baseline</Badge>}
          <Verdict metric={metric} row={compared(row)} />
        </span>
      ),
    },
    { id: 'people', header: 'People', align: 'right', belowOnPhone: true, cell: (row) => formatNumber(row.number_of_samples) },
    { id: 'value', header: 'Value', align: 'right', cell: (row) => formatMetric(metric, valueOf(metric, row)) },
    {
      id: 'change',
      header: 'Difference',
      width: '18rem',
      belowOnPhone: true,
      cell: (row) => {
        const other = compared(row)
        if (!other) return null
        const [change, interval] = [changeOf(other), intervalOf(other)]
        if (change === undefined || !interval) return <span className="text-muted">{whyNot(baseline, other)}</span>
        return (
          <span className="flex flex-col gap-1">
            <span className="tabular-nums">
              {formatChange(change, relative)}{' '}
              <span className="text-xs text-muted">
                {formatChange(interval[0], relative)} to {formatChange(interval[1], relative)}
              </span>
            </span>
            <IntervalBar interval={interval} reach={reach} verdict={verdict(metric, other)} />
          </span>
        )
      },
    },
    {
      id: 'certainty',
      header: isFrequentist ? 'p-value' : 'Chance to win',
      align: 'right',
      belowOnPhone: true,
      cell: (row) => {
        const other = compared(row)
        if (other?.p_value !== undefined) return formatP(other.p_value)
        if (other?.chance_to_win === undefined) return null
        return formatChance(metric.goal === 'decrease' ? 1 - other.chance_to_win : other.chance_to_win)
      },
    },
  ]
  return <DataTable label={`Results of ${metricName(metric)}${part === undefined ? '' : ` for ${part}`}`} columns={columns} rows={[baseline, ...others]} rowKey={(row) => row.key} />
}

function Verdict({ metric, row }: { metric: Metric; row: ComparedVariant | undefined }) {
  const found = row && verdict(metric, row)
  if (!found) return null
  return found === 'better' ? <Badge tone="success">Better</Badge> : <Badge tone="danger">Worse</Badge>
}

/** Where the difference most likely is. The numbers stand next to it. */
export function IntervalBar({ interval: [low, high], reach, verdict: found }: { interval: [number, number]; reach: number; verdict: ReturnType<typeof verdict> }) {
  const place = (value: number) => (reach === 0 ? 50 : 50 + (value / reach) * 50)
  return (
    <span aria-hidden className="relative block h-2 w-full rounded-sm bg-sunken">
      <span
        className={cx('absolute inset-y-0 min-w-0.5 rounded-sm', found === 'better' ? 'bg-success' : found === 'worse' ? 'bg-danger' : 'bg-accent')}
        style={{ left: `${place(low)}%`, width: `${place(high) - place(low)}%` }}
      />
      <span className="absolute -inset-y-0.5 left-1/2 w-px bg-muted" />
    </span>
  )
}
