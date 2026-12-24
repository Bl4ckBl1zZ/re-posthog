import { useEffect, useRef, useState } from 'react'

import type { PropertyFilter } from '@/components/property-filter'
import { isColumns, isFilters } from '@/features/events/event-search'
import { searchFlag, searchJson, searchText } from '@/lib/search'
import { useSettled } from '@/lib/use-settled'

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

/** The text of a box, which goes to `write` once people stop typing, and follows changes from elsewhere. */
export function useSearchText(value: string, write: (text: string) => void): [string, (text: string) => void] {
  const [text, setText] = useState(value)
  const settled = useSettled(text.trim())
  const known = useRef(value)
  const latest = useRef(write)
  useEffect(() => {
    latest.current = write
  })
  useEffect(() => {
    if (settled === known.current) return
    known.current = settled
    latest.current(settled)
  }, [settled])
  useEffect(() => {
    // A view, a link or the back button.
    if (value === known.current) return
    known.current = value
    setText(value)
  }, [value])
  return [text, setText]
}
