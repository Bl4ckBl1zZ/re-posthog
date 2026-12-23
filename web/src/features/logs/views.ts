import { type AttributeFilter, type Level, LEVELS, type LogsFilter } from './api'
import { isColumn } from './columns'
import type { LogsSearch } from './routes'

/** What a saved view holds. The names are those of PostHog, whose views are copied. */
export const toView = ({ from, to, q, levels, services, filters, session, person }: LogsSearch) => ({
  dateRange: { date_from: from ?? '-1h', date_to: to ?? null },
  searchTerm: q ?? '',
  severityLevels: levels ?? [],
  serviceNames: services ?? [],
  filterGroup: { type: 'AND', values: [{ type: 'AND', values: filters ?? [] }] },
  ...(session && { sessionId: session }),
  ...(person && { personId: person }),
})

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)
const list = <T extends string>(value: unknown, known?: readonly T[]) => {
  const items = (Array.isArray(value) ? value : []).filter(
    (item): item is T => typeof item === 'string' && (known === undefined || (known as readonly string[]).includes(item)),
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

/** PostHog keeps the order of all columns. The page has its own first, and then these. */
export const toViewColumns = (columns: string[] = []) =>
  columns.length === 0
    ? null
    : [
        ...['timestamp', 'level', 'source', 'message'].map((type) => ({ id: type, type })),
        ...columns.map((expression) => ({ id: expression, type: 'custom', expression })),
      ]

/** `null` if the page cannot show it. */
export function fromView(view: Partial<Record<keyof LogsFilter, unknown>>, saved?: unknown): LogsSearch | null {
  const filters = flat(view.filterGroup)
  if (filters === null) return null
  const columns = (Array.isArray(saved) ? saved : [])
    .map((column: unknown) => (isObject(column) ? text(column.expression) : undefined))
    .filter((column) => column !== undefined && isColumn(column)) as string[]
  const range = isObject(view.dateRange) ? view.dateRange : {}
  return {
    from: text(range.date_from),
    to: text(range.date_to),
    q: text(view.searchTerm),
    levels: list<Level>(view.severityLevels, LEVELS),
    services: list(view.serviceNames),
    filters: filters.length > 0 ? filters : undefined,
    session: text(view.sessionId),
    person: text(view.personId),
    columns: columns.length > 0 ? columns : undefined,
  }
}
