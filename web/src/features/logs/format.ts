import { formatDateTime } from '@/lib/format'

/** `2026-12-22 14:03:05.123`: logs of one second need their order. */
export function formatLogTime(value: string, timeZone: string): string {
  const time = new Date(value)
  if (Number.isNaN(time.getTime())) return formatDateTime(value, timeZone)
  return `${formatDateTime(time, timeZone)}.${String(time.getUTCMilliseconds()).padStart(3, '0')}`
}

export function formatNanos(nanos: number): string {
  if (nanos < 1000) return `${nanos} ns`
  if (nanos < 1e6) return `${round(nanos / 1e3)} µs`
  if (nanos < 1e9) return `${round(nanos / 1e6)} ms`
  if (nanos < 60e9) return `${round(nanos / 1e9)} s`
  return `${Math.floor(nanos / 60e9)} min ${Math.round((nanos % 60e9) / 1e9)} s`
}

const round = (value: number) => (value < 10 ? value.toFixed(2) : value < 100 ? value.toFixed(1) : value.toFixed(0))

/** The start of a bucket of durations: `5ms`, `2s`. They are 1, 2 or 5 with zeros. */
export function formatBucket(nanos: number): string {
  if (nanos < 1e3) return `${nanos}ns`
  if (nanos < 1e6) return `${nanos / 1e3}µs`
  if (nanos < 1e9) return `${nanos / 1e6}ms`
  return `${nanos / 1e9}s`
}

/** The bucket after one of 1, 2, 5, 10, 20, 50 and so on. */
export const nextBucket = (nanos: number) => (String(nanos).startsWith('2') ? nanos * 2.5 : nanos * 2)

/** Ids that are not set are all zeros. */
export const isSet = (id: string) => /[^0]/.test(id)

const SESSION_KEYS = [
  'sessionId', 'session.id', 'session_id', 'sessionID', '$session_id', 'posthogSessionId', 'posthogSessionID',
  'posthog_session_id', 'posthog.session.id', 'posthog.session_id',
]
const PERSON_KEYS = [
  'posthogDistinctId', 'distinct.id', 'distinct_id', 'distinctId', 'distinctID', 'posthogDistinctID',
  'posthog_distinct_id', 'posthog.distinct.id', 'posthog.distinct_id',
]

interface WithAttributes {
  attributes: Record<string, string>
  resource_attributes: Record<string, string>
}

/** The same names as on the server, those of the project first. */
function find({ attributes, resource_attributes }: WithAttributes, keys: string[]): string | null {
  for (const key of keys) {
    for (const values of [attributes, resource_attributes]) {
      if (Object.hasOwn(values, key) && values[key]) return values[key]
    }
  }
  return null
}
export const sessionOf = (item: WithAttributes, own: string[] = []) => find(item, [...own, ...SESSION_KEYS])
export const personOf = (item: WithAttributes, own: string[] = []) => find(item, [...own, ...PERSON_KEYS])

export const isSessionKey = (key: string, own: string[] = []) => own.includes(key) || SESSION_KEYS.includes(key)
export const isPersonKey = (key: string, own: string[] = []) => own.includes(key) || PERSON_KEYS.includes(key)
