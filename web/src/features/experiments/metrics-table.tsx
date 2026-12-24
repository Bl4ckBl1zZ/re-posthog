import { Link } from '@tanstack/react-router'
import { CirclePlay, GripVertical, Info, Target, TrendingDown, TrendingUp, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { explainQueryError, useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Skeleton } from '@/components/states'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { formatCompact } from '@/lib/format'

import { useAnswers } from './answers'
import {
  analysedVariants,
  type ComparedVariant,
  type Experiment,
  type Metric,
  type MetricResult,
  resultSpec,
  type VariantResult,
} from './api'
import { isOld, metricName } from './metric'
import { isShared, type Placed } from './metric-lists'
import { IntervalBar, isRelative, MetricResults, OldMetricNote, ResultParts } from './metric-results'
import { MetricTypeBadge } from './metric-type'
import { changeOf, formatChance, formatChange, formatMetric, formatP, intervalOf, valueOf, verdict, whyNot } from './results'

interface MetricsTableProps {
  experiment: Experiment
  label: string
  metrics: readonly Placed[]
  /** Buttons at the name of a metric. */
  controls: (placed: Placed, index: number) => ReactNode
  /** Takes away one of its breakdowns. */
  onRemoveBreakdown: (placed: Placed, index: number) => void
  /** Moves one to another place in the list. */
  onMove: (from: number, to: number) => void
}

const HEAD = 'px-3 py-2 text-left text-xs font-medium whitespace-nowrap text-muted'
const CELL = 'border-t border-line px-3 py-2 align-middle'

/** The metrics of a section, with a row for each variant. All of them share one scale for the bars. */
export function MetricsTable({ experiment, label, metrics, controls, onRemoveBreakdown, onMove }: MetricsTableProps) {
  const [dragged, setDragged] = useState<number | null>(null)
  const isFrequentist = experiment.stats_config.method === 'frequentist'
  const isLaunched = experiment.start_date !== null
  const specs = isLaunched ? metrics.flatMap(({ metric }) => (isOld(metric) ? [] : [resultSpec(experiment, metric)])) : []
  const { answers } = useAnswers<MetricResult>(specs)
  const ends = answers.flatMap((answer) => answer?.results.variant_results.flatMap((one) => intervalOf(one)?.map(Math.abs) ?? []) ?? [])
  const reach = Math.max(0, ...ends)
  const relative = isRelative(experiment)
  const level = isFrequentist ? (experiment.stats_config.frequentist?.alpha ?? 0.05) : 0.05
  return (
    // With a wide table, people scroll it sideways, also with the keyboard.
    // `relative` keeps the hidden names in it, which would make the page as wide as the table.
    <div role="region" aria-label={`${label}: results`} tabIndex={0} className="relative overflow-x-auto rounded-lg border border-line bg-surface">
      <table aria-label={label} className="w-full min-w-3xl table-fixed border-collapse">
        <colgroup>
          <col className="w-64" />
          <col className="w-32" />
          <col className="w-32" />
          <col className="w-24" />
          <col className="w-20" />
          <col className="w-22" />
          <col />
        </colgroup>
        <thead>
          <tr>
            <th scope="col" className={HEAD}>
              Metric
            </th>
            <th scope="col" className={HEAD}>
              Variant
            </th>
            <th scope="col" className={HEAD}>
              Value
            </th>
            <th scope="col" className={HEAD}>
              Delta
            </th>
            <th scope="col" className={HEAD}>
              <Tooltip
                content={
                  isFrequentist
                    ? `From 0 to 1. Lower values mean stronger evidence that the variant affected this metric. Below ${Number(level.toFixed(4))}, the result is statistically significant.`
                    : 'Chance to win: the probability that this variant beats the baseline, not the size of the lift.'
                }
              >
                <span tabIndex={0} className="inline-flex items-center gap-1 rounded-sm">
                  {isFrequentist ? 'p-value' : 'Win %'} <Info size={12} aria-hidden />
                </span>
              </Tooltip>
            </th>
            <th scope="col" className={HEAD}>
              <span className="sr-only">Details</span>
            </th>
            <th scope="col" className={HEAD}>
              {reach > 0 ? (
                <span aria-label="Interval" className="flex justify-between font-normal tabular-nums">
                  <span>{formatChange(-reach, relative)}</span>
                  <span>0{relative && '%'}</span>
                  <span>{formatChange(reach, relative)}</span>
                </span>
              ) : (
                'Interval'
              )}
            </th>
          </tr>
        </thead>
        {metrics.map((placed, index) => (
          <Rows
            key={placed.key}
            experiment={experiment}
            placed={placed}
            order={index + 1}
            reach={reach}
            relative={relative}
            isDragged={dragged === index}
            onDrag={metrics.length > 1 ? (isOn) => setDragged(isOn ? index : null) : undefined}
            onDrop={() => {
              if (dragged !== null && dragged !== index) onMove(dragged, index)
              setDragged(null)
            }}
            canDrop={dragged !== null}
            controls={controls(placed, index)}
            onRemoveBreakdown={(at) => onRemoveBreakdown(placed, at)}
          />
        ))}
      </table>
    </div>
  )
}

interface RowsProps {
  experiment: Experiment
  placed: Placed
  /** From 1 on. */
  order: number
  reach: number
  relative: boolean
  isDragged: boolean
  onDrag: ((isOn: boolean) => void) | undefined
  onDrop: () => void
  canDrop: boolean
  controls: ReactNode
  onRemoveBreakdown: (index: number) => void
}

function Rows({ experiment, placed, order, reach, relative, isDragged, onDrag, onDrop, canDrop, controls, onRemoveBreakdown }: RowsProps) {
  const teamId = useTeamId()
  const { metric } = placed
  const name = metricName(metric)
  const [showsParts, setShowsParts] = useState(false)
  const [details, setDetails] = useState(false)
  const old = isOld(metric)
  const isLaunched = experiment.start_date !== null
  const run = useQueryRun<MetricResult>(teamId, old || !isLaunched ? null : resultSpec(experiment, metric))
  const result = run.data?.results
  const breakdowns = old ? [] : (metric.breakdownFilter?.breakdowns ?? [])
  const variants = analysedVariants(experiment)
  const height = result ? result.variant_results.length + 1 : old || !isLaunched || run.error ? 1 : Math.max(1, variants.length)
  const threshold = !old && metric.metric_type === 'mean' ? metric.threshold : undefined

  const head = (
    <th scope="rowgroup" rowSpan={height} className={cx(CELL, 'group/metric text-left align-top font-normal')}>
      <div className="flex items-start gap-1.5">
        {onDrag && (
          // The menu has the same for the keyboard.
          <span
            aria-hidden
            draggable
            title="Drag to reorder"
            onDragStart={(event) => {
              event.dataTransfer.effectAllowed = 'move'
              event.dataTransfer.setData('text/plain', name)
              onDrag(true)
            }}
            onDragEnd={() => onDrag(false)}
            className="mt-0.5 cursor-grab text-muted"
          >
            <GripVertical size={14} />
          </span>
        )}
        <span className="text-muted tabular-nums">{order}.</span>
        <span className="min-w-0 flex-1 font-medium wrap-anywhere">{name}</span>
        <span className="flex shrink-0">{controls}</span>
      </div>
      <span className="mt-1.5 flex flex-wrap gap-1 pl-5">
        <MetricTypeBadge metric={metric} />
        {threshold !== undefined && (
          <Tooltip content={`Reports the percentage of users whose value reaches or exceeds ${threshold}.`}>
            <span tabIndex={0} className="inline-flex h-5 items-center gap-1 rounded-sm bg-sunken px-1.5 text-xs font-medium text-muted">
              <Target size={12} aria-hidden />≥ {threshold}
            </span>
          </Tooltip>
        )}
        {metric.goal === 'decrease' && <Badge tone="info">Goal: Decrease</Badge>}
        {isShared(placed) && <Badge>Shared</Badge>}
        {run.isRunning && result && <Badge tone="info">Recalculating</Badge>}
      </span>
    </th>
  )
  const whole = (content: ReactNode) => (
    <tr>
      {head}
      <td colSpan={6} className={CELL}>
        {content}
      </td>
    </tr>
  )
  let rows: ReactNode
  if (old) {
    rows = whole(
      <OldMetricNote>{isShared(placed) ? 'Replace it in the list of shared metrics.' : 'Replace it with a new one, which starts with the same events.'}</OldMetricNote>,
    )
  } else if (!isLaunched) {
    rows = whole(<p className="text-center text-muted">Results are here once the experiment runs.</p>)
  } else if (!result && run.error) {
    const problem = explainQueryError(run.error)
    rows = whole(
      <div role="alert" className="flex flex-col items-center gap-2 text-center">
        <p className="font-medium">{problem.title}</p>
        <p className="text-muted">{problem.detail}</p>
        {problem.canRetry && (
          <Button size="sm" onClick={run.refresh}>
            Try again
          </Button>
        )}
      </div>,
    )
  } else if (!result) {
    rows = (variants.length > 0 ? variants.map(({ key }) => key) : ['control']).map((key, index) => (
      <tr key={key}>
        {index === 0 && head}
        <td className={CELL}>
          <span className="font-mono text-xs">{key}</span>
        </td>
        <td colSpan={5} className={CELL}>
          {run.isCancelled ? (
            index === 0 && (
              <Button size="sm" onClick={run.refresh}>
                Run again
              </Button>
            )
          ) : (
            <Skeleton />
          )}
        </td>
      </tr>
    ))
  } else {
    const { baseline, variant_results: others } = result
    const row = (one: VariantResult, compared: ComparedVariant | undefined, isFirst: boolean) => (
      // The head stays the same element when the numbers arrive, or an open menu in it would close.
      <tr key={one.key} className={cx('group/row', run.isOutdated && 'opacity-60')}>
        {isFirst && head}
        <VariantCells
          experiment={experiment}
          metric={metric}
          baseline={baseline}
          row={one}
          compared={compared}
          reach={reach}
          relative={relative}
          details={
            isFirst && (
              <td rowSpan={height} className={cx(CELL, 'align-top')}>
                <Button size="sm" aria-label={`Details of ${name}`} onClick={() => setDetails(true)}>
                  Details
                </Button>
              </td>
            )
          }
        />
      </tr>
    )
    rows = [row(baseline, undefined, true), ...others.map((one) => row(one, one, false))]
  }
  return (
    <tbody
      aria-label={name}
      aria-busy={run.isRunning}
      className={cx(isDragged && 'opacity-50')}
      onDragOver={(event) => canDrop && event.preventDefault()}
      onDrop={(event) => {
        event.preventDefault()
        onDrop()
      }}
    >
      {rows}
      {!old && result && run.error && (
        <tr>
          <td colSpan={7} className={CELL}>
            <Banner tone="warning">Could not refresh: {explainQueryError(run.error).detail}</Banner>
          </td>
        </tr>
      )}
      {!old && breakdowns.length > 0 && (
        <tr>
          <td colSpan={7} className={cx(CELL, 'bg-sunken/50')}>
            <div className="flex flex-wrap items-center gap-2">
              {result?.breakdown_results && (
                <Button size="sm" variant="ghost" aria-expanded={showsParts} onClick={() => setShowsParts(!showsParts)}>
                  {showsParts ? 'Hide breakdowns' : 'Show breakdowns'}
                </Button>
              )}
              <span className="text-muted">Broken down by</span>
              {breakdowns.map(({ property }, index) => (
                <span key={`${property} ${index}`} className="inline-flex items-center gap-0.5 rounded-sm bg-sunken pl-1.5 font-mono text-xs">
                  {property}
                  <IconButton size="sm" label={`Remove the breakdown by ${property}`} icon={<X size={12} aria-hidden />} onClick={() => onRemoveBreakdown(index)} />
                </span>
              ))}
            </div>
            {showsParts && result && (
              <div className="mt-2 rounded-md border border-line bg-surface">
                <ResultParts metric={metric} result={result} relative={relative} />
              </div>
            )}
          </td>
        </tr>
      )}
      {!old && details && (
        <DetailsDialog experiment={experiment} metric={metric} name={name} onClose={() => setDetails(false)} />
      )}
    </tbody>
  )
}

function DetailsDialog({ experiment, metric, name, onClose }: { experiment: Experiment; metric: Metric; name: string; onClose: () => void }) {
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title={`Results for ${name}`}>
      <div className="rounded-lg border border-line">
        <MetricResults experiment={experiment} metric={metric} />
      </div>
    </Dialog>
  )
}

interface VariantCellsProps {
  experiment: Experiment
  metric: Metric
  baseline: VariantResult
  row: VariantResult
  /** `undefined` for the baseline itself. */
  compared: ComparedVariant | undefined
  reach: number
  relative: boolean
  details: ReactNode
}

/** What a value is made of: money of so many people, orders of so many carts. */
function partsOf(metric: Metric, { sum, number_of_samples: people, denominator_sum: below }: VariantResult): string | null {
  if (metric.metric_type === 'quantile') return `${formatCompact(below ?? 0)} events`
  const under = metric.metric_type === 'ratio' || metric.metric_type === 'retention' ? (below ?? 0) : people
  return `${formatCompact(sum)} / ${formatCompact(under)}`
}

function VariantCells({ experiment, metric, baseline, row, compared, reach, relative, details }: VariantCellsProps) {
  const teamId = useTeamId()
  const [change, interval] = compared ? [changeOf(compared), intervalOf(compared)] : []
  const found = compared ? verdict(metric, compared) : null
  const colour = found === 'better' ? 'text-success' : found === 'worse' ? 'text-danger' : undefined
  const chance = compared?.chance_to_win
  const certainty =
    compared?.p_value !== undefined ? formatP(compared.p_value) : chance === undefined ? null : formatChance(metric.goal === 'decrease' ? 1 - chance : chance)
  const reason = compared && (change === undefined || !interval) ? whyNot(baseline, compared) : null
  return (
    <>
      <th scope="row" className={cx(CELL, 'text-left font-normal')}>
        <span className="flex items-center gap-1">
          <span className="font-mono text-xs wrap-anywhere">{row.key}</span>
          <Tooltip content={`View recordings of ${row.key}`}>
            <Link
              to="/project/$teamId/experiments/$experimentId"
              params={{ teamId, experimentId: String(experiment.id) }}
              search={{ tab: 'recordings', variant: row.key }}
              aria-label={`View recordings of ${row.key}`}
              className="rounded-sm text-muted opacity-0 group-hover/row:opacity-100 hover:text-text focus-visible:opacity-100 pointer-coarse:opacity-100"
            >
              <CirclePlay size={14} aria-hidden />
            </Link>
          </Tooltip>
        </span>
      </th>
      <td className={CELL}>
        <span className="flex flex-col tabular-nums">
          <span className="font-medium">{formatMetric(metric, valueOf(metric, row))}</span>
          <span className="text-xs text-muted">{partsOf(metric, row)}</span>
        </span>
      </td>
      {reason !== null ? (
        <td colSpan={2} className={cx(CELL, 'text-xs text-muted')}>
          {reason}
        </td>
      ) : (
        <>
          <td className={cx(CELL, 'tabular-nums', colour)}>
            {change === undefined ? (
              <span className="text-muted">{compared ? '—' : 'Baseline'}</span>
            ) : (
              <span className="inline-flex items-center gap-1 font-medium">
                {formatChange(change, relative)}
                {found !== null &&
                  (change > 0 ? <TrendingUp size={14} aria-label={found === 'better' ? 'Better' : 'Worse'} /> : <TrendingDown size={14} aria-label={found === 'better' ? 'Better' : 'Worse'} />)}
              </span>
            )}
          </td>
          <td className={cx(CELL, 'tabular-nums', found === 'better' ? 'bg-success-soft' : found === 'worse' ? 'bg-danger-soft' : undefined)}>
            {certainty ?? <span className="text-muted">—</span>}
          </td>
        </>
      )}
      {details}
      <td className={CELL}>
        {interval ? (
          <Tooltip
            content={`${compared?.credible_interval ? 'Credible interval' : 'Confidence interval'}: ${formatChange(interval[0], relative)} to ${formatChange(interval[1], relative)}`}
          >
            <span tabIndex={0} className="block rounded-sm">
              <span className="sr-only">
                {formatChange(interval[0], relative)} to {formatChange(interval[1], relative)}
              </span>
              <IntervalBar interval={interval} reach={reach} verdict={found} />
            </span>
          </Tooltip>
        ) : (
          !compared && reach > 0 && (
            <span aria-hidden className="relative block h-2">
              <span className="absolute -inset-y-3 left-1/2 w-px bg-muted" />
            </span>
          )
        )}
      </td>
    </>
  )
}
