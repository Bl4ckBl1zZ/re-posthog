import { Filter, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '../button'
import { describeFilter, type FilterType, type PropertyFilter } from './filter'
import { canEdit, FilterRow, hasShortcuts } from './filter-row'
import { KeyPicker } from './key-picker'

export { describeFilter, type FilterType, isComplete, type PropertyFilter } from './filter'

const DEFAULT_TYPES: readonly FilterType[] = ['event', 'person', 'group', 'cohort']
/** Everything that filters of insights can use, in the order of the picker. */
export const INSIGHT_TYPES: readonly FilterType[] = ['event', 'person', 'feature', 'event_metadata', 'group', 'cohort', 'element', 'session', 'hogql']

interface PropertyFilterEditorProps {
  teamId: number
  filters: readonly PropertyFilter[]
  onChange: (filters: PropertyFilter[]) => void
  /** What people can filter by. Feature flags, for example, cannot see events. */
  types?: readonly FilterType[]
  addLabel?: string
  /** Whether all conditions must be true, or one of them. */
  join?: 'AND' | 'OR'
  /** Properties that these events never had are left out, until someone asks for them. */
  eventNames?: readonly string[]
}

/** Edits a list of conditions. Rows can be unfinished: see `isComplete`. */
export function PropertyFilterEditor({
  teamId,
  filters,
  onChange,
  types = DEFAULT_TYPES,
  addLabel = 'Add filter',
  join = 'AND',
  eventNames,
}: PropertyFilterEditorProps) {
  const [adding, setAdding] = useState(false)
  const replace = (index: number, next: PropertyFilter) => onChange(filters.with(index, next))
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      {filters.length > 0 && (
        <ul className="flex w-full flex-col gap-2">
          {filters.map((filter, index) => (
            <li
              key={index}
              aria-label={describeFilter(filter)}
              className="flex w-full items-start gap-1.5"
            >
              <span className="flex h-8 w-10 shrink-0 items-center text-xs text-muted">
                {index === 0 ? 'Where' : join.toLowerCase()}
              </span>
              {canEdit(filter, types) ? (
                <FilterRow teamId={teamId} types={types} filter={filter} onChange={(next) => replace(index, next)} eventNames={eventNames} />
              ) : (
                <span className="flex min-h-8 min-w-0 flex-1 items-center rounded-md bg-sunken px-2.5 font-mono text-xs wrap-anywhere">
                  {describeFilter(filter)}
                </span>
              )}
              <IconButton
                label={`Remove filter ${index + 1}`}
                icon={<X size={14} aria-hidden />}
                onClick={() => onChange(filters.toSpliced(index, 1))}
              />
            </li>
          ))}
        </ul>
      )}
      {adding ? (
        <div className="w-full max-w-72">
          <KeyPicker
            teamId={teamId}
            types={types}
            filter={null}
            defaultOpen
            withShortcuts={hasShortcuts(types)}
            {...(eventNames && { eventNames })}
            onPick={(filter) => {
              onChange([...filters, filter])
              setAdding(false)
            }}
          />
        </div>
      ) : (
        <Button
          size="sm"
          variant="ghost"
          icon={filters.length === 0 ? <Filter size={14} aria-hidden /> : <Plus size={14} aria-hidden />}
          onClick={() => setAdding(true)}
        >
          {addLabel}
        </Button>
      )}
    </div>
  )
}
