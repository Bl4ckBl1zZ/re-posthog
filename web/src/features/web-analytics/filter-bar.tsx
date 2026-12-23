import { Target, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { Checkbox } from '@/components/switch'

import { rangeOf, type Comparison } from './search'
import { useWebState } from './use-search'

const COMPARE: { value: Comparison; label: string }[] = [
  { value: 'previous', label: 'vs the period before' },
  { value: 'year', label: 'vs a year before' },
  { value: 'none', label: 'No comparison' },
]

/** Dates, comparison, goal and conditions for everything below. */
export function FilterBar({ parts = ['compare', 'goal'], children }: { parts?: ('compare' | 'goal')[]; children?: ReactNode }) {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const { goal, compare = 'previous' } = search
  const [picking, setPicking] = useState(false)
  return (
    <div className="mb-4 flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <DateRangePicker
          value={rangeOf(search)}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
        />
        {parts.includes('compare') && (
          <Select aria-label="Comparison" inline options={COMPARE} value={compare} onChange={(next) => change({ compare: next })} />
        )}
        {parts.includes('goal') &&
          (goal || picking ? (
            <span className="flex items-center gap-1">
              <EventPicker
                teamId={teamId}
                aria-label="Conversion goal"
                onlyNamed
                defaultOpen={picking}
                value={
                  !goal
                    ? null
                    : 'actionId' in goal
                      ? { type: 'action', id: goal.actionId, name: goal.name }
                      : { type: 'event', event: goal.customEventName }
                }
                onChange={(entity) => {
                  if (entity.type === 'action') change({ goal: { actionId: entity.id, name: entity.name } })
                  else if (entity.event !== null) change({ goal: { customEventName: entity.event } })
                }}
              />
              <IconButton
                label="Remove the conversion goal"
                icon={<X size={14} aria-hidden />}
                variant="ghost"
                onClick={() => {
                  setPicking(false)
                  change({ goal: undefined })
                }}
              />
            </span>
          ) : (
            <Button icon={<Target size={14} aria-hidden />} onClick={() => setPicking(true)}>
              Conversion goal
            </Button>
          ))}
        {children}
        <Checkbox label="Clean paths" checked={search.clean ?? true} onChange={(clean) => change({ clean })} />
        <Checkbox label="Leave out internal and test users" checked={search.external ?? false} onChange={(external) => change({ external })} />
      </div>
      <PropertyFilterEditor
        teamId={teamId}
        filters={search.filters ?? []}
        onChange={(filters) => change({ filters: filters.length > 0 ? filters : undefined })}
      />
    </div>
  )
}
