import { Filter, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { Button, IconButton } from '../button'
import { Combobox, type ComboboxOption } from '../combobox'
import { Select } from '../select'
import {
  type GroupType,
  type PropertyDefinition,
  useCohortChoices,
  useFlagChoices,
  useGroupTypes,
  usePropertyDefinitions,
} from './api'
import {
  type CohortFilter,
  describeFilter,
  type FilterType,
  isEditable,
  type OtherFilter,
  type PropertyFilter,
  withOperator,
} from './filter'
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
}

/** Edits a list of conditions that must all be true. Rows can be unfinished: see `isComplete`. */
export function PropertyFilterEditor({
  teamId,
  filters,
  onChange,
  types = DEFAULT_TYPES,
  addLabel = 'Add filter',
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
                {index === 0 ? 'Where' : 'and'}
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

function FilterRow({ teamId, types, filter, onChange }: FilterRowProps) {
  const kind = useKind(teamId, filter)
  let operators: readonly PropertyOperator[]
  if (filter.type === 'cohort') operators = ['in', 'not_in']
  else if (filter.type === 'flag') operators = ['flag_evaluates_to']
  else operators = operatorsFor(kind, filter.key)
  // A saved filter can have an operator that no longer fits the property. Keep it.
  if (!operators.includes(filter.operator)) operators = [filter.operator, ...operators]
  return (
    <div className="grid min-w-0 flex-1 gap-1.5 sm:grid-cols-[minmax(8rem,14rem)_auto_minmax(8rem,24rem)]">
      <KeyPicker teamId={teamId} types={types} filter={filter} onPick={onChange} />
      <Select
        aria-label="Condition"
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
        <ValueEditor
          // Boxes keep half-typed text. Another property or kind of value starts empty.
          key={`${filter.type} ${filter.key} ${OPERATORS[filter.operator].input}`}
          teamId={teamId}
          filter={filter}
          kind={kind}
          onChange={(value) => onChange({ ...filter, value })}
        />
      )}
    </div>
  )
}

const DEFAULT_OPERATOR: Record<PropertyKind, PropertyOperator> = {
  String: 'exact',
  Numeric: 'exact',
  Boolean: 'exact',
  DateTime: 'is_date_after',
  Duration: 'gt',
}

interface KeyPickerProps {
  teamId: number
  types: readonly FilterType[]
  filter: Exclude<PropertyFilter, OtherFilter> | null
  onPick: (filter: PropertyFilter) => void
  defaultOpen?: boolean
}

/** One list of everything that can be filtered by, grouped by where it comes from. */
function KeyPicker({ teamId, types, filter, onPick, defaultOpen = false }: KeyPickerProps) {
  const [search, setSearch] = useState('')
  const deferred = useSettled(search.trim())
  const has = (type: FilterType) => types.includes(type)
  const events = usePropertyDefinitions(teamId, 'event', deferred, null, has('event'))
  const persons = usePropertyDefinitions(teamId, 'person', deferred, null, has('person'))
  const groupTypes = useGroupTypes(teamId)
  const cohorts = useCohortChoices(teamId, deferred, has('cohort'))
  const flags = useFlagChoices(teamId, deferred, has('flag'))
  const groups = has('group') ? (groupTypes.data ?? []) : []

  const choices = new Map<string, { option: ComboboxOption; filter: PropertyFilter }>()
  const add = (value: string, group: string, label: string, next: PropertyFilter) =>
    choices.set(value, { option: { value, label, group }, filter: next })
  const operator = (definition: PropertyDefinition) =>
    definition.property_type ? DEFAULT_OPERATOR[definition.property_type] : 'exact'

  if (has('event')) {
    for (const item of events.data ?? []) {
      const next = { type: 'event', key: item.name, operator: operator(item) } as const
      add(`event:${item.name}`, 'Event properties', item.name, next)
    }
  }
  if (has('person')) {
    for (const item of persons.data ?? []) {
      const next = { type: 'person', key: item.name, operator: operator(item) } as const
      add(`person:${item.name}`, 'Person properties', item.name, next)
    }
  }
  // Up to 5 kinds of group exist per project. Their properties load side by side.
  const groupChoices = useGroupChoices(teamId, groups.map((group) => group.group_type_index), deferred)
  for (const group of groups) {
    const title = `${group.name_singular ?? group.group_type} properties`
    for (const item of groupChoices.get(group.group_type_index) ?? []) {
      const next = {
        type: 'group',
        key: item.name,
        operator: operator(item),
        group_type_index: group.group_type_index,
      } as const
      add(`group${group.group_type_index}:${item.name}`, title.charAt(0).toUpperCase() + title.slice(1), item.name, next)
    }
  }
  if (has('cohort')) {
    for (const cohort of cohorts.data ?? []) {
      add(`cohort:${cohort.id}`, 'Cohorts', cohort.name, {
        type: 'cohort',
        key: 'id',
        value: cohort.id,
        operator: 'in',
        cohort_name: cohort.name,
      })
    }
  }
  if (has('flag')) {
    for (const flag of flags.data ?? []) {
      add(`flag:${flag.id}`, 'Feature flags', flag.key, {
        type: 'flag',
        key: String(flag.id),
        label: flag.key,
        operator: 'flag_evaluates_to',
        value: true,
      })
    }
  }

  const origin = filter ? originOf(filter, groups) : ''
  const loading = [events, persons, cohorts, flags].some((query) => query.isLoading) || groupTypes.isLoading
  return (
    <Combobox
      aria-label={origin === '' ? 'Property' : `Property of ${origin.toLowerCase()}`}
      icon={origin !== '' && <span className="text-xs text-muted">{origin}</span>}
      placeholder="Property or cohort"
      searchPlaceholder="Search properties and cohorts"
      options={[...choices.values()].map(({ option }) => option)}
      value={filter ? toValue(filter) : null}
      {...(filter && { valueLabel: toLabel(filter) })}
      onChange={(value) => {
        const choice = choices.get(value)
        if (choice) onPick(choice.filter)
      }}
      onSearch={setSearch}
      loading={loading}
      defaultOpen={defaultOpen}
    />
  )
}

/** Different things can have a property with the same name. */
function originOf(filter: Exclude<PropertyFilter, OtherFilter>, groups: GroupType[]): string {
  if (filter.type !== 'group') return { event: 'Event', person: 'Person', cohort: 'Cohort', flag: 'Flag' }[filter.type]
  const group = groups.find(({ group_type_index }) => group_type_index === filter.group_type_index)
  return group ? (group.name_singular ?? group.group_type) : 'Group'
}

/** Hooks cannot run in a loop, so all 5 possible kinds are asked, and unused ones do nothing. */
function useGroupChoices(teamId: number, indexes: number[], search: string) {
  const has = (index: number) => indexes.includes(index)
  const all = [
    usePropertyDefinitions(teamId, 'group', search, 0, has(0)),
    usePropertyDefinitions(teamId, 'group', search, 1, has(1)),
    usePropertyDefinitions(teamId, 'group', search, 2, has(2)),
    usePropertyDefinitions(teamId, 'group', search, 3, has(3)),
    usePropertyDefinitions(teamId, 'group', search, 4, has(4)),
  ]
  return new Map(all.map((query, index) => [index, query.data]))
}

function toValue(filter: Exclude<PropertyFilter, OtherFilter>): string {
  if (filter.type === 'cohort') return `cohort:${filter.value}`
  if (filter.type === 'group') return `group${filter.group_type_index}:${filter.key}`
  return `${filter.type}:${filter.key}`
}

function toLabel(filter: Exclude<PropertyFilter, OtherFilter>): string {
  if (filter.type === 'cohort') return filter.cohort_name ?? `Cohort ${filter.value}`
  if (filter.type === 'flag') return filter.label ?? `Flag ${filter.key}`
  return filter.key
}
