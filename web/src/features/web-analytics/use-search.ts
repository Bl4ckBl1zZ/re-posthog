import { useNavigate, useSearch } from '@tanstack/react-router'

import type { WebSearch } from './search'
import { type Drill, isOn, toggleFilters } from './toggle'

export interface WebState {
  search: WebSearch
  /** Each change is a step that the Back button undoes. */
  change: (part: Partial<WebSearch>) => void
  /** Adds the value of a row to the filters, or takes it away. `next` is opened when it was added. */
  drill: (drill: Drill, next?: Partial<WebSearch>) => void
}

export function useWebState(): WebState {
  const search = useSearch({ from: '/signed-in/project/$teamId/web' })
  const navigate = useNavigate()
  const change = (part: Partial<WebSearch>) => void navigate({ to: '.', search: (before) => ({ ...before, ...part }) })
  return {
    search,
    change,
    drill: (drill, next = {}) => {
      const current = search.filters ?? []
      const isAdded = drill.filters.some((filter) => !isOn(current, filter))
      const filters = toggleFilters(current, drill)
      change({ filters: filters.length > 0 ? filters : undefined, ...(isAdded && next) })
    },
  }
}
