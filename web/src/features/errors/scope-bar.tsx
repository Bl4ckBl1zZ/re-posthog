import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { DateRangePicker } from '@/components/date-range-picker'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Switch } from '@/components/switch'

import type { Scope } from './api'

interface ScopeSearch {
  date_from?: string | undefined
  date_to?: string | undefined
  filters?: PropertyFilter[] | undefined
  external?: boolean | undefined
}

const DEFAULT_FROM = '-7d'

export const rangeOf = (search: ScopeSearch) => ({
  date_from: search.date_from ?? DEFAULT_FROM,
  date_to: search.date_to ?? null,
})

export const scopeOf = (search: ScopeSearch): Scope => ({
  date_range: rangeOf(search),
  filters: (search.filters ?? []).filter(isComplete),
  filter_test_accounts: search.external ?? false,
})

interface ScopeBarProps {
  search: ScopeSearch
  onChange: (change: ScopeSearch) => void
  children?: ReactNode
}

/** Date range and filters of both the list and one issue. */
export function ScopeBar({ search, onChange, children }: ScopeBarProps) {
  const teamId = useTeamId()
  return (
    <div className="mb-4 flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <DateRangePicker
          value={rangeOf(search)}
          onChange={({ date_from, date_to }) =>
            onChange({ date_from: date_from ?? undefined, date_to: date_to ?? undefined })
          }
        />
        {children}
        <Switch
          label="Leave out internal and test users"
          checked={search.external ?? false}
          onChange={(external) => onChange({ external: external || undefined })}
        />
      </div>
      <PropertyFilterEditor
        teamId={teamId}
        filters={search.filters ?? []}
        onChange={(filters) => onChange({ filters: filters.length > 0 ? filters : undefined })}
      />
    </div>
  )
}
