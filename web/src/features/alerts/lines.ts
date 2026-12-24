import { useQuery } from '@tanstack/react-query'

import type { QueryNode } from '@/api/query'
import type { GoalLine } from '@/charts'
import { isInsightQuery, sourceOf } from '@/features/insights/query'

import { type Alert, insightAlertsQuery } from './api'

type Limits = Pick<Alert, 'name' | 'condition' | 'threshold'>

/** Lines at the limits of alerts on the value itself. Those on its change have no place in the chart. */
export const linesOf = (alerts: readonly Limits[]): GoalLine[] =>
  alerts.flatMap(({ name, condition, threshold }) => {
    const { type, bounds } = threshold?.configuration ?? {}
    if (type !== 'absolute' || condition.type !== 'absolute_value') return []
    const line = (label: string, value: number | null | undefined) => (typeof value === 'number' ? [{ label: `${name}: ${label}`, value }] : [])
    return [...line('upper limit', bounds?.upper), ...line('lower limit', bounds?.lower)]
  })

/** As in PostHog: trends only show them if they are asked to, and charts of SQL always do. */
function showsLines(query: QueryNode): boolean {
  const source = sourceOf(query)
  if (isInsightQuery(source)) return source.kind === 'TrendsQuery' && source.trendsFilter?.showAlertThresholdLines === true
  const { display } = query
  return source.kind === 'HogQLQuery' && typeof display === 'string' && !['ActionsTable', 'BoldNumber'].includes(display)
}

const NONE: GoalLine[] = []

/** The lines of a stored insight. Without an answer there are none, as they only say more. */
export function useAlertLines(teamId: number, insight: { id: number; query: QueryNode } | null): GoalLine[] {
  const { data } = useQuery({
    ...insightAlertsQuery(teamId, insight?.id ?? 0),
    select: linesOf,
    enabled: insight !== null && showsLines(insight.query),
  })
  return insight !== null && showsLines(insight.query) ? (data ?? NONE) : NONE
}
