import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { Checkbox, Switch } from '@/components/switch'

import type { DestinationFilters } from './api'

/** Without rows that are not finished. */
export const completeFilters = (filters: DestinationFilters): DestinationFilters => ({
  ...filters,
  properties: (filters.properties ?? []).filter(isComplete),
})

/** The server sends these itself. They have no person. */
const ISSUE_EVENTS: readonly (readonly [id: string, label: string])[] = [
  ['$error_tracking_issue_created', 'New error'],
  ['$error_tracking_issue_reopened', 'An error is back'],
  ['$error_tracking_issue_spiking', 'Many more errors than usual'],
]
const isIssueEvent = (id: string | null) => ISSUE_EVENTS.some(([name]) => name === id)

/** Whether nothing but events of error tracking is sent. */
export const isOnlyIssues = ({ events = [], actions = [] }: DestinationFilters) =>
  events.length > 0 && actions.length === 0 && events.every(({ id }) => isIssueEvent(id))

interface FiltersEditorProps {
  teamId: number
  filters: DestinationFilters
  onChange: (filters: DestinationFilters) => void
}

/** Which events are sent. Conditions that were saved for a single event are kept. */
export function FiltersEditor({ teamId, filters, onChange }: FiltersEditorProps) {
  const [adding, setAdding] = useState(false)
  const events = filters.events ?? []
  const actions = filters.actions ?? []
  const add = (entity: Entity) => {
    setAdding(false)
    if (entity.type === 'action') {
      if (actions.some((action) => action.id === entity.id)) return
      onChange({ ...filters, actions: [...actions, { id: entity.id, name: entity.name, type: 'actions' }] })
    } else if (!events.some((event) => event.id === entity.event)) {
      onChange({
        ...filters,
        events: [...events, { id: entity.event, name: entity.event ?? 'All events', type: 'events' }],
      })
    }
  }
  const chosen = [
    ...events.flatMap((event, index) =>
      isIssueEvent(event.id)
        ? []
        : {
            key: `event ${String(event.id)}`,
            name: event.id ?? 'All events',
            note: event.properties?.length ? 'with conditions of its own' : null,
            remove: () => onChange({ ...filters, events: events.toSpliced(index, 1) }),
          },
    ),
    ...actions.map((action, index) => ({
      key: `action ${action.id}`,
      name: action.name ?? `Action ${action.id}`,
      note: 'action',
      remove: () => onChange({ ...filters, actions: actions.toSpliced(index, 1) }),
    })),
  ]
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col items-start gap-2">
        <h3 className="font-medium">Events</h3>
        {events.length + actions.length === 0 && !adding && (
          <p className="text-muted">Every event is sent. Pick some to send only those.</p>
        )}
        {chosen.length > 0 && (
          <ul aria-label="Events that are sent" className="flex flex-wrap gap-2">
            {chosen.map(({ key, name, note, remove }) => (
              <li key={key} className="flex min-w-0 items-center gap-1 rounded-md border border-line pl-2">
                <span className="truncate">{name}</span>
                {note !== null && <span className="text-xs text-muted">{note}</span>}
                <IconButton label={`Remove ${name}`} icon={<X size={14} aria-hidden />} onClick={remove} size="sm" />
              </li>
            ))}
          </ul>
        )}
        {adding ? (
          <div className="w-full max-w-sm">
            <EventPicker teamId={teamId} value={null} onChange={add} onlyNamed defaultOpen />
          </div>
        ) : (
          <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
            Add event
          </Button>
        )}
      </div>
      <div role="group" aria-label="From error tracking" className="flex flex-col gap-2">
        <h3 className="font-medium">From error tracking</h3>
        {ISSUE_EVENTS.map(([id, label]) => (
          <Checkbox
            key={id}
            label={label}
            checked={events.some((event) => event.id === id)}
            onChange={(checked) =>
              onChange({
                ...filters,
                events: checked
                  ? [...events, { id, name: id, type: 'events' }]
                  : events.filter((event) => event.id !== id),
              })
            }
          />
        ))}
        <p className="text-xs text-muted">
          Sent only if ticked here. They have no person, so conditions on persons do not match them.
        </p>
      </div>
      <div className="flex flex-col gap-2">
        <h3 className="font-medium">Conditions</h3>
        <PropertyFilterEditor
          teamId={teamId}
          filters={filters.properties ?? []}
          onChange={(properties) => onChange({ ...filters, properties })}
          types={['event', 'person', 'cohort']}
          addLabel="Add condition"
        />
      </div>
      <Switch
        label="Leave out internal and test users"
        hint="With the filters from the settings of the project."
        checked={filters.filter_test_accounts ?? false}
        onChange={(checked) => onChange({ ...filters, filter_test_accounts: checked })}
      />
    </div>
  )
}
