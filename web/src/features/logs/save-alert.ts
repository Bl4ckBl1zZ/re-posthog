import { type Alert, createAlert, updateAlert } from '@/features/alerts/api'
import { createInsight, updateInsight } from '@/features/sql/api'

import { alertSql } from './api'
import { type Draft, toInput, toLogsAlert } from './log-alerts'

const toQuery = (query: string) => ({ kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query } })

/**
 * Saves a new alert, or changes one. It needs an insight with the query that counts. `made` keeps that of a
 * try that failed later, so that the next one does not make another.
 */
export async function saveAlert(teamId: number, draft: Draft, old: Alert | null, made: { key: string; id: number }[] = []): Promise<Alert> {
  const { filter, trigger } = toLogsAlert(draft)
  const { query } = await alertSql(teamId, filter, trigger)
  if (old) {
    // First the query, as the limits are for what it counts.
    await updateInsight(teamId, old.insight.short_id, { query: toQuery(query) })
    const { enabled: _, ...input } = toInput(draft, old.insight.id, old)
    return updateAlert(teamId, old.id, input)
  }
  const key = `${draft.name}\n${query}`
  let id = made.find((one) => one.key === key)?.id
  if (id === undefined) {
    const insight = await createInsight(teamId, { name: draft.name, description: 'Made for an alert on logs.', query: toQuery(query) })
    id = insight.id
    made.push({ key, id })
  }
  return createAlert(teamId, toInput(draft, id, null))
}
