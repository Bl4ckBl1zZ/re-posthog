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

/** Null for a message that is not an event, such as one of a newer server. */
export function parseLiveEvent(data: string): LiveEvent | null {
  try {
    const value = JSON.parse(data) as Partial<LiveEvent> | null
    if (typeof value?.uuid !== 'string' || typeof value.event !== 'string') return null
    return {
      uuid: value.uuid,
      event: value.event,
      distinct_id: value.distinct_id ?? '',
      timestamp: value.timestamp ?? new Date().toISOString(),
      properties: value.properties ?? {},
    }
  } catch {
    return null
  }
}
