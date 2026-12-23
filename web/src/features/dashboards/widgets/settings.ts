import type { EventFilters } from '@/features/events/explore'
import type { ListQuery, Order as IssueOrder, Status as IssueStatus } from '@/features/errors/api'
import type { ListFilter } from '@/features/experiments/api'
import { type AttributeFilter, LEVELS, type LogsFilter } from '@/features/logs/api'
import type { RecordingSearch } from '@/features/replay/api'
import { type Filters, readFilters } from '@/features/replay/filters'
import type { PropertyFilter } from '@/components/property-filter'

type Fields = Record<string, unknown>
const isFields = (value: unknown): value is Fields => typeof value === 'object' && value !== null && !Array.isArray(value)
const isText = (value: unknown): value is string => typeof value === 'string' && value !== ''

/**
 * Reads the stored settings of a widget, which come from PostHog and maybe from a newer one. What
 * is not understood is noted and never left out in silence: a list without one of its filters
 * would show the wrong things.
 */
class Reader {
  readonly unknown: string[] = []
  private readonly left: Map<string, unknown>

  constructor(
    settings: unknown,
    private readonly prefix = '',
  ) {
    this.left = new Map(Object.entries(isFields(settings) ? settings : {}).filter(([, value]) => value !== null && value !== undefined))
  }

  note(name: string) {
    this.unknown.push(this.prefix + name)
  }

  take(key: string): unknown {
    const value = this.left.get(key)
    this.left.delete(key)
    return value
  }

  /** `undefined` if it is not set or not understood. */
  as<T>(key: string, read: (value: unknown) => T | undefined): T | undefined {
    const value = this.take(key)
    if (value === undefined) return undefined
    const found = read(value)
    if (found === undefined) this.note(key)
    return found
  }

  text = (key: string) => this.as(key, (value) => (isText(value) ? value : undefined))
  flag = (key: string) => this.as(key, (value) => (typeof value === 'boolean' ? value : undefined))
  oneOf = <T extends string>(key: string, all: readonly T[]) => this.as(key, (value) => all.find((item) => item === value))
  texts = (key: string) => this.as(key, (value) => (Array.isArray(value) && value.every(isText) ? value : undefined)) ?? []
  /** `most` is that of PostHog, but no more than one page of ours. */
  limit = (usual: number, most: number) =>
    this.as('limit', (value) => (typeof value === 'number' && Number.isInteger(value) && value >= 1 ? Math.min(value, most) : undefined)) ?? usual

  isDescending() {
    return this.oneOf('orderDirection', ['ASC', 'DESC']) !== 'ASC'
  }

  /** PostHog has only the start of the time, and it never uses that of the dashboard. */
  dateFrom(usual: string): string {
    const range = this.as('dateRange', (value) => (isFields(value) ? value : undefined))
    if (!range) return usual
    const inside = new Reader(range, 'dateRange.')
    const from = inside.as('date_from', (value) => (isText(value) && (value === 'all' || /^-\d{1,4}[Mhdwmqy]$/.test(value)) ? value : undefined))
    this.unknown.push(...inside.rest())
    return from ?? usual
  }

  /** Conditions on properties of events, by the id of the filter that made them. */
  widgetFilters(): PropertyFilter[] {
    const filters = this.as('widgetFilters', (value) => (isFields(value) ? Object.values(value) : undefined)) ?? []
    return filters.flatMap((filter) => {
      if (!isFields(filter) || !isText(filter.propertyName) || !isText(filter.operator)) {
        this.note('widgetFilters')
        return []
      }
      const { propertyName: key, operator, value } = filter
      const values = value === null || value === undefined ? undefined : Array.isArray(value) ? value : [value]
      return [{ type: 'event', key, operator, ...(values && { value: values }) } as PropertyFilter]
    })
  }

  /** Everything that nobody has asked for, together with what was not understood. */
  rest(): string[] {
    for (const key of this.left.keys()) this.note(key)
    this.left.clear()
    return this.unknown
  }
}

export interface Settings<T> {
  value: T
  /** Names of settings that this server cannot apply. */
  unknown: string[]
}
const done = <T>(reader: Reader, value: T): Settings<T> => ({ value, unknown: reader.rest() })

/** `undefined`: as the project has it. */
export type TestUsers = boolean | undefined

// --- Recordings -------------------------------------------------------------------------

const RECORDING_ORDERS = {
  start_time: 'start_time',
  activity_score: 'activity_score',
  recording_duration: 'duration',
  duration: 'duration',
  click_count: 'click_count',
  console_error_count: 'console_error_count',
} as const

export interface RecordingsSettings {
  search: RecordingSearch
  withoutTests: TestUsers
  /** Short id of a playlist whose filters replace the others. */
  savedFilter: string | undefined
}

export function readRecordings(settings: unknown): Settings<RecordingsSettings> {
  const reader = new Reader(settings)
  const order = reader.oneOf('orderBy', Object.keys(RECORDING_ORDERS) as (keyof typeof RECORDING_ORDERS)[]) ?? 'start_time'
  const playlist = reader.text('collectionId')
  return done(reader, {
    search: {
      filters: {
        from: reader.dateFrom('-7d'),
        order: RECORDING_ORDERS[order],
        direction: reader.isDescending() ? 'desc' : 'asc',
      },
      limit: reader.limit(10, 100),
      properties: reader.widgetFilters(),
      ...(playlist !== undefined && { playlist }),
    },
    withoutTests: reader.flag('filterTestAccounts'),
    savedFilter: reader.text('savedFilterId'),
  })
}

/** Leaves of PostHog's groups. Several that are joined by `or` cannot be told apart from `and` later. */
function leavesOf(group: unknown, reader: Reader): Fields[] {
  if (!isFields(group)) return []
  if (!Array.isArray(group.values)) return [group]
  const { values } = group as { values: unknown[] }
  const leaves = values.flatMap((item) => leavesOf(item, reader))
  if (group.type === 'OR' && leaves.length > 1) reader.note('filter_group (or)')
  return leaves
}

const TINY = 0.001

/** The filters of a playlist: ours are in `search`, the others are those of PostHog's list of recordings. */
export function readSavedFilter(filters: Fields): Settings<Pick<RecordingSearch, 'filters' | 'properties'> & { withoutTests: boolean }> {
  if (isFields(filters.search)) return { value: { filters: readFilters(filters.search), properties: [], withoutTests: false }, unknown: [] }
  const reader = new Reader(filters)
  const found: Filters = { from: reader.text('date_from') ?? '-3d', to: reader.text('date_to') }
  const properties: PropertyFilter[] = []
  // The widget has its own.
  for (const key of ['order', 'order_direction', 'limit', 'offset']) reader.take(key)
  const lengths = reader.as('duration', (value) => (Array.isArray(value) ? value : undefined)) ?? []
  for (const length of lengths as unknown[]) {
    const { key, operator, value } = isFields(length) ? length : {}
    const isActive = key === 'active_seconds'
    const isLess = operator === 'lt' || operator === 'lte'
    const isKnown = (isActive || key === 'duration') && typeof value === 'number' && (isLess || operator === 'gt' || operator === 'gte')
    // Both kinds at once have no place in one search.
    if (!isKnown || (found.active !== undefined && found.active !== isActive)) {
      reader.note(`duration (${String(key)})`)
      continue
    }
    found.active = isActive
    if (isLess) found.max = operator === 'lt' ? value - TINY : value
    else found.min = operator === 'gt' ? value + TINY : value
  }
  const withoutTests = reader.flag('filter_test_accounts') ?? false
  for (const leaf of leavesOf(reader.take('filter_group'), reader)) {
    const { type, key, operator, value } = leaf
    const own = leaf.properties
    if ((type === 'event' || type === 'person' || type === 'cohort') && isText(key)) properties.push(leaf as unknown as PropertyFilter)
    else if (type === 'events' && isText(leaf.id) && !(Array.isArray(own) && own.length > 0) && leaf.negation !== true) {
      found.events = [...(found.events ?? []), leaf.id]
    } else if (type === 'log_entry' && key === 'message' && operator === 'icontains' && found.console === undefined && [value].flat().length === 1 && isText([value].flat()[0])) {
      found.console = String([value].flat()[0])
    } else reader.note(`filter_group (${[type, key].filter(isText).join(' ') || 'unknown'})`)
  }
  return done(reader, { filters: found, properties, withoutTests })
}

// --- Errors ------------------------------------------------------------------------------

export interface IssuesSettings {
  query: Omit<ListQuery, 'filter_test_accounts'>
  limit: number
  withoutTests: TestUsers
}

export function readIssues(settings: unknown): Settings<IssuesSettings> {
  const reader = new Reader(settings)
  const status = reader.oneOf('status', ['active', 'resolved', 'suppressed', 'all']) ?? 'active'
  const assignee = reader.as('assignee', (value) => {
    if (!isFields(value) || value.type !== 'user') return undefined
    const id = Number(value.id)
    return Number.isSafeInteger(id) ? id : undefined
  })
  return done(reader, {
    query: {
      date_range: { date_from: reader.dateFrom('-7d'), date_to: null },
      filters: reader.widgetFilters(),
      status: status === 'all' ? null : (status satisfies IssueStatus),
      assignee: assignee ?? null,
      search: '',
      severity: null,
      tag: null,
      order_by: reader.oneOf<IssueOrder>('orderBy', ['last_seen', 'first_seen', 'occurrences', 'users', 'sessions']) ?? 'occurrences',
      ascending: !reader.isDescending(),
    },
    limit: reader.limit(10, 100),
    withoutTests: reader.flag('filterTestAccounts'),
  })
}

// --- Events ------------------------------------------------------------------------------

export interface EventsSettings {
  filters: Omit<EventFilters, 'withoutTests'>
  limit: number
  withoutTests: TestUsers
}

export function readEvents(settings: unknown): Settings<EventsSettings> {
  const reader = new Reader(settings)
  const properties = reader.as('properties', (value) => {
    const isList = Array.isArray(value) && value.every((item) => isFields(item) && isText(item.key) && (item.type === 'event' || item.type === 'person'))
    return isList ? (value as PropertyFilter[]) : undefined
  })
  return done(reader, {
    filters: {
      event: reader.text('eventName') ?? null,
      action: null,
      properties: [...(properties ?? []), ...reader.widgetFilters()],
      range: { date_from: reader.dateFrom('-24h'), date_to: null },
      sort: null,
      ascending: false,
    },
    limit: reader.limit(25, 100),
    withoutTests: reader.flag('filterTestAccounts'),
  })
}

// --- Experiments and surveys -----------------------------------------------------------------

export function readExperiments(settings: unknown): Settings<ListFilter> {
  const reader = new Reader(settings)
  const status = reader.oneOf('status', ['draft', 'running', 'paused', 'stopped', 'all']) ?? 'all'
  const creator = reader.as('createdBy', (value) => (typeof value === 'number' ? value : undefined))
  const order = reader.oneOf('orderBy', ['created_at', 'name', 'start_date']) ?? 'created_at'
  return done(reader, {
    archived: false,
    ...(status !== 'all' && { status }),
    ...(creator !== undefined && { created_by_id: creator }),
    order: `${reader.isDescending() ? '-' : ''}${order}`,
    limit: reader.limit(10, 100),
  })
}

/** Without an id nobody has chosen one yet. */
export function readExperimentResults(settings: unknown): Settings<number | undefined> {
  const reader = new Reader(settings)
  return done(reader, reader.as('experimentId', (value) => (typeof value === 'number' ? value : undefined)))
}

export function readSurvey(settings: unknown): Settings<{ id: string | undefined; from: string | null; limit: number }> {
  const reader = new Reader(settings)
  const from = reader.dateFrom('all')
  return done(reader, { id: reader.text('surveyId'), from: from === 'all' ? null : from, limit: reader.limit(10, 100) })
}

// --- Logs --------------------------------------------------------------------------------

export interface LogsSettings {
  filter: LogsFilter
  limit: number
  wrap: boolean
  /** Of each reader, and not UTC. */
  isLocal: boolean
  /** Short id of a view whose filters replace the others. */
  savedView: string | undefined
}

export function readLogs(settings: unknown): Settings<LogsSettings> {
  const reader = new Reader(settings)
  const isEarliest = reader.oneOf('orderBy', ['latest', 'earliest']) === 'earliest'
  return done(reader, {
    filter: {
      dateRange: { date_from: reader.dateFrom('-1h'), date_to: null },
      ...chosen(readLevels(reader), reader.texts('serviceNames')),
      ...(isEarliest && { orderBy: 'earliest' as const }),
    },
    limit: reader.limit(50, 200),
    wrap: reader.flag('wrapLines') ?? false,
    isLocal: reader.oneOf('timezone', ['UTC', 'local']) === 'local',
    savedView: reader.text('savedViewId'),
  })
}

/** An empty list means all, and to the server it would mean none. */
const chosen = (levels: LogsFilter['severityLevels'] = [], services: string[] = []): Partial<LogsFilter> => ({
  ...(levels.length > 0 && { severityLevels: levels }),
  ...(services.length > 0 && { serviceNames: services }),
})

const readLevels = (reader: Reader, key = 'severityLevels') =>
  reader.as(key, (value) => (Array.isArray(value) && value.every((item) => LEVELS.includes(item as never)) ? (value as (typeof LEVELS)[number][]) : undefined)) ?? []

/** The filters of a view: ours have the names of the address of the page, the others those of PostHog. */
export function readSavedView(filters: Fields): Settings<LogsFilter> {
  const reader = new Reader(filters)
  const range = reader.as('dateRange', (value) => (isFields(value) ? value : undefined))
  const from = (range?.date_from as string | null | undefined) ?? reader.text('from') ?? '-1h'
  const to = (range?.date_to as string | null | undefined) ?? reader.text('to') ?? null
  const levels = [...readLevels(reader), ...readLevels(reader, 'levels')]
  const services = [...reader.texts('serviceNames'), ...reader.texts('services')]
  const text = reader.text('searchTerm') ?? reader.text('q')
  const session = reader.text('session')
  const person = reader.text('person')
  // How the page looks, not what is in it.
  for (const key of ['live', 'open', 'orderBy']) reader.take(key)
  const group = leavesOf(reader.take('filterGroup'), reader) as unknown as AttributeFilter[]
  const own = reader.as('filters', (value) => (Array.isArray(value) ? (value as AttributeFilter[]) : undefined)) ?? []
  const filterGroup = [...group, ...own]
  return done(reader, {
    dateRange: { date_from: from, date_to: to },
    ...chosen(levels, services),
    ...(text !== undefined && { searchTerm: text }),
    ...(filterGroup.length > 0 && { filterGroup }),
    ...(session !== undefined && { sessionId: session }),
    ...(person !== undefined && { personId: person }),
  })
}
