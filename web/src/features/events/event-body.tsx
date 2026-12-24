import type { ReactNode } from 'react'
import { useState } from 'react'

import { CodeBlock, CopyButton } from '@/components/code-block'
import type { PropertyFilter } from '@/components/property-filter'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { readExceptions, StackTrace } from '@/features/errors/stack'
import { JsonView } from '@/features/persons/json-view'
import { PersonName } from '@/features/persons/person-card'
import { PropertiesTable } from '@/features/persons/properties-table'
import { formatDateTime } from '@/lib/format'

import { type EventKey, type EventPerson, type FullEvent, useFullEvent } from './explore'

type OnFilter = ((filter: PropertyFilter) => void) | undefined

interface EventBodyProps {
  teamId: number
  timezone: string
  eventKey: EventKey
  onFilter?: OnFilter
  /** Also shows whose event it is. */
  withPerson?: boolean
}

/** All about one event. It is fetched when it is opened. */
export function EventBody({ teamId, timezone, eventKey, onFilter, withPerson = false }: EventBodyProps) {
  const { data, error, refetch } = useFullEvent(teamId, eventKey)
  if (error) return <ErrorState error={error} onRetry={() => void refetch()} />
  if (data === undefined) return <LoadingState label="Loading event…" />
  if (data === null) return <EmptyState title="This event was not found">It may have been deleted.</EmptyState>
  return <EventTabs event={data.event} person={withPerson ? data.person : undefined} timezone={timezone} onFilter={onFilter} />
}

/** The value that flags had, and what a library says about them. */
const isOfFlags = (key: string) => key.startsWith('$feature/') || key === '$active_feature_flags' || key === '$feature_flag_payloads'
const isOfError = (key: string) => key.startsWith('$exception_')
const pick = (properties: Record<string, unknown>, fits: (key: string) => boolean) => Object.fromEntries(Object.entries(properties).filter(([key]) => fits(key)))
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

interface EventTabsProps {
  event: FullEvent
  /** Undefined leaves the tab out, null says that there is none. */
  person?: EventPerson | null | undefined
  timezone: string
  onFilter?: OnFilter
}

/** The parts of an event, each with a tab. Only those that the event has. */
export function EventTabs({ event, person, timezone, onFilter }: EventTabsProps) {
  const { properties } = event
  const isException = event.event === '$exception'
  const [view, setView] = useState<string>(isException ? 'error' : 'properties')
  const flags = pick(properties, isOfFlags)
  const set = isRecord(properties.$set) ? properties.$set : {}
  const setOnce = isRecord(properties.$set_once) ? properties.$set_once : {}
  const survey = event.event.startsWith('survey ') ? pick(properties, (key) => key.startsWith('$survey')) : {}
  const conversation = pick(properties, (key) => ['$ai_input', '$ai_output', '$ai_output_choices', '$ai_input_state', '$ai_output_state', '$ai_error'].includes(key))
  const plain = pick(properties, (key) => !isOfFlags(key) && !(isException && isOfError(key)) && key !== '$set' && key !== '$set_once' && !Object.hasOwn(survey, key) && !Object.hasOwn(conversation, key))
  const filterBy = (type: 'event' | 'person') => onFilter && ((key: string, value: string | number | boolean) => onFilter({ type, key, operator: 'exact', value: [value] }))
  const table = (label: string, values: Record<string, unknown>, type: 'event' | 'person' = 'event') => (
    <PropertiesTable embedded label={label} kind={type} event={event.event} properties={values} onFilter={filterBy(type)} />
  )
  const has = (values: object) => Object.keys(values).length > 0
  const tabs: { value: string; label: string; content: ReactNode }[] = [
    ...(isException ? [{ value: 'error', label: 'Exception', content: <StackTrace exceptions={readExceptions(properties)} /> }] : []),
    ...(has(conversation)
      ? [
          {
            value: 'conversation',
            label: 'Conversation',
            content: (
              <div className="flex flex-col gap-1 p-4">
                {Object.entries(conversation).map(([key, value]) => (
                  <JsonView key={key} name={key} value={value} open />
                ))}
              </div>
            ),
          },
        ]
      : []),
    ...(has(survey) ? [{ value: 'survey', label: 'Survey', content: table('Answers of the survey', survey) }] : []),
    { value: 'properties', label: 'Properties', content: table('Properties of the event', plain) },
    { value: 'metadata', label: 'Metadata', content: <Metadata event={event} timezone={timezone} /> },
    ...(person !== undefined ? [{ value: 'person', label: 'Person', content: <Person person={person} event={event} timezone={timezone} onFilter={filterBy('person')} /> }] : []),
    ...(has(flags) ? [{ value: 'flags', label: 'Flags', content: table('Feature flags of the event', flags) }] : []),
    ...(has(set) ? [{ value: 'set', label: '$set properties', content: table('Properties that the event sets', set, 'person') }] : []),
    ...(has(setOnce) ? [{ value: 'set_once', label: '$set_once properties', content: table('Properties that the event sets once', setOnce, 'person') }] : []),
    {
      value: 'raw',
      label: 'Raw',
      content: (
        <div className="max-h-96 overflow-auto p-3">
          <CodeBlock code={JSON.stringify(event, null, 2)} label="Event" />
        </div>
      ),
    },
  ]
  return <Tabs label="Event" value={tabs.some(({ value }) => value === view) ? view : 'properties'} onChange={setView} tabs={tabs} />
}

function Metadata({ event, timezone }: { event: FullEvent; timezone: string }) {
  return (
    <div className="p-4">
      <p className="mb-2 text-muted">These are part of every event, next to its properties.</p>
      <Facts
        facts={[
          ['Event name', event.event],
          ['Event ID', event.uuid],
          ['Distinct ID', event.distinct_id],
          ['Timestamp', formatDateTime(event.timestamp, timezone)],
          ['Received', formatDateTime(event.created_at, timezone)],
          ...(event.elements_chain ? ([['Element', event.elements_chain.split(';')[0] ?? '']] as const) : []),
        ]}
      />
    </div>
  )
}

function Person({ person, event, timezone, onFilter }: { person: EventPerson | null; event: FullEvent; timezone: string; onFilter: ((key: string, value: string | number | boolean) => void) | undefined }) {
  if (!person) return <EmptyState title="No person">This event was sent without a person.</EmptyState>
  return (
    <div className="flex flex-col gap-3">
      <div className="px-4 pt-3">
        <Facts
          facts={[
            ['Person', <PersonName key="name" person={{ distinctId: event.distinct_id, properties: person.properties, ...(person.uuid !== null && { id: person.uuid }) }} />],
            ['Distinct ID', event.distinct_id],
            ...(person.created_at ? ([['First seen', formatDateTime(person.created_at, timezone)]] as const) : []),
          ]}
        />
      </div>
      <PropertiesTable embedded label="Properties of the person" kind="person" properties={person.properties} onFilter={onFilter} />
    </div>
  )
}

function Facts({ facts }: { facts: readonly (readonly [name: string, value: ReactNode])[] }) {
  return (
    <dl className="grid grid-cols-[7rem_1fr] items-center gap-y-1">
      {facts.map(([name, value]) => (
        <div key={name} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd className="flex min-w-0 items-center gap-1 font-mono text-xs leading-5 wrap-anywhere">
            {value}
            {typeof value === 'string' && value !== '' && <CopyButton text={value} label={`Copy ${name}`} />}
          </dd>
        </div>
      ))}
    </dl>
  )
}
