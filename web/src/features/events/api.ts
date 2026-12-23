import { projectPath } from '@/api/request'

export interface LiveEvent {
  uuid: string
  event: string
  distinct_id: string
  timestamp: string
  properties: Record<string, unknown>
}

/**
 * Assumed: server-sent events with one JSON object per message, checked with the session
 * cookie. PostHog has a separate service with its own login for this.
 */
export const liveEventsPath = (teamId: number) => projectPath(teamId, 'live_events/')

/** Apps send ids of any type. */
const toText = (value: unknown) => (typeof value === 'string' ? value : value == null ? '' : JSON.stringify(value))

/** Null for a message that is not an event, such as one of a newer server. */
export function parseLiveEvent(data: string): LiveEvent | null {
  try {
    const value = JSON.parse(data) as Partial<Record<keyof LiveEvent, unknown>> | null
    if (typeof value?.uuid !== 'string' || typeof value.event !== 'string') return null
    return {
      uuid: value.uuid,
      event: value.event,
      distinct_id: toText(value.distinct_id),
      timestamp: Number.isNaN(Date.parse(toText(value.timestamp))) ? new Date().toISOString() : toText(value.timestamp),
      properties:
        typeof value.properties === 'object' && !Array.isArray(value.properties)
          ? ((value.properties ?? {}) as LiveEvent['properties'])
          : {},
    }
  } catch {
    return null
  }
}
