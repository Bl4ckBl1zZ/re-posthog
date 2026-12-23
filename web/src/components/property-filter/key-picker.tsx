import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { Combobox, type ComboboxOption } from '../combobox'
import {
  type GroupType,
  type PropertyDefinition,
  useCohortChoices,
  useFlagChoices,
  useGroupTypes,
  usePropertyDefinitions,
} from './api'
import type { FilterType, OtherFilter, PropertyFilter } from './filter'
import type { PropertyKind, PropertyOperator } from './operators'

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
  /** What it is for, where that is not a filter. */
  label?: string
  placeholder?: string
  /** Only properties with numbers, and those of which nobody knows. */
  onlyNumbers?: boolean
}

/** One list of everything that can be filtered by, grouped by where it comes from. */
export function KeyPicker({
  teamId,
  types,
  filter,
  onPick,
  defaultOpen = false,
  label = 'Property',
  placeholder = 'Property or cohort',
  onlyNumbers = false,
}: KeyPickerProps) {
  const [search, setSearch] = useState('')
  const deferred = useSettled(search.trim())
  const has = (type: FilterType) => types.includes(type)
  const events = usePropertyDefinitions(teamId, 'event', deferred, null, has('event'))
  const persons = usePropertyDefinitions(teamId, 'person', deferred, null, has('person'))
  const sessions = usePropertyDefinitions(teamId, 'session', deferred, null, has('session'))
  const groupTypes = useGroupTypes(teamId)
  const cohorts = useCohortChoices(teamId, deferred, has('cohort'))
  const flags = useFlagChoices(teamId, deferred, has('flag'))
  const groups = has('group') ? (groupTypes.data ?? []) : []

  const choices = new Map<string, { option: ComboboxOption; filter: PropertyFilter }>()
  const add = (value: string, group: string, label: string, next: PropertyFilter) =>
    choices.set(value, { option: { value, label, group }, filter: next })
  const fits = ({ property_type: kind }: PropertyDefinition) => !onlyNumbers || kind === null || kind === 'Numeric'
  const operator = (definition: PropertyDefinition) =>
    definition.property_type ? DEFAULT_OPERATOR[definition.property_type] : 'exact'

  if (has('event')) {
    for (const item of (events.data ?? []).filter(fits)) {
      const next = { type: 'event', key: item.name, operator: operator(item) } as const
      add(`event:${item.name}`, 'Event properties', item.name, next)
    }
  }
  if (has('person')) {
    for (const item of (persons.data ?? []).filter(fits)) {
      const next = { type: 'person', key: item.name, operator: operator(item) } as const
      add(`person:${item.name}`, 'Person properties', item.name, next)
    }
  }
  if (has('session')) {
    for (const item of (sessions.data ?? []).filter(fits)) {
      const next = { type: 'session', key: item.name, operator: operator(item) } as const
      add(`session:${item.name}`, 'Session properties', item.name, next)
    }
  }
  // Up to 5 kinds of group exist per project. Their properties load side by side.
  const groupChoices = useGroupChoices(teamId, groups.map((group) => group.group_type_index), deferred)
  for (const group of groups) {
    const title = `${group.name_singular ?? group.group_type} properties`
    for (const item of (groupChoices.get(group.group_type_index) ?? []).filter(fits)) {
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
  const loading = [events, persons, sessions, cohorts, flags].some((query) => query.isLoading) || groupTypes.isLoading
  return (
    <Combobox
      aria-label={origin === '' ? label : `${label} of ${origin.toLowerCase()}`}
      icon={origin !== '' && <span className="text-xs text-muted">{origin}</span>}
      placeholder={placeholder}
      searchPlaceholder={has('cohort') ? 'Search properties and cohorts' : 'Search properties'}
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
  if (filter.type !== 'group') return { event: 'Event', person: 'Person', session: 'Session', cohort: 'Cohort', flag: 'Flag' }[filter.type]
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
