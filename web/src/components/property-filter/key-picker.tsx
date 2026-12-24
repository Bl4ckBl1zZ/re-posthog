import { propertyLabel } from '@/lib/labels'

import { PickerButton } from '../taxonomic/button'
import { type Accept, filterOf, groupsOf, itemOf, type TaxonomicItem, toTest, withShortcutGroups } from '../taxonomic/groups'
import { TaxonomicPanel } from '../taxonomic/panel'
import { PickerPopover } from '../taxonomic-picker'
import { type GroupType, useGroupTypes } from './api'
import type { FilterType, OtherFilter, PropertyFilter } from './filter'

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
  /** Properties that these events never had are left out, until someone asks for them. */
  eventNames?: readonly string[]
  /** Also offers addresses of pages, screens and email addresses, which give a filter that has its value already. */
  withShortcuts?: boolean
  /** Leaves out what cannot be used here. */
  accept?: Accept
}

const isNumber = ({ propertyType }: TaxonomicItem) => !propertyType || propertyType === 'Numeric' || propertyType === 'Duration'

/** The property of a filter, and a picker for another one. */
export function KeyPicker({
  teamId,
  types,
  filter,
  onPick,
  defaultOpen = false,
  label = 'Property',
  placeholder = 'Property or cohort',
  onlyNumbers = false,
  eventNames,
  withShortcuts = false,
  accept,
}: KeyPickerProps) {
  const groupTypes = useGroupTypes(teamId)
  const isFine = toTest(accept)
  const origin = filter ? originOf(filter, groupTypes.data ?? []) : ''
  return (
    <PickerPopover
      label={label}
      defaultOpen={defaultOpen}
      trigger={
        <PickerButton
          aria-label={origin === '' ? label : `${label} of ${origin.toLowerCase()}`}
          icon={origin !== '' && <span className="text-xs text-muted">{origin}</span>}
          placeholder={placeholder}
        >
          {filter && toLabel(filter)}
        </PickerButton>
      }
    >
      {(close, input) => (
        <TaxonomicPanel
          teamId={teamId}
          groups={withShortcuts ? withShortcutGroups(groupsOf(types)) : groupsOf(types)}
          value={filter ? (itemOf(filter) ?? undefined) : undefined}
          inputRef={input}
          {...(eventNames && { eventNames })}
          accept={(item) => isFine(item) && (!onlyNumbers || isNumber(item))}
          onPick={({ item }) => {
            close()
            const next = filterOf(item)
            if (next) onPick(next)
          }}
        />
      )}
    </PickerPopover>
  )
}

const ORIGINS: Record<Exclude<FilterType, 'group'>, string> = {
  event: 'Event',
  person: 'Person',
  session: 'Session',
  cohort: 'Cohort',
  flag: 'Flag',
  feature: 'Flag',
  element: 'Element',
  event_metadata: 'Event',
  recording: 'Replay',
  log_entry: 'Console',
  hogql: 'SQL',
}

/** Different things can have a property with the same name. */
export function originOf(filter: PropertyFilter, groups: readonly GroupType[]): string {
  if (filter.type === 'person_metadata') return 'Person'
  if (filter.type !== 'group') return ORIGINS[filter.type]
  const group = groups.find(({ group_type_index }) => group_type_index === filter.group_type_index)
  return group ? (group.name_singular ?? group.group_type) : 'Group'
}

function toLabel(filter: Exclude<PropertyFilter, OtherFilter>): string {
  if (filter.type === 'cohort') return filter.cohort_name ?? `Cohort ${filter.value}`
  if (filter.type === 'flag') return filter.label ?? `Flag ${filter.key}`
  return propertyLabel(filter.key, filter.type)
}
