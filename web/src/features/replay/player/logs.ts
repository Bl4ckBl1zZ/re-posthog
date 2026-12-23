import { type Fields, fieldsOf, type Item, TYPE } from './events'

export interface ConsoleLine {
  id: number
  time: number
  level: 'info' | 'warn' | 'error'
  text: string
  trace: string[]
}

export interface NetworkRequest {
  id: number
  time: number
  method: string
  url: string
  /** Null if the browser did not tell. */
  status: number | null
  /** Milliseconds. */
  duration: number | null
  bytes: number | null
  kind: string
  /** Headers and bodies, if they are recorded. */
  details: Fields
}

const number = (value: unknown) => (typeof value === 'number' && Number.isFinite(value) ? value : null)

const string = (value: unknown, otherwise: string) => (typeof value === 'string' ? value : otherwise)

function plugins(items: readonly Item[], name: string) {
  return items.flatMap(({ event }) => {
    if (event.type !== TYPE.Plugin) return []
    const data = fieldsOf(event.data)
    return data.plugin === name ? [{ time: event.timestamp, payload: fieldsOf(data.payload) }] : []
  })
}

/** Texts are recorded as JSON. */
function clean(value: unknown): string {
  if (typeof value !== 'string') return JSON.stringify(value) ?? ''
  try {
    const inner: unknown = JSON.parse(value)
    return typeof inner === 'string' ? inner : value
  } catch {
    return value
  }
}

const LEVELS: Record<string, ConsoleLine['level']> = { warn: 'warn', error: 'error', assert: 'error', countReset: 'warn' }

export function consoleLines(items: readonly Item[]): ConsoleLine[] {
  return plugins(items, 'rrweb/console@1').map(({ time, payload }, id) => ({
    id,
    time,
    level: LEVELS[String(payload.level)] ?? 'info',
    text: (Array.isArray(payload.payload) ? payload.payload : [payload.payload]).map(clean).join(' '),
    trace: Array.isArray(payload.trace) ? payload.trace.map(clean) : [],
  }))
}

/** For the timeline. */
export const errorMarkers = (items: readonly Item[]) =>
  consoleLines(items)
    .filter(({ level }) => level === 'error')
    .map(({ time }) => ({ time, isError: true }))

const DETAILS = ['requestHeaders', 'requestBody', 'responseHeaders', 'responseBody', 'error'] as const

export function networkRequests(items: readonly Item[]): NetworkRequest[] {
  return plugins(items, 'rrweb/network@1')
    .flatMap(({ time, payload }) =>
      (Array.isArray(payload.requests) ? payload.requests : []).map((request) => ({ time, request: fieldsOf(request) })),
    )
    // Browsers also list paints and marks here.
    .filter(({ request }) => typeof request.name === 'string' && /^(resource|navigation|undefined)$/.test(String(request.entryType)))
    .map(({ time, request }, id) => ({
      id,
      time: number(request.timestamp) ?? time,
      method: string(request.method, 'GET').toUpperCase(),
      url: String(request.name),
      status: number(request.status) ?? number(request.responseStatus),
      duration: number(request.duration),
      bytes: number(request.transferSize),
      kind: string(request.initiatorType, ''),
      details: Object.fromEntries(DETAILS.flatMap((key) => (request[key] == null ? [] : [[key, request[key]]]))),
    }))
    .sort((a, b) => a.time - b.time)
    .map((request, id) => ({ ...request, id }))
}
