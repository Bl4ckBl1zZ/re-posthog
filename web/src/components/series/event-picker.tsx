import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { Combobox, type ComboboxOption } from '../combobox'
import { useActionChoices, useEventChoices } from './api'

export type Entity = { type: 'event'; event: string | null } | { type: 'action'; id: number; name: string }

interface EventPickerProps {
  teamId: number
  value: Entity | null
  onChange: (entity: Entity) => void
  /** Leaves out "All events". */
  onlyNamed?: boolean
  /** Only events, for places that cannot use actions. */
  onlyEvents?: boolean
  'aria-label'?: string
  defaultOpen?: boolean
}

const ALL_EVENTS = 'all'
const toValue = (entity: Entity) =>
  entity.type === 'action' ? `action:${entity.id}` : entity.event === null ? ALL_EVENTS : `event:${entity.event}`
const toLabel = (entity: Entity) => (entity.type === 'action' ? entity.name : (entity.event ?? 'All events'))

/** Finds an event or an action by name. */
export function EventPicker({
  teamId,
  value,
  onChange,
  onlyNamed = false,
  onlyEvents = false,
  'aria-label': label = 'Event or action',
  defaultOpen = false,
}: EventPickerProps) {
  const [search, setSearch] = useState('')
  const settled = useSettled(search.trim())
  const events = useEventChoices(teamId, settled)
  const actions = useActionChoices(teamId, settled, !onlyEvents)

  const choices = new Map<string, { option: ComboboxOption; entity: Entity }>()
  const add = (group: string, entity: Entity, description?: string) => {
    const key = toValue(entity)
    choices.set(key, {
      entity,
      option: { value: key, label: toLabel(entity), group, ...(description && { description }) },
    })
  }
  if (!onlyNamed) add('', { type: 'event', event: null })
  if (!onlyEvents) for (const { id, name } of actions.data ?? []) add('Actions', { type: 'action', id, name })
  for (const { name } of events.data ?? []) add('Events', { type: 'event', event: name })
  // Events that are planned have no definition yet, but can be written.
  const typed = search.trim()
  if (typed !== '' && settled === typed && events.isSuccess && !events.isPlaceholderData && !choices.has(`event:${typed}`)) {
    add('Not seen yet', { type: 'event', event: typed }, 'Use this name')
  }
  const failed = events.error ?? actions.error
  return (
    <Combobox
      aria-label={label}
      placeholder={label}
      searchPlaceholder={onlyEvents ? 'Search events' : 'Search events and actions'}
      options={[...choices.values()].map(({ option }) => option)}
      value={value && toValue(value)}
      {...(value && { valueLabel: toLabel(value) })}
      onChange={(key) => {
        const choice = choices.get(key)
        if (choice) onChange(choice.entity)
      }}
      onSearch={setSearch}
      loading={events.isLoading || actions.isLoading}
      {...(failed && { empty: failed.message })}
      defaultOpen={defaultOpen}
    />
  )
}
