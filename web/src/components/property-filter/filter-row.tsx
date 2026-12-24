import { TextArea } from '../field'
import { Select } from '../select'
import type { Accept } from '../taxonomic/groups'
import { usePropertyDefinitions } from './api'
import { type CohortFilter, type FilterType, isEditable, operatorOf, type OtherFilter, type PropertyFilter, withOperator } from './filter'
import { KeyPicker } from './key-picker'
import { OPERATORS, operatorsOf, type PropertyKind, type PropertyOperator } from './operators'
import { ValueEditor } from './value-editor'

interface FilterRowProps {
  teamId: number
  types: readonly FilterType[]
  filter: PropertyFilter
  onChange: (filter: PropertyFilter) => void
  eventNames?: readonly string[] | undefined
  accept?: Accept | undefined
}

/** Whether `FilterRow` has boxes for it. Others can only be shown, as text. */
export const canEdit = (filter: PropertyFilter, types: readonly FilterType[]) => isEditable(filter) || (filter.type === 'hogql' && types.includes('hogql'))

/** Filters of insights look at events, so pages and screens make sense there. A flag or a cohort knows nothing of them. */
export const hasShortcuts = (types: readonly FilterType[]) => types.includes('event') && types.includes('feature')

/** The boxes of one condition: property, comparison and value. */
export function FilterRow({ filter, onChange, ...props }: FilterRowProps) {
  if (isEditable(filter)) return <PropertyRow {...props} filter={filter} onChange={onChange} />
  return (
    <div className="min-w-0 flex-1">
      <TextArea mono rows={2} aria-label="SQL expression" value={filter.key} onChange={(event) => onChange({ ...filter, key: event.target.value })} />
    </div>
  )
}

type Editable = Exclude<PropertyFilter, OtherFilter>

/** Finds the type of a property that is already picked, to offer fitting operators. */
function useKind(teamId: number, filter: Editable): PropertyKind | null {
  const type = filter.type === 'event' || filter.type === 'person' || filter.type === 'session' || filter.type === 'group' ? filter.type : null
  const group = filter.type === 'group' ? filter.group_type_index : null
  const found = usePropertyDefinitions(teamId, type ?? 'event', filter.key, group, type !== null)
  return type === null ? null : (found.data?.find((definition) => definition.name === filter.key)?.property_type ?? null)
}

function PropertyRow({ teamId, types, filter: stored, onChange, eventNames, accept }: FilterRowProps & { filter: Editable }) {
  const filter = { ...stored, operator: operatorOf(stored) } as typeof stored
  const kind = useKind(teamId, filter)
  let operators: readonly PropertyOperator[] = operatorsOf(filter.type, filter.key, kind)
  // A saved filter can have an operator that no longer fits the property. Keep it.
  if (!operators.includes(filter.operator)) operators = [filter.operator, ...operators]
  return (
    // Wraps by itself: the same editor is as wide as a page, or in the narrow settings of an insight.
    <div className="flex min-w-0 flex-1 flex-wrap gap-1.5">
      <div className="max-w-56 min-w-0 flex-[1_1_8rem]">
        <KeyPicker teamId={teamId} types={types} filter={filter} onPick={onChange} withShortcuts={hasShortcuts(types)} {...(eventNames && { eventNames })} {...(accept && { accept })} />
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
            eventNames={eventNames}
            onChange={(value) => onChange({ ...filter, value })}
          />
        </div>
      )}
    </div>
  )
}
