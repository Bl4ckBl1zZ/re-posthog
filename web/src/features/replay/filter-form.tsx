import { X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { EventPicker } from '@/components/series/event-picker'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { Checkbox } from '@/components/switch'

import { type Filters, MAX_PROPERTIES } from './filters'

const toText = (value: number | undefined) => (value === undefined ? '' : String(value))
const toNumber = (value: string) => (value.trim() === '' ? undefined : Number(value))
const toSearch = (value: string) => value.trim() || undefined

const TYPES = ['event', 'person', 'session', 'group', 'cohort'] as const

/** All filters but the dates. They count once they are applied. */
export function FilterForm({ filters, onApply }: { filters: Filters; onApply: (filters: Partial<Filters>) => void }) {
  const teamId = useTeamId()
  const [events, setEvents] = useState(filters.events ?? [])
  const [properties, setProperties] = useState(filters.properties ?? [])
  const [withoutTests, setWithoutTests] = useState(filters.withoutTests ?? false)
  const [active, setActive] = useState(filters.active ?? false)
  const [errors, setErrors] = useState(filters.errors ?? false)
  const [text, setText] = useState({
    min: toText(filters.min),
    max: toText(filters.max),
    console: filters.console ?? '',
    person: filters.person ?? '',
    distinct_id: filters.distinct_id ?? '',
    url: filters.url ?? '',
  })
  const field = (name: keyof typeof text) => ({
    value: text[name],
    onValueChange: (value: string) => setText((before) => ({ ...before, [name]: value })),
  })
  const apply = () => {
    const done = properties.filter(isComplete)
    onApply({
      min: toNumber(text.min),
      max: toNumber(text.max),
      active: active || undefined,
      errors: errors || undefined,
      events: events.length > 0 ? events : undefined,
      console: toSearch(text.console),
      person: toSearch(text.person),
      distinct_id: toSearch(text.distinct_id),
      url: toSearch(text.url),
      properties: done.length > 0 ? done.slice(0, MAX_PROPERTIES) : undefined,
      withoutTests: withoutTests || undefined,
    })
  }
  return (
    <section aria-label="Filters" className="mb-3 rounded-lg border border-line bg-surface p-4">
      <Form onSubmit={apply}>
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
          <TextField label="At least (seconds)" type="number" min={0} step="any" {...field('min')} />
          <TextField label="At most (seconds)" type="number" min={0} step="any" {...field('max')} />
          <TextField label="Distinct ID" autoComplete="off" {...field('distinct_id')} />
          <TextField label="Person UUID" autoComplete="off" {...field('person')} />
          <TextField label="First page contains" autoComplete="off" {...field('url')} />
          <TextField label="Console contains" autoComplete="off" {...field('console')} />
          <Field label="With all of these events">
            {events.map((name) => (
              <span key={name} className="flex items-center justify-between rounded-md bg-sunken pl-2">
                <span className="truncate">{name}</span>
                <IconButton
                  size="sm"
                  label={`Remove ${name}`}
                  icon={<X size={14} aria-hidden />}
                  onClick={() => setEvents(events.filter((item) => item !== name))}
                />
              </span>
            ))}
            {events.length < 10 && (
              <EventPicker
                key={events.length}
                teamId={teamId}
                aria-label="Add an event"
                value={null}
                onlyNamed
                onlyEvents
                onChange={(entity) => {
                  const name = entity.type === 'event' ? entity.event : null
                  if (name !== null && !events.includes(name)) setEvents([...events, name])
                }}
              />
            )}
          </Field>
          <div className="flex flex-col justify-end gap-2">
            <Checkbox label="Count only active time" checked={active} onChange={setActive} />
            <Checkbox label="With console errors" checked={errors} onChange={setErrors} />
            <Checkbox label="Leave out internal and test users" checked={withoutTests} onChange={setWithoutTests} />
          </div>
        </div>
        {/* Not a field: its label would become the name of every box in it. */}
        <div role="group" aria-labelledby="replay-properties" className="flex flex-col gap-1">
          <span id="replay-properties" className="font-medium">
            Properties and cohorts
          </span>
          <PropertyFilterEditor
            teamId={teamId}
            types={TYPES}
            filters={properties}
            onChange={setProperties}
            addLabel="Add a property or cohort"
          />
          <p className="text-xs text-muted">
            There is an event in the session for each of them. One that excludes, such as “is not”, fits if no event has it.
          </p>
        </div>
        <div>
          <Button type="submit" variant="primary">
            Apply filters
          </Button>
        </div>
      </Form>
    </section>
  )
}
