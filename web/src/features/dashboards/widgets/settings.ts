import type { EventFilters } from '@/features/events/explore'
import { type ListQuery, type Order as IssueOrder, ORDERS, type Status as IssueStatus } from '@/features/errors/api'
import type { ListFilter } from '@/features/experiments/api'
import { type AttributeFilter, LEVELS, type LogsFilter } from '@/features/logs/api'
import type { RecordingSearch } from '@/features/replay/api'
import type { PropertyFilter } from '@/components/property-filter'
import { done, type Fields, isFields, isText, Reader, type Settings } from '@/lib/stored-settings'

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

// --- Errors ------------------------------------------------------------------------------

export interface IssuesSettings {
  query: Omit<ListQuery, 'filter_test_accounts' | 'filters'> & { filters: readonly PropertyFilter[] }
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
      order_by: reader.oneOf<IssueOrder>('orderBy', ORDERS) ?? 'occurrences',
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
