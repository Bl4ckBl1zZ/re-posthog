import { Funnel, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { FilterBar } from '@/components/filter-bar'
import { isComplete, type PropertyFilter } from '@/components/property-filter'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { Checkbox, Switch } from '@/components/switch'
import type { TaxonomicGroup } from '@/components/taxonomic-picker'
import { eventLabel } from '@/lib/labels'

import type { DestinationFilters } from './api'

/** Without rows that are not finished. */
export const completeFilters = (filters: DestinationFilters): DestinationFilters => ({
  ...filters,
  ...(filters.events && { events: filters.events.map(withCompleteOnes) }),
  ...(filters.actions && { actions: filters.actions.map(withCompleteOnes) }),
  properties: (filters.properties ?? []).filter(isComplete),
})

const withCompleteOnes = <Part extends { properties?: PropertyFilter[] }>(part: Part): Part =>
  part.properties ? { ...part, properties: part.properties.filter(isComplete) } : part

/** Properties of persons change, and the ones that count are those of the moment when the event came. */
export const usesPersons = ({ events = [], actions = [], properties = [] }: DestinationFilters) =>
  [properties, ...[...events, ...actions].map((part) => part.properties ?? [])].flat().some(({ type }) => type === 'person' || type === 'cohort')

/** The server sends these itself. They have no person. */
const ISSUE_EVENTS: readonly (readonly [id: string, label: string])[] = [
  ['$error_tracking_issue_created', 'New error'],
  ['$error_tracking_issue_reopened', 'An error is back'],
  ['$error_tracking_issue_spiking', 'Many more errors than usual'],
]
const isIssueEvent = (id: string | null) => ISSUE_EVENTS.some(([name]) => name === id)

/** Whether something of error tracking is sent. */
export const hasIssues = ({ events = [] }: DestinationFilters) => events.some(({ id }) => isIssueEvent(id))

/** What a matcher is called. */
export const nameOf = (id: string | null) => ISSUE_EVENTS.find(([name]) => name === id)?.[1] ?? (id === null ? 'All events' : eventLabel(id))

/** Whether nothing but events of error tracking is sent. */
export const isOnlyIssues = ({ events = [], actions = [] }: DestinationFilters) =>
  events.length > 0 && actions.length === 0 && events.every(({ id }) => isIssueEvent(id))

interface FiltersEditorProps {
  teamId: number
  filters: DestinationFilters
  onChange: (filters: DestinationFilters) => void
}

interface MatchersProps extends FiltersEditorProps {
  /** Name of the list. */
  label: string
  /** Without any. */
  empty: string
}

/** Events and actions, each with conditions of its own. */
export function Matchers({ teamId, filters, onChange, label, empty }: MatchersProps) {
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
  const chosen: { key: string; name: string; note: string | null; properties: PropertyFilter[]; change: (properties: PropertyFilter[]) => void; remove: () => void; events: string[] }[] = [
    ...events.flatMap((event, index) =>
      isIssueEvent(event.id)
        ? []
        : {
            key: `event ${String(event.id)}`,
            name: nameOf(event.id),
            note: null,
            properties: event.properties ?? [],
            events: event.id === null ? [] : [event.id],
            change: (properties: PropertyFilter[]) => onChange({ ...filters, events: events.with(index, { ...event, properties }) }),
            remove: () => onChange({ ...filters, events: events.toSpliced(index, 1) }),
          },
    ),
    ...actions.map((action, index) => ({
      key: `action ${action.id}`,
      name: action.name ?? `Action ${action.id}`,
      note: 'action',
      properties: action.properties ?? [],
      events: [],
      change: (properties: PropertyFilter[]) => onChange({ ...filters, actions: actions.with(index, { ...action, properties }) }),
      remove: () => onChange({ ...filters, actions: actions.toSpliced(index, 1) }),
    })),
  ]
  return (
    <div className="flex flex-col items-start gap-2">
      <h3 className="font-medium">Match events and actions</h3>
      {events.length + actions.length === 0 && !adding && <p className="text-muted">{empty}</p>}
      {chosen.length > 0 && (
        <ul aria-label={label} className="flex w-full flex-col gap-2">
          {chosen.map(({ key, ...one }) => (
            <Matcher key={key} teamId={teamId} {...one} />
          ))}
        </ul>
      )}
      {adding ? (
        <div className="w-full max-w-sm">
          <EventPicker teamId={teamId} value={null} onChange={add} onlyNamed defaultOpen />
        </div>
      ) : (
        <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
          Add event matcher
        </Button>
      )}
    </div>
  )
}

/** What the server itself says about errors. */
export function IssueEvents({ filters, onChange, hint }: Omit<FiltersEditorProps, 'teamId'> & { hint?: string }) {
  const events = filters.events ?? []
  return (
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
              events: checked ? [...events, { id, name: id, type: 'events' }] : events.filter((event) => event.id !== id),
            })
          }
        />
      ))}
      {hint !== undefined && <p className="text-xs text-muted">{hint}</p>}
    </div>
  )
}

/** Conditions that count for all events and actions. */
export function Conditions({ teamId, filters, onChange }: FiltersEditorProps) {
  return <FilterBar teamId={teamId} groups={GROUPS} filters={filters.properties ?? []} onChange={(properties) => onChange({ ...filters, properties })} />
}

/** Which events are sent. */
export function FiltersEditor({ teamId, filters, onChange }: FiltersEditorProps) {
  return (
    <div className="flex flex-col gap-4">
      <Switch
        label="Leave out internal and test users"
        hint="With the filters from the settings of the project."
        checked={filters.filter_test_accounts ?? false}
        onChange={(checked) => onChange({ ...filters, filter_test_accounts: checked })}
      />
      <Matchers teamId={teamId} filters={filters} onChange={onChange} label="Events that are sent" empty="Every event is sent. Pick some to send only those." />
      <IssueEvents filters={filters} onChange={onChange} hint="Sent only if ticked here. They have no person, so conditions on persons do not match them." />
      <div className="flex flex-col gap-2">
        <h3 className="font-medium">Filters</h3>
        <p className="text-muted">Only events that fit all of these are sent.</p>
        <Conditions teamId={teamId} filters={filters} onChange={onChange} />
        {usesPersons(filters) && (
          <Banner tone="warning">Persons are looked at as they were when the event came. What changes later counts only for later events.</Banner>
        )}
      </div>
    </div>
  )
}

const GROUPS: TaxonomicGroup[] = ['event_properties', 'person_properties', 'cohorts']

interface MatcherProps {
  teamId: number
  name: string
  note: string | null
  properties: PropertyFilter[]
  events: string[]
  change: (properties: PropertyFilter[]) => void
  remove: () => void
}

/** An event with conditions that count for it alone. */
function Matcher({ teamId, name, note, properties, events, change, remove }: MatcherProps) {
  const [open, setOpen] = useState(properties.length > 0)
  return (
    <li className="flex w-full min-w-0 flex-col gap-2 rounded-md border border-line px-2 py-1">
      <span className="flex w-full items-center gap-1">
        <span className="min-w-0 flex-1 truncate">
          {name} {note !== null && <span className="text-xs text-muted">{note}</span>}
        </span>
        <IconButton
          size="sm"
          label={open ? `Hide the conditions of ${name}` : `Conditions of ${name}`}
          aria-expanded={open}
          icon={<Funnel size={14} aria-hidden className={properties.length > 0 ? 'text-accent' : undefined} />}
          onClick={() => setOpen(!open)}
        />
        <IconButton size="sm" label={`Remove ${name}`} icon={<X size={14} aria-hidden />} onClick={remove} />
      </span>
      {open && (
        <div role="group" aria-label={`Conditions of ${name}`} className="pb-1">
          <FilterBar teamId={teamId} groups={GROUPS} eventNames={events} filters={properties} onChange={change} />
        </div>
      )}
    </li>
  )
}
