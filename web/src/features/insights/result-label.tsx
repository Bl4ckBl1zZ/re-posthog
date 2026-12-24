import { formatDuration, formatShare, type FunnelStep, type FunnelStepsResult, type FunnelTimeToConvertResult, readFunnel } from '@/charts'

import { type InsightQuery, optionalSteps } from './query'

/** The one number of a funnel, right above it. */
export function ResultLabel({ query, results }: { query: InsightQuery; results: unknown }) {
  if (query.kind !== 'FunnelsQuery' || results === null || results === undefined) return null
  const view = query.funnelsFilter?.funnelVizType ?? 'steps'
  if (view === 'time_to_convert') {
    const [first] = (Array.isArray(results) ? results : [results]) as FunnelTimeToConvertResult[]
    const average = first?.average_conversion_time
    if (typeof average !== 'number') return null
    return (
      <span>
        Average time to convert: <strong className="text-text tabular-nums">{formatDuration(average)}</strong>
      </span>
    )
  }
  if (view !== 'steps' || !Array.isArray(results) || results.length === 0) return null
  const now = readFunnel(results as FunnelStepsResult, optionalSteps(query)).groups.filter(({ previous }) => !previous)
  // With a breakdown each value has its own, in the table.
  const total = now.length === 1 ? conversionOf(results as FunnelStepsResult) : null
  if (total === null) return null
  return (
    <span>
      Total conversion rate: <strong className="text-text tabular-nums">{formatShare(total)}</strong>
    </span>
  )
}

function conversionOf(results: FunnelStepsResult): number | null {
  const flat = (results as (FunnelStep | FunnelStep[])[]).flat().filter(({ compare_label }) => compare_label !== 'previous')
  const steps = flat.toSorted((a, b) => a.order - b.order)
  const first = steps[0]?.count ?? 0
  const last = steps.at(-1)?.count ?? 0
  return steps.length > 1 && first > 0 ? last / first : null
}
