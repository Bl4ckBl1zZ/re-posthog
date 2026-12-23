import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { formatNumber } from '@/lib/format'

import { type Experiment, type Exposures, exposureSpec } from './api'
import { Findings } from './findings'

const MULTIPLE = '$multiple'

/** How many people saw each variant, day by day. */
export function ExposuresPanel({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const run = useQueryRun<Exposures>(team.id, exposureSpec(experiment.id, experiment.version))
  return (
    <Panel title="Exposures" description="People who saw each variant. They count from the first time on." flush>
      <QueryView run={run} minHeight="20rem">
        {({ results, last_refresh, timezone }) => (
          <div className="p-4">
            <Chart exposures={results} computedAt={last_refresh} timezone={timezone} />
          </div>
        )}
      </QueryView>
    </Panel>
  )
}

function Chart({ exposures, computedAt, timezone }: { exposures: Exposures; computedAt: string; timezone: string }) {
  const { timeseries, total_exposures: totals, health_findings: findings } = exposures
  if (Object.values(totals).every((count) => count === 0)) {
    // A day after the launch, this warning says the same and what helps.
    if (findings.some(({ code }) => code === 'zero_exposures')) return <Findings findings={findings} />
    return (
      <>
        <Findings findings={findings} />
        <EmptyState title="Nobody yet">
          People appear here when your code asks for the flag and the SDK sends <code>$feature_flag_called</code>.
        </EmptyState>
      </>
    )
  }
  const lines: TrendResult[] = timeseries
    .filter(({ variant }) => variant !== MULTIPLE)
    .map(({ variant, days, exposure_counts: data }, order) => ({ label: variant, days, data, count: totals[variant] ?? 0, order }))
  const several = totals[MULTIPLE] ?? 0
  return (
    <div className="flex flex-col gap-3">
      <Findings findings={findings} />
      <ul className="flex flex-wrap gap-x-6 gap-y-1">
        {lines.map(({ label, count }) => (
          <li key={label}>
            <span className="font-mono text-xs">{label}</span> <strong className="tabular-nums">{formatNumber(count)}</strong>
          </li>
        ))}
        {several > 0 && <li className="text-muted">{formatNumber(several)} saw several variants and are left out</li>}
      </ul>
      <TimeSeriesChart title="People who saw each variant" results={lines} interval="day" timezone={timezone} computedAt={computedAt} height={220} />
    </div>
  )
}
