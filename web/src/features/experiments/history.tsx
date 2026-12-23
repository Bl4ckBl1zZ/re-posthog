import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ErrorState, LoadingState } from '@/components/states'

import { type Experiment, historyQuery, type Metric, recalculateHistory, type Timeseries } from './api'
import { metricName } from './metric'
import { changeOf } from './results'

/** The difference of each variant from the baseline, for every day. */
export function differences(timeseries: Timeseries['timeseries']): TrendResult[] {
  const days = Object.keys(timeseries).sort()
  const variants = new Set(days.flatMap((day) => timeseries[day]?.variant_results.map(({ key }) => key) ?? []))
  return [...variants].map((label, order) => ({
    label,
    order,
    count: 0,
    days,
    data: days.map((day) => {
      const own = timeseries[day]?.variant_results.find(({ key }) => key === label)
      return (own && changeOf(own)) ?? null
    }),
  }))
}

/** How the result came about. Every night a day is added, and all can be calculated again. */
export function History({ experiment, metric, relative }: { experiment: Experiment; metric: Metric; relative: boolean }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const query = historyQuery(team.id, experiment, metric.uuid ?? '')
  const { data, error, refetch } = useQuery(query)
  const recalculate = useMutation({
    mutationFn: () => recalculateHistory(team.id, experiment.id, metric.uuid ?? ''),
    onSuccess: () => client.invalidateQueries({ queryKey: query.queryKey }),
  })
  if (error) return <ErrorState title="The days could not be loaded" error={error} onRetry={() => void refetch()} />
  if (!data) return <LoadingState />
  const results = differences(data.timeseries)
  const hasSome = results.some(({ data: values }) => values.some((value) => value !== null))
  const failed = Object.values(data.errors ?? {})[0]
  const isBusy = data.recalculation_status !== null
  return (
    <div className="flex flex-col gap-3 px-4 pb-4">
      {failed !== undefined && <Banner tone="warning">{failed}</Banner>}
      {recalculate.error && <Banner tone="danger">{recalculate.error.message}</Banner>}
      {hasSome ? (
        <TimeSeriesChart
          title={`Difference of ${metricName(metric)} by day`}
          results={results}
          interval="day"
          timezone={team.timezone}
          height={220}
          {...(relative && { format: { kind: 'percentage_scaled' as const } })}
        />
      ) : (
        <p className="text-muted">
          {isBusy ? 'The days appear here one after the other.' : 'No day has a comparison yet. One is added every night, once there are enough people.'}
        </p>
      )}
      <div>
        <Button size="sm" loading={isBusy || recalculate.isPending} onClick={() => recalculate.mutate()}>
          Calculate all days
        </Button>
      </div>
    </div>
  )
}
