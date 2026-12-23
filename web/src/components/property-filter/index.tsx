import { Filter, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '../button'
import { Select } from '../select'
import { usePropertyDefinitions } from './api'
import {
  type CohortFilter,
  describeFilter,
  type FilterType,
  isEditable,
  operatorOf,
  type OtherFilter,
  type PropertyFilter,
  withOperator,
} from './filter'
import { KeyPicker } from './key-picker'
import { OPERATORS, operatorsFor, type PropertyKind, type PropertyOperator } from './operators'
import { ValueEditor } from './value-editor'

export { describeFilter, type FilterType, isComplete, type PropertyFilter } from './filter'

const DEFAULT_TYPES: readonly FilterType[] = ['event', 'person', 'group', 'cohort']

interface PropertyFilterEditorProps {
  teamId: number
  filters: readonly PropertyFilter[]
  onChange: (filters: PropertyFilter[]) => void
  /** What people can filter by. Feature flags, for example, cannot see events. */
  types?: readonly FilterType[]
  addLabel?: string
  /** Whether all conditions must be true, or one of them. */
  join?: 'AND' | 'OR'
}

/** Edits a list of conditions. Rows can be unfinished: see `isComplete`. */
export function PropertyFilterEditor({
  teamId,
  filters,
  onChange,
  types = DEFAULT_TYPES,
  addLabel = 'Add filter',
  join = 'AND',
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
              {isEditable(filter) ? (
                <FilterRow teamId={teamId} types={types} filter={filter} onChange={(next) => replace(index, next)} />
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

interface FilterRowProps {
  teamId: number
  types: readonly FilterType[]
  filter: Exclude<PropertyFilter, OtherFilter>
  onChange: (filter: PropertyFilter) => void
}

/** Finds the type of a property that is already picked, to offer fitting operators. */
function useKind(teamId: number, filter: FilterRowProps['filter']): PropertyKind | null {
  const type = filter.type === 'cohort' || filter.type === 'flag' ? null : filter.type
  const group = filter.type === 'group' ? filter.group_type_index : null
  const found = usePropertyDefinitions(teamId, type ?? 'event', filter.key, group, type !== null)
  return found.data?.find((definition) => definition.name === filter.key)?.property_type ?? null
}

function FilterRow({ teamId, types, filter: stored, onChange }: FilterRowProps) {
  const filter = { ...stored, operator: operatorOf(stored) } as typeof stored
  const kind = useKind(teamId, filter)
  let operators: readonly PropertyOperator[]
  if (filter.type === 'cohort') operators = ['in', 'not_in']
  else if (filter.type === 'flag') operators = ['flag_evaluates_to']
  else operators = operatorsFor(kind, filter.key)
  // A saved filter can have an operator that no longer fits the property. Keep it.
  if (!operators.includes(filter.operator)) operators = [filter.operator, ...operators]
  return (
    // Wraps by itself: the same editor is as wide as a page, or in the narrow settings of an insight.
    <div className="flex min-w-0 flex-1 flex-wrap gap-1.5">
      <div className="max-w-56 min-w-0 flex-[1_1_8rem]">
        <KeyPicker teamId={teamId} types={types} filter={filter} onPick={onChange} />
      </div>
      <Select
        aria-label="Condition"
        inline
        options={operators.map((value) => ({ value, label: OPERATORS[value].label }))}
        value={filter.operator}
        onChange={(operator) =>
          onChange(
            filter.type === 'cohort'
              ? { ...filter, operator: operator as CohortFilter['operator'] }
              : withOperator(filter, operator),
          )
        }
      />
      {filter.type !== 'cohort' && (
        <div className="max-w-96 min-w-0 flex-[2_1_8rem] empty:hidden">
          <ValueEditor
            // Boxes keep half-typed text. Another property or kind of value starts empty.
            key={`${filter.type} ${filter.key} ${OPERATORS[filter.operator].input}`}
            teamId={teamId}
            filter={filter}
            kind={kind}
            onChange={(value) => onChange({ ...filter, value })}
          />
        </div>
      )}
    </div>
  )
}
