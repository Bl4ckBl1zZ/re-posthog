import { Filter } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { IconButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { Input } from '@/components/field'
import type { PropertyFilter } from '@/components/property-filter'
import { SidePanel } from '@/components/side-panel'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { formatDateTime } from '@/lib/format'

import { type EventKey, type EventPerson, type FullEvent, useFullEvent } from './explore'

interface EventDetailsProps {
  teamId: number
  timezone: string
  /** Which event is open. */
  eventKey: EventKey | null
  onClose: () => void
  onFilter: (filter: PropertyFilter) => void
}

type View = 'properties' | 'person' | 'json'

export function EventDetails({ teamId, timezone, eventKey, onClose, onFilter }: EventDetailsProps) {
  const { data, error, refetch } = useFullEvent(teamId, eventKey)
  const [view, setView] = useState<View>('properties')
  return (
    <SidePanel
      open={eventKey !== null}
      onClose={onClose}
      title={data?.event.event ?? 'Event'}
      description={eventKey && formatDateTime(eventKey.timestamp, timezone)}
      contentKey={eventKey?.uuid ?? ''}
      size="lg"
    >
      {error ? (
        <ErrorState error={error} onRetry={() => void refetch()} />
      ) : data === undefined ? (
        <LoadingState label="Loading event…" />
      ) : data === null ? (
        <EmptyState title="This event was not found">It may have been deleted.</EmptyState>
      ) : (
        <Tabs
          label="Event"
          value={view}
          onChange={setView}
          tabs={[
            { value: 'properties', label: 'Properties', content: <EventView event={data.event} timezone={timezone} onFilter={onFilter} /> },
            { value: 'person', label: 'Person', content: <PersonView person={data.person} event={data.event} timezone={timezone} onFilter={onFilter} /> },
            { value: 'json', label: 'JSON', content: <CodeBlock code={JSON.stringify(data.event, null, 2)} label="Event" /> },
          ]}
        />
      )}
    </SidePanel>
  )
}

interface ViewProps {
  timezone: string
  onFilter: (filter: PropertyFilter) => void
}

function EventView({ event, timezone, onFilter }: ViewProps & { event: FullEvent }) {
  return (
    <div className="flex flex-col gap-4">
      <Facts
        facts={[
          ['Distinct ID', event.distinct_id],
          ['UUID', event.uuid],
          ['Received', formatDateTime(event.created_at, timezone)],
          ...(event.elements_chain ? ([['Element', event.elements_chain.split(';')[0] ?? '']] as const) : []),
        ]}
      />
      <Properties properties={event.properties} label="Properties of the event" onFilter={(key, value) => onFilter({ type: 'event', key, operator: 'exact', value: [value] })} />
    </div>
  )
}

function PersonView({ person, event, timezone, onFilter }: ViewProps & { person: EventPerson | null; event: FullEvent }) {
  if (!person) return <EmptyState title="No person">This event was sent without a person.</EmptyState>
  return (
    <div className="flex flex-col gap-4">
      <Facts
        facts={[
          ['Person ID', person.uuid ?? ''],
          ['Distinct ID', event.distinct_id],
          ...(person.created_at ? ([['First seen', formatDateTime(person.created_at, timezone)]] as const) : []),
        ]}
      />
      <Properties properties={person.properties} label="Properties of the person" onFilter={(key, value) => onFilter({ type: 'person', key, operator: 'exact', value: [value] })} />
    </div>
  )
}

function Facts({ facts }: { facts: readonly (readonly [name: string, value: ReactNode])[] }) {
  return (
    <dl className="grid grid-cols-[6rem_1fr] gap-y-1">
      {facts.map(([name, value]) => (
        <div key={name} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd className="font-mono text-xs leading-5 wrap-anywhere">{value}</dd>
        </div>
      ))}
    </dl>
  )
}

interface PropertiesProps {
  properties: Record<string, unknown>
  label: string
  onFilter: (key: string, value: string | number | boolean) => void
}

/** Own properties first: those with a `$` are from the library and mostly the same. */
function Properties({ properties, label, onFilter }: PropertiesProps) {
  const [search, setSearch] = useState('')
  const text = search.trim().toLowerCase()
  const all = Object.entries(properties)
  const shown = all
    .map(([name, value]) => ({ name, value, text: typeof value === 'string' ? value : JSON.stringify(value) }))
    .filter((item) => item.name.toLowerCase().includes(text) || item.text.toLowerCase().includes(text))
    .sort((a, b) => Number(a.name.startsWith('$')) - Number(b.name.startsWith('$')) || a.name.localeCompare(b.name))
  if (all.length === 0) return <EmptyState title="No properties" />
  return (
    <div className="flex flex-col gap-2">
      <Input aria-label="Search properties" placeholder="Search names and values" value={search} onValueChange={setSearch} />
      <ul aria-label={label} className="divide-y divide-line">
        {shown.map(({ name, value, text: shownValue }) => (
          <li key={name} className="flex items-start gap-2 py-1.5">
            <div className="min-w-0 flex-1 sm:grid sm:grid-cols-[14rem_1fr] sm:gap-3">
              <div className="font-medium wrap-anywhere">{name}</div>
              <div className="max-h-40 overflow-y-auto font-mono text-xs leading-5 wrap-anywhere">{shownValue}</div>
            </div>
            {(typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean') && (
              <IconButton size="sm" label={`Only events with this ${name}`} icon={<Filter size={14} aria-hidden />} onClick={() => onFilter(name, value)} />
            )}
            <CopyButton text={shownValue} label={`Copy ${name}`} />
          </li>
        ))}
      </ul>
      {shown.length === 0 && <p className="text-muted">Nothing found.</p>}
    </div>
  )
}
