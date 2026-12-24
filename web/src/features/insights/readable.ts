import { eventLabel } from '@/lib/labels'

import { formulasOf, type InsightQuery } from './query'

type Named = Record<string, unknown> & { order?: number; custom_name?: string | null; name?: string }

const nameAt = ({ series = [] }: InsightQuery, order: number): string | undefined => {
  const node = series[order]
  if (node?.kind !== 'EventsNode' || node.custom_name) return undefined
  const { event } = node as { event?: unknown }
  const label = typeof event === 'string' ? eventLabel(event) : 'All events'
  return label === event ? undefined : label
}

/**
 * The results with names that people know, such as "Pageview" for `$pageview`. The server writes the raw ones. A name that
 * somebody has chosen stays, and so do those of formulas.
 */
export function withReadableNames<Results>(query: InsightQuery, results: Results): Results {
  if (!Array.isArray(results)) return results
  const isSteps = query.kind === 'FunnelsQuery' && (query.funnelsFilter?.funnelVizType ?? 'steps') === 'steps'
  if (!isSteps && query.kind !== 'TrendsQuery' && query.kind !== 'StickinessQuery') return results
  if (formulasOf(query.trendsFilter ?? {}).length > 0) return results
  const named = (result: Named): Named => {
    if (result.custom_name || typeof result !== 'object') return result
    const custom_name = nameAt(query, result.order ?? 0)
    return custom_name === undefined ? result : { ...result, custom_name }
  }
  return results.map((result: Named | Named[]) => (Array.isArray(result) ? result.map(named) : named(result))) as Results
}
