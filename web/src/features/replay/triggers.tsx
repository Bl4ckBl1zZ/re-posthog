import { X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field, TextArea, TextField } from '@/components/field'
import { Panel } from '@/components/page'
import { useFlagChoices } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { useSettled } from '@/lib/use-settled'

import type { TriggerGroup } from './api'
import { badPattern, type Values } from './settings'

interface TriggersProps {
  values: Values
  edit: (next: Partial<Values>) => void
  disabled: boolean
}

/** When a recording starts, and where there is none. */
export function Triggers({ values, edit, disabled }: TriggersProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const { events, flag, groups } = values
  const lines = (name: 'triggerUrls' | 'blockedUrls') => {
    const bad = badPattern(values[name])
    return {
      field: { error: bad === undefined ? undefined : `This is not a regular expression: ${bad}` },
      area: { value: values[name], onChange: ({ target }: { target: { value: string } }) => edit({ [name]: target.value }), disabled },
    }
  }
  const start = lines('triggerUrls')
  const blocked = lines('blockedUrls')
  return (
    <Panel
      title="When recording starts"
      description="Without any of these, a recording starts with the visit. With them, the browser keeps the last minute or so, and sends it once a trigger is met."
    >
      <div className="flex flex-col gap-4">
        {groups && <Groups groups={groups} disabled={disabled} onRemove={() => edit({ groups: null })} />}
        <Field
          label="On these pages"
          hint="One regular expression per line, searched in the whole address, such as /checkout."
          {...start.field}
        >
          <TextArea mono rows={3} {...start.area} />
        </Field>
        <Field label="After one of these events">
          {events.map((name) => (
            <span key={name} className="flex items-center justify-between rounded-md bg-sunken pl-2">
              <span className="truncate">{name}</span>
              {!disabled && (
                <IconButton
                  size="sm"
                  label={`Remove ${name}`}
                  icon={<X size={14} aria-hidden />}
                  onClick={() => edit({ events: events.filter((item) => item !== name) })}
                />
              )}
            </span>
          ))}
          {!disabled && (
            <EventPicker
              key={events.length}
              teamId={teamId}
              aria-label="Add an event"
              value={null}
              onlyNamed
              onlyEvents
              onChange={(entity) => {
                const name = entity.type === 'event' ? entity.event : null
                if (name !== null && !events.includes(name)) edit({ events: [...events, name] })
              }}
            />
          )}
        </Field>
        <Field label="For people with this feature flag" hint="A flag that is off or deleted stops this trigger.">
          <div className="flex gap-1.5">
            <div className="min-w-0 flex-1">
              <Combobox
                options={(flags.data ?? []).map(({ id, key }) => ({ value: String(id), label: key }))}
                value={flag === null ? null : String(flag.id)}
                {...(flag && { valueLabel: flag.key })}
                onSearch={setSearch}
                loading={flags.isFetching}
                placeholder="No flag"
                disabled={disabled}
                onChange={(value) => {
                  const next = flags.data?.find(({ id }) => String(id) === value)
                  if (next) edit({ flag: { id: next.id, key: next.key } })
                }}
              />
            </div>
            {flag !== null && !disabled && (
              <IconButton label="Remove the flag" icon={<X size={14} aria-hidden />} onClick={() => edit({ flag: null })} />
            )}
          </div>
        </Field>
        {flag !== null && (
          <TextField
            label="Only this variant of the flag"
            hint="Empty for every variant."
            autoComplete="off"
            value={flag.variant ?? ''}
            onValueChange={(variant) => edit({ flag: { id: flag.id, key: flag.key, ...(variant.trim() !== '' && { variant: variant.trim() }) } })}
            disabled={disabled}
          />
        )}
        <Field label="Of page, event, flag and share of sessions" hint="It counts what is set above.">
          <Select
            options={[
              { value: 'all', label: 'All must fit' },
              { value: 'any', label: 'One is enough' },
            ]}
            value={values.match}
            onChange={(match) => edit({ match })}
            disabled={disabled}
          />
        </Field>
        <Field label="Never on these pages" hint="Recording pauses there. One regular expression per line." {...blocked.field}>
          <TextArea mono rows={3} {...blocked.area} />
        </Field>
      </div>
    </Panel>
  )
}

const names = (list: unknown[]) =>
  list.map((item) => (typeof item === 'object' && item !== null && 'name' in item ? String(item.name) : String(item))).join(', ')

const flagName = (flag: unknown) => (typeof flag === 'object' && flag !== null && 'key' in flag ? String(flag.key) : String(flag))

function describe({ name, id, sampleRate = 1, minDurationMs = 0, conditions = {} }: TriggerGroup): string {
  const { events = [], urls = [], flag, matchType } = conditions
  const parts = [
    ...(urls.length > 0 ? [`pages ${urls.map(({ url }) => url).join(', ')}`] : []),
    ...(events.length > 0 ? [`events ${names(events)}`] : []),
    ...(flag == null || flag === '' ? [] : [`flag ${flagName(flag)}`]),
  ]
  const when = parts.length === 0 ? 'every session' : parts.join(matchType === 'any' ? ' or ' : ' and ')
  const least = minDurationMs > 0 ? `, from ${minDurationMs / 1000} s` : ''
  return `${name || id || 'Group'}: ${Math.round(sampleRate * 10_000) / 100} % of ${when}${least}`
}

/** PostHog's newer way. There is no editor for it, but it decides what is recorded, so it is never hidden. */
function Groups({ groups, disabled, onRemove }: { groups: TriggerGroup[]; disabled: boolean; onRemove: () => void }) {
  return (
    <Banner tone="warning">
      <p>
        This project has trigger groups from PostHog. Current SDKs only look at these, and not at the triggers below, the share of sessions
        or the shortest session. They cannot be changed here, only removed.
      </p>
      <ul className="my-1 list-disc pl-5">
        {groups.map((group, index) => (
          <li key={index} className="wrap-anywhere">
            {describe(group)}
          </li>
        ))}
      </ul>
      {!disabled && (
        <Button size="sm" onClick={onRemove}>
          Remove the groups
        </Button>
      )}
    </Banner>
  )
}
