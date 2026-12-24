import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Field, Input } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { AskDialog } from '@/features/flags/ask-dialog'
import { formatNumber, plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { analysedVariants, estimate, type Experiment, type Exposures, exposureSpec, keys, type Metric, type MetricResult, type Plan, type PlanConfig, resultSpec } from './api'
import { useChange } from './experiment-actions'
import { isOld, metricName } from './metric'
import { placedMetrics } from './metric-lists'
import { useExperimentDefaults } from './project-defaults'
import { isShare } from './results'

type Kind = Plan['metric_type']

/** What the server calls a metric when it plans, or null if it cannot. */
export function sizingOf(metric: Metric): Kind | null {
  if (metric.metric_type === 'quantile') return null
  if (metric.metric_type !== 'mean') return metric.metric_type
  if (isShare(metric)) return 'funnel'
  return (metric.source.math ?? 'total') === 'total' ? 'mean_count' : 'mean_sum_or_avg'
}

/** What people can guess. The others need a variance too, which only results have. */
type Guessed = Exclude<Kind, 'ratio' | 'retention'>
const KINDS: Record<Guessed, { label: string; baseline: string; about: string }> = {
  funnel: { label: 'Funnel', baseline: 'Baseline conversion rate, in percent', about: 'The share of people who convert today, without the change.' },
  mean_count: { label: 'Count', baseline: 'Baseline count per user', about: 'How often each person does it on average today.' },
  mean_sum_or_avg: { label: 'Sum or average', baseline: 'Baseline value per user', about: 'The value of each person on average today, such as revenue.' },
}
const isPercent = (kind: Kind) => kind === 'funnel' || kind === 'retention'

const toGuessed = (kind: Kind | null | undefined): Guessed => (kind === 'mean_count' || kind === 'mean_sum_or_avg' ? kind : 'funnel')

const toText = (value: number | null | undefined) => (value === null || value === undefined ? '' : String(Number(value.toFixed(4))))

/** How many people and days are needed. From a guess, or from what was measured since the launch. */
export function RunningTimeDialog({ experiment, onClose }: { experiment: Experiment; onClose: () => void }) {
  const { team } = useCurrentProject()
  const { defaults, isPending: defaultsPending } = useExperimentDefaults(team.id)
  const isLaunched = experiment.start_date !== null
  const saved = experiment.running_time_calculation
  const config = saved.exposure_estimate_config ?? {}
  // Only the metrics that the server can plan with.
  const metric = placedMetrics(experiment, 'primary').flatMap(({ metric: one }) => (isOld(one) || sizingOf(one) === null ? [] : [one]))[0]
  const ownKind = metric ? sizingOf(metric) : null
  const [mode, setMode] = useState<NonNullable<PlanConfig['mode']>>(isLaunched && metric ? (config.mode ?? 'automatic') : 'manual')
  const [kind, setKind] = useState(toGuessed(config.metric_type ?? ownKind))
  const [baseline, setBaseline] = useState(
    config.baseline_value === undefined || config.metric_type !== kind ? '' : toText(config.baseline_value * (isPercent(kind) ? 100 : 1)),
  )
  const [rate, setRate] = useState(toText(config.exposure_rate_per_day))
  const [effect, setEffect] = useState<string | null>(toText(saved.minimum_detectable_effect) || null)
  const change = useChange(experiment)

  const isAutomatic = mode === 'automatic'
  const seen = useQueryRun<Exposures>(team.id, isAutomatic ? exposureSpec(experiment.id, experiment.version) : null)
  const result = useQueryRun<MetricResult>(team.id, isAutomatic && metric ? resultSpec(experiment, metric) : null)
  const people = Object.values(seen.data?.results.total_exposures ?? {}).reduce((sum, count) => sum + count, 0)
  const measured = people / Math.max(1, seen.data?.results.timeseries[0]?.days.length ?? 1)

  const usedEffect = effect ?? String(defaults.effect)
  const usedKind = isAutomatic ? ownKind : kind
  const plan = ((): Plan | null => {
    const minimum = Number(usedEffect)
    if (usedKind === null || !(minimum > 0)) return null
    const shared = { metric_type: usedKind, minimum_detectable_effect: minimum, number_of_variants: Math.max(2, analysedVariants(experiment).length) }
    if (isAutomatic) {
      if (!result.data || !seen.data) return null
      return { ...shared, baseline_stats: result.data.results.baseline, ...(measured > 0 && { exposure_rate_per_day: measured }) }
    }
    const value = Number(baseline) / (isPercent(usedKind) ? 100 : 1)
    if (!(value > 0)) return null
    return { ...shared, baseline_value: value, ...(Number(rate) > 0 && { exposure_rate_per_day: Number(rate) }) }
  })()
  const settled = useSettled(JSON.stringify(plan))
  const answer = useQuery({
    queryKey: [...keys.all(team.id), 'estimate', settled],
    queryFn: () => estimate(team.id, JSON.parse(settled) as Plan),
    enabled: settled !== 'null',
    placeholderData: keepPreviousData,
  })
  const found = plan === null ? undefined : answer.data
  const isBusy = answer.isFetching || settled !== JSON.stringify(plan) || (isAutomatic && (seen.isRunning || result.isRunning))
  const problem = seen.error ?? result.error ?? answer.error
  const size = found?.recommended_sample_size ?? null
  const days = found?.recommended_running_time_days ?? null

  const save = () => {
    if (!found || !plan) return
    change.mutate(
      {
        running_time_calculation: {
          ...saved,
          minimum_detectable_effect: plan.minimum_detectable_effect,
          recommended_sample_size: size,
          recommended_running_time: days,
          exposure_estimate_config: {
            ...config,
            mode,
            metric_type: plan.metric_type,
            ...((plan.baseline_value ?? found.baseline_value ?? null) !== null && { baseline_value: plan.baseline_value ?? found.baseline_value ?? 0 }),
            ...(plan.exposure_rate_per_day !== undefined && { exposure_rate_per_day: plan.exposure_rate_per_day }),
            calculated_at: new Date().toISOString(),
          },
        },
      },
      { onSuccess: onClose },
    )
  }
  return (
    <AskDialog
      open
      onClose={onClose}
      title={isLaunched ? 'Running time' : 'Estimate running time'}
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={change.isPending} disabledReason={size === null || isBusy ? 'There is no estimate yet' : undefined} onClick={save}>
            Save
          </Button>
        </>
      }
    >
      <p className="text-muted">How many people the experiment needs to find a change of a certain size, and how long that takes.</p>
      {isLaunched && (
        <RadioGroup
          label="Estimate"
          name="mode"
          options={[
            { value: 'automatic', label: 'Automatic', hint: metric ? `From the exposures and the results of “${metricName(metric)}” since the launch.` : 'Needs a primary metric with results.' },
            { value: 'manual', label: 'Manual', hint: 'From values that you enter.' },
          ]}
          value={mode}
          onChange={setMode}
        />
      )}
      {isAutomatic ? (
        <dl className="grid grid-cols-2 gap-3">
          <Fact label="Exposures per day" value={seen.data ? formatNumber(Math.round(measured * 10) / 10) : '…'} />
          <Fact label="Baseline value" value={found?.baseline_value == null ? '…' : isPercent(ownKind ?? 'funnel') ? `${formatNumber(found.baseline_value * 100)}%` : formatNumber(found.baseline_value)} />
        </dl>
      ) : (
        <>
          <Field label="Metric type">
            <Select
              options={(['funnel', 'mean_count', 'mean_sum_or_avg'] as const).map((value) => ({ value, label: KINDS[value].label }))}
              value={kind}
              onChange={(next) => {
                setKind(next)
                setBaseline('')
              }}
            />
          </Field>
          <Field label={KINDS[kind].baseline} hint={KINDS[kind].about}>
            <Input type="number" min={0} step="any" value={baseline} onValueChange={setBaseline} />
          </Field>
          <Field label="Expected exposures per day" hint="People who would enter the experiment each day, in all variants together.">
            <Input type="number" min={0} step="any" value={rate} onValueChange={setRate} />
          </Field>
        </>
      )}
      <Field label="Minimum detectable effect, in percent" hint="The smallest change that you want to be able to find. A smaller one needs more people.">
        <Input type="number" min={0.1} step="any" value={usedEffect} disabled={effect === null && defaultsPending} onValueChange={setEffect} />
      </Field>
      {problem && <Banner tone="danger">{problem.message}</Banner>}
      <dl aria-live="polite" aria-busy={isBusy} className="grid grid-cols-2 gap-3 rounded-md bg-sunken p-3">
        <Fact label="Recommended sample size" value={size === null ? '—' : `~${formatNumber(size)} people`} />
        <Fact label="Estimated running time" value={days === null ? '—' : `~${plural(Math.ceil(days), 'day')}`} />
      </dl>
      {found && size === null && !isBusy && <p className="text-muted">There is not enough to go by: the metric does not happen yet, or always.</p>}
      {isAutomatic && size !== null && people > 0 && (
        <p className="text-muted">
          {formatNumber(people)} people have taken part ({Math.min(100, Math.floor((people / size) * 100))}%).
        </p>
      )}
    </AskDialog>
  )
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div>
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="font-medium tabular-nums">{value}</dd>
    </div>
  )
}
