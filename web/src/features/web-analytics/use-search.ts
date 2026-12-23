import { useNavigate, useSearch } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import type { PropertyFilter } from '@/components/property-filter'

import type { WebSearch } from './search'

export interface WebState {
  search: WebSearch
  change: (part: Partial<WebSearch>) => void
  /** Adds conditions, in place of those on the same properties. */
  drill: (filters: PropertyFilter[]) => void
}

export function useWebState(): WebState {
  const { team } = useCurrentProject()
  const inAddress = useSearch({ from: '/signed-in/project/$teamId/web' })
  const search = { ...inAddress, external: inAddress.external ?? team.test_account_filters_default_checked }
  const navigate = useNavigate()
  const change = (part: Partial<WebSearch>) =>
    void navigate({ to: '.', search: (before) => ({ ...before, ...part }), replace: true })
  return {
    search,
    change,
    drill: (filters) => {
      const isSame = (one: PropertyFilter) => filters.some(({ type, key }) => one.type === type && one.key === key)
      change({ filters: [...(search.filters ?? []).filter((one) => !isSame(one)), ...filters] })
    },
  }
}
