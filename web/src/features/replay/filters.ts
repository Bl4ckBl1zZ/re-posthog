import type { PropertyFilter } from '@/components/property-filter'
import { isAbsoluteDate } from '@/lib/date-range'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

export const ORDERS = [
  'start_time',
  'duration',
  'active_seconds',
  'click_count',
  'keypress_count',
  'console_error_count',
  'activity_score',
] as const
export type Order = (typeof ORDERS)[number]

/** One event with all of this. Without a name or an action, any event. */
export interface EventFilter {
  event?: string | undefined
  /** Id of an action. */
  action?: number | undefined
  /** Of the action, to show it. */
  name?: string | undefined
  properties?: PropertyFilter[] | undefined
}

export const LEVELS = ['info', 'warn', 'error'] as const
export type Level = (typeof LEVELS)[number]
export const SOURCES = ['web', 'mobile'] as const
export type Source = (typeof SOURCES)[number]

/** Filters of the list, as they are in the address and in saved filters. */
export interface Filters {
  /** In PostHog's format, as in the date picker. The last 3 days if missing. */
  from?: string | undefined
  to?: string | undefined
  /** One of the filters is enough. Dates, length, person and the choice for test users always count. */
  match?: 'any' | undefined
  /**
   * Seconds, of the active time with `active`. If both are missing, the usual: more than 5 seconds of use.
   * 0 means that there is no limit.
   */
  min?: number | undefined
  max?: number | undefined
  active?: boolean | undefined
  /** The session has all of them. */
  events?: string[] | undefined
  /** The session has an event for each of them. */
  event_filters?: EventFilter[] | undefined
  /** The session has an event for each of them. */
  properties?: PropertyFilter[] | undefined
  /** Without internal and test users, as the project says who they are. If missing, the usual of the project. */
  withoutTests?: boolean | undefined
  /** Only with console errors. */
  errors?: boolean | undefined
  /** There is a console message with one of these levels. */
  levels?: Level[] | undefined
  /** At least this many. */
  clicks?: number | undefined
  keys?: number | undefined
  mouse?: number | undefined
  source?: Source | undefined
  /** Text in a console message. */
  console?: string | undefined
  /** Somebody has commented on it. */
  commented?: boolean | undefined
  /** Text in a comment. */
  comment?: string | undefined
  /** Uuid. */
  person?: string | undefined
  distinct_id?: string | undefined
  /** Part of the first address of a page. */
  url?: string | undefined
  order?: Order | undefined
  direction?: 'asc' | 'desc' | undefined
}

/** The server takes no more. */
export const MAX_PROPERTIES = 20
export const MAX_EVENTS = 10

/** Hides visits of a second or two. */
export const USUAL_MIN = 5

/** The length that counts: the usual one, if nothing was chosen. */
export function lengthOf({ min, max, active }: Filters): Pick<Filters, 'min' | 'max' | 'active'> {
  if (min === undefined && max === undefined) return { min: USUAL_MIN, max: undefined, active: true }
  return { min: min === 0 ? undefined : min, max, active }
}

const isFilter = (item: unknown): item is PropertyFilter =>
  typeof item === 'object' && item !== null && 'type' in item && 'key' in item && typeof item.type === 'string' && typeof item.key === 'string'

const readProperties = (value: unknown) => {
  const conditions = Array.isArray(value) ? (value as unknown[]).filter(isFilter).slice(0, MAX_PROPERTIES) : []
  return conditions.length > 0 ? conditions : undefined
}

function readEventFilters(value: unknown): EventFilter[] | undefined {
  if (!Array.isArray(value)) return undefined
  const found = (value as unknown[]).flatMap((item): EventFilter[] => {
    if (typeof item !== 'object' || item === null) return []
    const { event, action, name, properties } = item as Record<string, unknown>
    const id = searchNumber(action)
    const text = searchText(event)
    const inner = readProperties(properties)
    if (text === undefined && id === undefined && inner === undefined) return []
    return [
      {
        ...(text !== undefined && { event: text }),
        ...(id !== undefined && { action: id }),
        ...(searchText(name) !== undefined && { name: searchText(name) }),
        ...(inner && { properties: inner }),
      },
    ]
  })
  return found.length > 0 ? found.slice(0, MAX_EVENTS) : undefined
}

export function readFilters(search: Record<string, unknown>): Filters {
  const { events, properties } = search
  const names = Array.isArray(events) ? events.filter((name) => typeof name === 'string' && name !== '') : []
  const levels = Array.isArray(search.levels) ? LEVELS.filter((level) => (search.levels as unknown[]).includes(level)) : []
  return {
    from: searchText(search.from),
    to: searchText(search.to),
    match: search.match === 'any' ? 'any' : undefined,
    min: searchNumber(search.min),
    max: searchNumber(search.max),
    active: searchFlag(search.active) || undefined,
    events: names.length > 0 ? (names.slice(0, MAX_EVENTS) as string[]) : undefined,
    event_filters: readEventFilters(search.event_filters),
    properties: readProperties(properties),
    withoutTests: searchFlag(search.withoutTests),
    errors: searchFlag(search.errors) || undefined,
    levels: levels.length > 0 ? levels : undefined,
    clicks: searchNumber(search.clicks),
    keys: searchNumber(search.keys),
    mouse: searchNumber(search.mouse),
    source: searchOneOf(search.source, SOURCES),
    console: searchText(search.console),
    commented: searchFlag(search.commented) || undefined,
    comment: searchText(search.comment),
    person: searchText(search.person),
    distinct_id: searchText(search.distinct_id),
    url: searchText(search.url),
    order: searchOneOf(search.order, ORDERS),
    direction: searchOneOf(search.direction, ['asc', 'desc']),
  }
}

/** How many filters are set, without the dates, the order and the usual length. */
export const countFilters = ({ from: _f, to: _t, order: _o, direction: _d, active: _a, match: _m, min, max, ...rest }: Filters) => {
  const { properties = [], events = [], event_filters = [], ...single } = rest
  return (
    properties.length +
    events.length +
    event_filters.length +
    (min !== undefined || max !== undefined ? 1 : 0) +
    Object.values(single).filter((value) => value !== undefined && value !== false).length
  )
}

/** Adds filters to those that are there. Of what can only be there once, the new one counts. */
export function addFilters(filters: Filters, change: Partial<Filters>): Filters {
  const same = (list: readonly unknown[], item: unknown) => list.some((other) => JSON.stringify(other) === JSON.stringify(item))
  const joined = <Item>(before: Item[] | undefined, more: Item[] | undefined) =>
    more ? [...(before ?? []), ...more.filter((item) => !same(before ?? [], item))] : before
  return {
    ...filters,
    ...change,
    events: joined(filters.events, change.events),
    event_filters: joined(filters.event_filters, change.event_filters),
    properties: joined(filters.properties, change.properties),
  }
}

/** The session has an event that notes the flag as on, with whatever variant. */
export function flagIsOn(flag: string): EventFilter {
  const key = `$feature/${flag}`
  const properties: PropertyFilter[] = [
    { type: 'event', key, operator: 'is_set' },
    { type: 'event', key, operator: 'is_not', value: ['false'] },
  ]
  return { properties }
}

/** Everything but the order gone. */
export const cleared = ({ order, direction }: Filters): Filters => ({ order, direction })

/** Without what is not set, so that two of them can be compared. */
export const plain = (filters: Filters): Filters =>
  Object.fromEntries(Object.entries(filters).filter(([, value]) => value !== undefined))

/** Also equal if the keys are in another order. */
export function sameFilters(a: Filters, b: Filters): boolean {
  const text = (filters: Filters) =>
    JSON.stringify(Object.entries(plain(readFilters({ ...filters }))).sort(([x], [y]) => (x < y ? -1 : 1)))
  return text(a) === text(b)
}

// --- Dates ---------------------------------------------------------------------------------

/** The time in a zone, as if it was in UTC. */
function toLocal(time: number, timeZone: string): number {
  const parts = new Intl.DateTimeFormat('en-CA', {
    timeZone,
    hourCycle: 'h23',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  }).formatToParts(time)
  const part = (type: string) => Number(parts.find((item) => item.type === type)?.value)
  return Date.UTC(part('year'), part('month') - 1, part('day'), part('hour'), part('minute'), part('second'))
}

function fromLocal(local: number, timeZone: string): number {
  // Twice, since the first guess can be on the other side of a change of the clocks.
  let time = local
  for (let round = 0; round < 2; round++) time = local - (toLocal(time, timeZone) - time)
  return time
}

/** A time of the date picker, such as `2026-12-01T14:30:00`. */
const LOCAL_TIME = /^(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2})(?::(\d{2}(?:\.\d+)?))?$/
const FORM = /^-?(\d+)?([Mhdwmqy])(Start|End)?$/

function move(date: Date, unit: string, count: number) {
  if (unit === 'M') date.setUTCMinutes(date.getUTCMinutes() + count)
  if (unit === 'h') date.setUTCHours(date.getUTCHours() + count)
  if (unit === 'd') date.setUTCDate(date.getUTCDate() + count)
  if (unit === 'w') date.setUTCDate(date.getUTCDate() + 7 * count)
  const months = unit === 'm' ? 1 : unit === 'q' ? 3 : unit === 'y' ? 12 : 0
  if (months === 0) return
  const day = date.getUTCDate()
  date.setUTCMonth(date.getUTCMonth() + months * count)
  // The 31st of a month without one.
  if (date.getUTCDate() !== day) date.setUTCDate(0)
}

function toStart(date: Date, unit: string) {
  if (unit === 'M') return void date.setUTCSeconds(0, 0)
  if (unit === 'h') return void date.setUTCMinutes(0, 0, 0)
  date.setUTCHours(0, 0, 0, 0)
  if (unit === 'w') date.setUTCDate(date.getUTCDate() - ((date.getUTCDay() + 6) % 7))
  if (unit === 'm') date.setUTCDate(1)
  if (unit === 'q') date.setUTCMonth(Math.floor(date.getUTCMonth() / 3) * 3, 1)
  if (unit === 'y') date.setUTCMonth(0, 1)
}

/**
 * A date of the date picker as a time. The server only knows a few of the forms, and takes days in
 * UTC and not in the zone of the project. Null for no limit. `end` makes a day or a minute mean its end.
 */
export function resolveDate(value: string, timeZone: string, end = false, now = Date.now()): string | null {
  if (value === 'all') return null
  const iso = (local: number) => new Date(fromLocal(local, timeZone)).toISOString()
  if (isAbsoluteDate(value)) {
    const [, minute, seconds] = LOCAL_TIME.exec(value) ?? []
    if (minute !== undefined) {
      // Without a zone it is the time of the project, and not that of the browser.
      const local = Date.parse(`${minute.replace(' ', 'T')}:${seconds ?? '00'}Z`)
      if (Number.isNaN(local)) return value
      // As a day means its end, so does a minute: until 23:59 is until midnight.
      return iso(local + (end && Number(seconds ?? 0) === 0 ? 60_000 : 0))
    }
    if (value.length > 10) return Number.isNaN(Date.parse(value)) ? value : new Date(value).toISOString()
    const day = Date.parse(`${value}T00:00:00Z`)
    return Number.isNaN(day) ? value : iso(day + (end ? 86_400_000 : 0))
  }
  const match = FORM.exec(value)
  if (!match) return value
  const [, count = '0', unit = 'd', edge] = match
  const date = new Date(toLocal(now, timeZone))
  move(date, unit, -Number(count))
  if (edge) toStart(date, unit)
  if (edge === 'End') move(date, unit, 1)
  return iso(date.getTime())
}
