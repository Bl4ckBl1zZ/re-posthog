import type { PropertyFilter } from '@/components/property-filter'
import { isColumns, isFilters } from '@/features/events/event-search'
import { searchFlag, searchJson, searchText } from '@/lib/search'

/** What a list of persons or groups has in the address of its page. */
export interface PeopleSearch {
  q?: string | undefined
  filters?: PropertyFilter[] | undefined
  /** HogQL, with a title after `--`. */
  columns?: string[] | undefined
  sort?: string | undefined
  ascending?: boolean | undefined
  /** Id of the saved view that was picked. */
  view?: string | undefined
}

export const readPeopleSearch = (search: Record<string, unknown>): PeopleSearch => ({
  q: searchText(search.q),
  filters: searchJson(search.filters, isFilters),
  columns: searchJson(search.columns, isColumns),
  sort: searchText(search.sort),
  ascending: searchFlag(search.ascending),
  view: searchText(search.view),
})

export const PEOPLE_KEYS = ['q', 'filters', 'columns', 'sort', 'ascending', 'view'] as const satisfies readonly (keyof PeopleSearch)[]
