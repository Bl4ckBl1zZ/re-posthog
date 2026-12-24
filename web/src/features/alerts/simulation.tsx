import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { type Interval, TimeSeriesChart, type TrendResult } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Select } from '@/components/select'
import { formatNumber, plural } from '@/lib/format'

import { type CheckInterval, simulateAlert, type Simulation } from './api'
import { type AlertValues, toDetector } from './values'

const DAYS = [
  { value: '-30d', label: 'Last 30 days' },
  { value: '-90d', label: 'Last 90 days' },
  { value: '-180d', label: 'Last 180 days' },
]
/** How far back a simulation can look, the usual one first. */
export const RANGES: Record<CheckInterval, { value: string; label: string }[]> = {
  real_time: [
    { value: '-1h', label: 'Last hour' },
    { value: '-6h', label: 'Last 6 hours' },
    { value: '-24h', label: 'Last 24 hours' },
  ],
  every_15_minutes: [
    { value: '-12h', label: 'Last 12 hours' },
    { value: '-24h', label: 'Last 24 hours' },
    { value: '-48h', label: 'Last 48 hours' },
  ],
  hourly: [
    { value: '-48h', label: 'Last 48 hours' },
    { value: '-7d', label: 'Last 7 days' },
    { value: '-14d', label: 'Last 14 days' },
  ],
  daily: DAYS,
  weekly: [
    { value: '-12w', label: 'Last 12 weeks' },
    { value: '-26w', label: 'Last 26 weeks' },
    { value: '-52w', label: 'Last 52 weeks' },
  ],
  monthly: [
    { value: '-12m', label: 'Last 12 months' },
    { value: '-24m', label: 'Last 24 months' },
  ],
}

type Part = Pick<Simulation, 'data' | 'dates' | 'triggered_dates' | 'triggered_indices' | 'total_points' | 'anomaly_count'>

/** Runs the detector over the past, to see what it would have found. */
export function SimulationView({ values, insight }: { values: AlertValues; insight: number }) {
  const { team } = useCurrentProject()
  const ranges = RANGES[values.interval]
  const [picked, setPicked] = useState<string>()
  const range = ranges.find(({ value }) => value === picked)?.value ?? ranges[0]!.value
  const settings = JSON.stringify([toDetector(values, null), values.series, insight, range])
  const run = useMutation({
    mutationFn: (_settings: string) =>
      simulateAlert(team.id, {
        insight,
        detector_config: toDetector(values, null),
        series_index: Number(values.series) || 0,
        date_from: range,
      }),
  })
  const result = run.data
  const isOld = result !== undefined && run.variables !== settings
  return (
    <section aria-label="Simulation" className="flex flex-col gap-3 rounded-md border border-line p-3">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-0 flex-1 basis-48">
          <h3 className="font-medium">Simulate on past data</h3>
          <p className="text-xs text-muted">See which points it would have flagged. Nothing is saved or sent.</p>
        </div>
        <Select inline aria-label="Time to simulate" options={ranges} value={range} onChange={setPicked} />
        <Button loading={run.isPending} onClick={() => run.mutate(settings)}>
          Simulate
        </Button>
      </div>
      {run.error && <Banner tone="danger">{run.error.message}</Banner>}
      {result && (
        <div className={isOld ? 'flex flex-col gap-3 opacity-60' : 'flex flex-col gap-3'}>
          {isOld && <p className="text-muted">The settings have changed since. Simulate again to see the difference.</p>}
          {result.breakdown_results && result.breakdown_results.length > 0 ? (
            result.breakdown_results.map(({ label, ...part }, index) => (
              <Found key={`${index}${label}`} title={label || '(empty)'} part={part} interval={result.interval} timezone={team.timezone} />
            ))
          ) : (
            <Found part={result} interval={result.interval} timezone={team.timezone} />
          )}
        </div>
      )}
    </section>
  )
}

function Found({ title, part, interval, timezone }: { title?: string; part: Part; interval: string | null; timezone: string }) {
  const { data, dates, triggered_dates, triggered_indices, total_points, anomaly_count } = part
  const flagged = new Set(triggered_indices)
  const results: TrendResult[] = [
    { label: 'Value', data, days: dates, count: 0, order: 0 },
    // A point without neighbours is drawn as a dot.
    { label: 'Anomaly', data: data.map((value, index) => (flagged.has(index) ? value : null)), days: dates, count: 0, order: 1 },
  ]
  const rate = total_points === 0 ? 0 : (anomaly_count / total_points) * 100
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        {title !== undefined && <h4 className="font-medium wrap-anywhere">{title}</h4>}
        <Badge>{plural(total_points, 'point')}</Badge>
        <Badge {...(anomaly_count > 0 && { tone: 'danger' as const })}>{plural(anomaly_count, 'anomaly', 'anomalies')}</Badge>
        <span className="text-xs text-muted">{formatNumber(Number(rate.toFixed(1)))}% of the points</span>
      </div>
      {data.length === 0 ? (
        <p className="text-muted">There is no data in this time.</p>
      ) : (
        <TimeSeriesChart
          title={title === undefined ? 'Simulation' : `Simulation of ${title}`}
          results={results}
          interval={(interval ?? 'day') as Interval}
          timezone={timezone}
          height={140}
          legend={false}
          toolbar={false}
        />
      )}
      {triggered_dates.length > 0 && (
        <p className="text-xs text-muted">
          Flagged: {triggered_dates.slice(-10).join(', ')}
          {triggered_dates.length > 10 && ` and ${formatNumber(triggered_dates.length - 10)} before`}
        </p>
      )}
    </div>
  )
}
