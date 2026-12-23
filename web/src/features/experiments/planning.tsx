import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryAnswer, refreshQuery } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Field, Input } from '@/components/field'
import { Panel } from '@/components/page'
import { formatNumber, plural } from '@/lib/format'

import { estimate, type Experiment, type Exposures, exposureSpec, type Metric, type MetricResult, metricSpec, type Plan, variantsOf } from './api'
import { isOld } from './metric'
import { isShare } from './results'

/** What the server calls a metric when it plans, or null if it cannot. */
export function sizingOf(metric: Metric): Plan['metric_type'] | null {
  if (metric.metric_type === 'quantile') return null
  if (metric.metric_type !== 'mean') return metric.metric_type
  if (isShare(metric)) return 'funnel'
  return (metric.source.math ?? 'total') === 'total' ? 'mean_count' : 'mean_sum_or_avg'
}

/** How many people are needed. With results it starts from them, and before that from a guess. */
export function PlanningPanel({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const metric = experiment.metrics.filter((one) => !isOld(one)).find((one) => sizingOf(one) !== null)
  const isRunning = experiment.start_date !== null
  const [effect, setEffect] = useState(String(experiment.running_time_calculation.minimum_detectable_effect ?? 10))
  const [value, setValue] = useState('')
  const [rate, setRate] = useState('')
  const needsValue = !isRunning
  const plan = useMutation({
    mutationFn: async () => {
      const type = metric && sizingOf(metric)
      if (!metric || !type) throw new Error('Add a goal metric first.')
      const body: Plan = {
        metric_type: type,
        minimum_detectable_effect: Number(effect),
        number_of_variants: Math.max(2, variantsOf(experiment).length - experiment.excluded_variants.length),
      }
      let people = 0
      if (needsValue) {
        body.baseline_value = isShare(metric) ? Number(value) / 100 : Number(value)
        if (Number(rate) > 0) body.exposure_rate_per_day = Number(rate)
      } else {
        const ask = async <Results,>(spec: Parameters<typeof refreshQuery>[2]) => {
          await refreshQuery(client, team.id, spec)
          const answer = client.getQueryData<QueryAnswer<Results>>(['query', team.id, spec])
          if (!answer) throw new Error('The results could not be loaded.')
          return answer.results
        }
        const [seen, result] = await Promise.all([
          ask<Exposures>(exposureSpec(experiment.id, experiment.version)),
          ask<MetricResult>(metricSpec(experiment.id, metric)),
        ])
        people = Object.values(seen.total_exposures).reduce((sum, count) => sum + count, 0)
        const days = Math.max(1, seen.timeseries[0]?.days.length ?? 1)
        body.baseline_stats = result.baseline
        if (people > 0) body.exposure_rate_per_day = people / days
      }
      return { people, answer: await estimate(team.id, body) }
    },
  })
  const { people = 0, answer } = plan.data ?? {}
  const size = answer?.recommended_sample_size ?? null
  const days = answer?.recommended_running_time_days ?? null
  return (
    <Panel title="How long to run" description="Fewer people can hide a difference, or show one that is not there.">
      <form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault()
          plan.mutate()
        }}
      >
        <div className="flex flex-wrap items-end gap-4">
          <div className="w-56">
            <Field label="Smallest change to find, in percent">
              <Input type="number" min={0.1} step="any" required value={effect} onValueChange={setEffect} />
            </Field>
          </div>
          {needsValue && (
            <>
              <div className="w-56">
                <Field label={metric && !isShare(metric) ? 'Value of each person now' : 'People who do it now, in percent'}>
                  <Input type="number" min={0} step="any" required value={value} onValueChange={setValue} />
                </Field>
              </div>
              <div className="w-56">
                <Field label="People who would see it each day">
                  <Input type="number" min={0} step="any" value={rate} onValueChange={setRate} />
                </Field>
              </div>
            </>
          )}
          <Button type="submit" loading={plan.isPending}>
            Estimate
          </Button>
        </div>
        {plan.error && <Banner tone="danger">{plan.error.message}</Banner>}
        {answer && (
          <p role="status">
            {size === null
              ? 'There is not enough to go by: the metric does not happen yet, or always.'
              : `About ${formatNumber(size)} people in all variants together${days === null ? '' : `, which takes ${plural(days, 'day')}`}.`}
            {size !== null && people > 0 && ` ${formatNumber(people)} have taken part (${Math.min(100, Math.floor((people / size) * 100))}%).`}
          </p>
        )}
      </form>
    </Panel>
  )
}
