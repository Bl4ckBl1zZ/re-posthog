import type { PropertyFilter } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

export type Goal = { customEventName: string } | { actionId: number; name: string }

export const COMPARISONS = ['previous', 'year', 'none'] as const
export type Comparison = (typeof COMPARISONS)[number]

/** What the pages show, all of it in the address. */
export interface WebSearch {
  from?: string | undefined
  to?: string | undefined
  compare?: Comparison | undefined
  filters?: PropertyFilter[] | undefined
  goal?: Goal | undefined
  /** Whether paths are shown with the replacements of the project. On if missing. */
  clean?: boolean | undefined
  /** Leaves out the team's own people. The usual of the project if missing. */
  external?: boolean | undefined
  /** The open tabs of the panels. */
  pages?: string | undefined
  sources?: string | undefined
  devices?: string | undefined
  places?: string | undefined
}

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'key' in item && 'type' in item)

const isGoal = (value: unknown): value is Goal => {
  if (typeof value !== 'object' || value === null) return false
  if ('customEventName' in value) return typeof value.customEventName === 'string'
  return 'actionId' in value && typeof value.actionId === 'number' && 'name' in value && typeof value.name === 'string'
}

export const readSearch = (search: Record<string, unknown>): WebSearch => ({
  from: searchText(search.from),
  to: searchText(search.to),
  compare: searchOneOf(search.compare, COMPARISONS),
  filters: searchJson(search.filters, isFilters),
  goal: searchJson(search.goal, isGoal),
  clean: searchFlag(search.clean),
  external: searchFlag(search.external),
  pages: searchText(search.pages),
  sources: searchText(search.sources),
  devices: searchText(search.devices),
  places: searchText(search.places),
})

export const rangeOf = ({ from, to }: WebSearch): DateRange => ({ date_from: from ?? '-7d', date_to: to ?? null })
