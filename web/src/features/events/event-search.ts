import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchNumber, searchText } from '@/lib/search'

/** What a table of events has in the address of its page. */
export interface EventSearch {
  event?: string | undefined
  /** Id of an action, instead of an event. */
  action?: number | undefined
  /** Shown until the list of actions is there. */
  action_name?: string | undefined
  filters?: PropertyFilter[] | undefined
  date_from?: string | undefined
  date_to?: string | undefined
  without_tests?: boolean | undefined
  /** The column that the events are sorted by. The time without it. */
  sort?: string | undefined
  ascending?: boolean | undefined
  /** HogQL with a title: see `explore.ts`. */
  columns?: string[] | undefined
  /** Id of the saved view that was picked. */
  view?: string | undefined
}

export const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'key' in item && typeof item.key === 'string' && 'type' in item && typeof item.type === 'string')
export const isColumns = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')

export const readEventSearch = (search: Record<string, unknown>): EventSearch => ({
  event: searchText(search.event),
  action: searchNumber(search.action),
  action_name: searchText(search.action_name),
  filters: searchJson(search.filters, isFilters),
  date_from: searchText(search.date_from),
  date_to: searchText(search.date_to),
  without_tests: searchFlag(search.without_tests),
  sort: searchText(search.sort),
  ascending: searchFlag(search.ascending),
  columns: searchJson(search.columns, isColumns),
  view: searchText(search.view),
})

/** What a list of events remembers, and what a saved view keeps next to its columns and order. */
export const EVENT_KEYS = ['event', 'action', 'action_name', 'filters', 'date_from', 'date_to', 'without_tests', 'sort', 'ascending', 'columns', 'view'] as const satisfies readonly (keyof EventSearch)[]
const FILTER_KEYS = ['event', 'action', 'action_name', 'filters', 'date_from', 'date_to', 'without_tests'] as const

export const filtersOf = (search: EventSearch): Record<string, unknown> =>
  Object.fromEntries(FILTER_KEYS.flatMap((key) => (search[key] === undefined ? [] : [[key, search[key]]])))
/** Only the known parts, checked like those of an address. What the view does not have is taken away. */
export function readViewFilters(filters: Record<string, unknown>): EventSearch {
  const read = readEventSearch(filters)
  return Object.fromEntries(FILTER_KEYS.map((key) => [key, read[key]]))
}

/** `event ASC` as the column and its direction. */
export function readOrder(order: readonly string[] | null | undefined): { column: string; ascending: boolean } | null {
  const [, column, direction] = /^([\s\S]+?)(?:\s+(ASC|DESC))?$/i.exec(order?.[0]?.trim() ?? '') ?? []
  return column === undefined ? null : { column, ascending: direction?.toUpperCase() !== 'DESC' }
}
