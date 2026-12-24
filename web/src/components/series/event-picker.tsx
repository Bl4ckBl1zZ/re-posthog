import { eventLabel } from '@/lib/labels'

import type { PropertyFilter } from '../property-filter/filter'
import { PickerButton } from '../taxonomic/button'
import { type Entry, entryId, filterOf, type TaxonomicGroup, type TaxonomicItem } from '../taxonomic/groups'
import { TaxonomicPanel } from '../taxonomic/panel'
import { PickerPopover } from '../taxonomic-picker'

export type Entity =
  | {
      type: 'event'
      event: string | null
      /** Only with `withShortcuts`: the filter that makes the event the chosen page, screen or click. */
      properties?: PropertyFilter[]
    }
  | { type: 'action'; id: number; name: string }

interface EventPickerProps {
  teamId: number
  value: Entity | null
  onChange: (entity: Entity) => void
  /** Leaves out "All events". */
  onlyNamed?: boolean
  /** Only events, for places that cannot use actions. */
  onlyEvents?: boolean
  /** Also offers addresses of pages, screens and clicked texts. For places that keep `properties`. */
  withShortcuts?: boolean
  'aria-label'?: string
  defaultOpen?: boolean
}

/** No event has an empty name, so this one stands for all. */
const ALL: TaxonomicItem = { group: 'events', name: '', value: '' }
const ALL_EVENTS: Entry = { id: entryId(ALL), item: ALL, label: 'All events' }
const typedName = (name: string): Entry => ({ id: `custom ${name}`, item: { group: 'events', name, value: name }, label: name })

const toLabel = (entity: Entity) =>
  entity.type === 'action' ? entity.name : entity.event === null ? 'All events' : eventLabel(entity.event)
const toItem = (entity: Entity): TaxonomicItem =>
  entity.type === 'action'
    ? { group: 'actions', name: entity.name, value: entity.id }
    : { group: 'events', name: entity.event ?? '', value: entity.event ?? '' }

/** The event that a page, a screen or a clicked text belongs to. */
const EVENT_OF: Partial<Record<TaxonomicGroup, string>> = { page_urls: '$pageview', screens: '$screen', autocapture_texts: '$autocapture' }

function toEntity(item: TaxonomicItem): Entity {
  if (item.group === 'actions') return { type: 'action', id: Number(item.value), name: item.name }
  const event = EVENT_OF[item.group]
  const filter = event === undefined ? null : filterOf(item)
  if (event !== undefined && filter) return { type: 'event', event, properties: [filter] }
  return { type: 'event', event: item.name === '' ? null : item.name }
}

/** Finds an event or an action by name. */
export function EventPicker({
  teamId,
  value,
  onChange,
  onlyNamed = false,
  onlyEvents = false,
  withShortcuts = false,
  'aria-label': label = 'Event or action',
  defaultOpen = false,
}: EventPickerProps) {
  const groups: TaxonomicGroup[] = [
    'events',
    ...(onlyEvents ? [] : (['actions'] as const)),
    ...(withShortcuts ? (['page_urls', 'screens', 'autocapture_texts'] as const) : []),
  ]
  return (
    <PickerPopover label={label} defaultOpen={defaultOpen} trigger={<PickerButton aria-label={label} placeholder={label}>{value && toLabel(value)}</PickerButton>}>
      {(close, input) => (
        <TaxonomicPanel
          teamId={teamId}
          groups={groups}
          value={value ? toItem(value) : undefined}
          placeholder={onlyEvents ? 'Search events' : 'Search events and actions'}
          inputRef={input}
          // Events that are planned have no definition yet, but can be written.
          custom={typedName}
          {...(!onlyNamed && { top: [ALL_EVENTS] })}
          onPick={({ item }) => {
            close()
            onChange(toEntity(item))
          }}
        />
      )}
    </PickerPopover>
  )
}
