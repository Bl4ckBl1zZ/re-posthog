import { type AttributeFilter, type Level, LEVELS } from './api'
import { isColumn, type LogColumn } from './columns'
import { COMPARISONS, type LogsSearch, type TracesSearch } from './search'
import { DEFAULT_RANGE } from './time-range'

/** What a saved view holds. The names are those of PostHog, whose views are copied. */
export const toView = ({ from, to, q, levels, services, filters, session, person, order }: LogsSearch) => ({
  dateRange: { date_from: from ?? DEFAULT_RANGE.date_from, date_to: to ?? null },
  searchTerm: q ?? '',
  severityLevels: levels ?? [],
  serviceNames: services ?? [],
  filterGroup: { type: 'AND', values: [{ type: 'AND', values: filters ?? [] }] },
  ...(order && { orderBy: order }),
  ...(session && { sessionId: session }),
  ...(person && { personId: person }),
})

type Raw = Record<string, unknown>
const isObject = (value: unknown): value is Raw => typeof value === 'object' && value !== null && !Array.isArray(value)
const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)
const list = <T extends string>(value: unknown, known?: readonly T[]) => {
  const items = (Array.isArray(value) ? value : typeof value === 'string' ? value.split(',') : []).filter(
    (item): item is T => typeof item === 'string' && item !== '' && (known === undefined || (known as readonly string[]).includes(item)),
  )
  return items.length > 0 ? items : undefined
}

/** The filters of a group. `null` if one of several is enough, which the page cannot show. */
const flat = (group: unknown): AttributeFilter[] | null => {
  if (Array.isArray(group)) {
    const parts = group.map(flat)
    return parts.includes(null) ? null : parts.flatMap((part) => part ?? [])
  }
  if (!isObject(group)) return []
  if (Array.isArray(group.values)) {
    const parts = flat(group.values)
    return group.type === 'OR' && group.values.length > 1 ? null : parts
  }
  const { key, type, operator, value } = group
  if (typeof key !== 'string' || typeof type !== 'string') return []
  const values = (Array.isArray(value) ? value : [value]).filter((item) => item !== null && item !== undefined)
  return [
    {
      key,
      type: type as AttributeFilter['type'],
      operator: text(operator) ?? 'exact',
      ...(values.length > 0 && { value: values.map(String) }),
    },
  ]
}

/** PostHog keeps the order of all columns, with the message among them. */
export const toViewColumns = (columns: readonly LogColumn[]) => [
  ...columns.map(({ id, name, width }) => ({
    id,
    type: id.includes('.') ? 'custom' : id === 'service' ? 'source' : id,
    ...(id.includes('.') && { expression: id }),
    ...(name && { name }),
    ...(width !== undefined && { width }),
  })),
  { id: 'message', type: 'message' },
]

/** Columns that this page does not know are left out. `null` if none were saved. */
export function fromViewColumns(saved: unknown): LogColumn[] | null {
  if (!Array.isArray(saved) || saved.length === 0) return null
  return saved.flatMap((column: unknown) => {
    if (!isObject(column)) return []
    const type = column.type === 'source' ? 'service' : text(column.type)
    const id = type === undefined || type === 'custom' ? text(column.expression) : type
    if (id === undefined || !isColumn(id)) return []
    const name = text(column.name)
    return [{ id, ...(name && { name }), ...(typeof column.width === 'number' && { width: column.width }) }]
  })
}

const dates = (value: unknown) => {
  const range = isObject(value) ? value : {}
  return { from: text(range.date_from), to: text(range.date_to) }
}

/** Filters in PostHog's names, of a view or an old address. `null` if the page cannot show them. */
export function fromView(view: Raw): LogsSearch | null {
  const filters = flat(view.filterGroup)
  if (filters === null) return null
  return {
    ...dates(view.dateRange),
    q: text(view.searchTerm),
    levels: list<Level>(view.severityLevels, LEVELS),
    services: list(view.serviceNames),
    filters: filters.length > 0 ? filters : undefined,
    session: text(view.sessionId),
    person: text(view.personId),
    order: view.orderBy === 'earliest' ? 'earliest' : undefined,
  }
}

/** The same for spans. PostHog calls a filter by the status `status_code`. */
export const toTracesView = ({ from, to, q, services, filters, session, person, show, order, ascending, errors }: TracesSearch) => {
  const failed: AttributeFilter[] = errors ? [{ key: 'status_code', type: 'span', operator: 'exact', value: ['Error'] }] : []
  return {
    dateRange: { date_from: from ?? DEFAULT_RANGE.date_from, date_to: to ?? null },
    searchTerm: q ?? '',
    serviceNames: services ?? [],
    filterGroup: { type: 'AND', values: [{ type: 'AND', values: [...(filters ?? []), ...failed] }] },
    orderBy: order ?? 'timestamp',
    orderDirection: ascending ? 'ASC' : 'DESC',
    viewMode: show ?? 'spans',
    ...(session && { sessionId: session }),
    ...(person && { personId: person }),
  }
}

export function fromTracesView(view: Raw): TracesSearch | null {
  const shared = fromView(view)
  if (shared === null) return null
  const { from, to, q, services, filters, session, person } = shared
  return {
    from,
    to,
    q,
    services,
    filters,
    session,
    person,
    show: view.viewMode === 'traces' || view.viewMode === 'operations' ? view.viewMode : undefined,
    order: view.orderBy === 'duration' ? 'duration' : undefined,
    ascending: view.orderDirection === 'ASC' || undefined,
  }
}

/** Without the names of PostHog the router would keep what is not checked. */
const has = (search: Raw, names: readonly string[]) => names.some((name) => search[name] !== undefined)
const json = (value: unknown): unknown => {
  if (typeof value !== 'string' || !/^[[{]/.test(value)) return value
  try {
    return JSON.parse(value) as unknown
  } catch {
    return undefined
  }
}
const opened = (search: Raw) => ({
  ...search,
  dateRange: json(search.dateRange),
  filterGroup: json(search.filterGroup),
  serviceNames: json(search.serviceNames),
  severityLevels: json(search.severityLevels),
})

const OLD_LOGS = [
  'dateRange', 'filterGroup', 'searchTerm', 'severityLevels', 'serviceNames', 'orderBy', 'viewMode', 'groupBys', 'savedView',
  'linkToLogId', 'highlightedLogId', 'sessionId', 'personId', 'activeTab', 'alertId',
]

export type OldLogs =
  | { page: 'logs'; search: LogsSearch }
  | { page: 'alerts'; alert: string | undefined }
  | { page: 'sql' | 'settings' }

/** What an address of PostHog's logs page meant, or null if this is one of ours. */
export function fromOldLogs(search: Raw): OldLogs | null {
  if (!has(search, OLD_LOGS)) return null
  if (search.activeTab === 'alerts') return { page: 'alerts', alert: text(search.alertId) }
  if (search.activeTab === 'sql') return { page: 'sql' }
  if (search.activeTab === 'configuration' || search.activeTab === 'settings') return { page: 'settings' }
  const view = opened(search)
  const known = fromView(view)
  // The rest of the filters is still worth something, if the page says so.
  const base = known ?? fromView({ ...view, filterGroup: null }) ?? {}
  const groups = json(search.groupBys)
  const isGroup = (value: unknown) =>
    isObject(value) && typeof value.key === 'string' && ['log', 'log_attribute', 'log_resource_attribute'].includes(String(value.type))
  return {
    page: 'logs',
    search: {
      ...base,
      show: search.viewMode === 'patterns' ? 'patterns' : search.viewMode === 'group' ? 'group' : undefined,
      groups: Array.isArray(groups) && groups.length > 0 && groups.every(isGroup) ? (groups as NonNullable<LogsSearch['groups']>) : undefined,
      saved: text(search.savedView),
      open: text(search.linkToLogId) ?? text(search.highlightedLogId),
      lost: known === null || undefined,
    },
  }
}

const OLD_TRACES = [
  'dateRange', 'filterGroup', 'searchTerm', 'serviceNames', 'orderBy', 'orderDirection', 'view', 'sessionId', 'personId', 'tab',
  'comparison', 'savedView',
]

export function fromOldTraces(search: Raw): TracesSearch | null {
  if (!has(search, OLD_TRACES)) return null
  const view = { ...opened(search), viewMode: search.view }
  const known = fromTracesView(view)
  return {
    ...(known ?? fromTracesView({ ...view, filterGroup: null })),
    chart: search.chart === 'heatmap' ? 'heatmap' : undefined,
    compare: COMPARISONS.find((one) => one === search.compare),
    saved: text(search.savedView),
    // Ids can be all digits, but then they still come as text.
    trace: text(search.trace),
    span: text(search.span),
    ts: text(search.ts),
    lost: known === null || undefined,
  }
}
