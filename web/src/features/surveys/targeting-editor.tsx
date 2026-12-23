import { Plus, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { PropertyFilterEditor } from '@/components/property-filter'
import { useFlagChoices } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { Checkbox, Switch } from '@/components/switch'
import { useSettled } from '@/lib/use-settled'

import type { Conditions, Draft, FlagOfSurvey, TargetGroup } from './model'

interface EditorProps {
  teamId: number
  draft: Draft
  onEdit: (change: Partial<Draft>) => void
}

const URL_MATCHES = [
  { value: 'icontains', label: 'contains' },
  { value: 'not_icontains', label: 'does not contain' },
  { value: 'exact', label: 'is' },
  { value: 'is_not', label: 'is not' },
  { value: 'regex', label: 'matches the pattern' },
  { value: 'not_regex', label: 'does not match the pattern' },
]
const DEVICES = ['Desktop', 'Mobile', 'Tablet']
const PERSON_FILTERS = ['person', 'cohort'] as const

/** An empty box is no number. */
const toCount = (text: string) => (/^\d{1,9}$/.test(text) ? Number(text) : null)

interface CountProps {
  label: string
  hint?: string
  value: number | null | undefined
  onChange: (value: number | null) => void
}

export function CountField({ label, hint, value, onChange }: CountProps) {
  return (
    <TextField
      label={label}
      {...(hint !== undefined && { hint })}
      inputMode="numeric"
      value={value === null || value === undefined ? '' : String(value)}
      onValueChange={(text) => onChange(toCount(text))}
    />
  )
}

/** Where, when and to whom a survey shows. */
export function TargetingEditor({ teamId, draft, onEdit, linkedFlag }: EditorProps & { linkedFlag: FlagOfSurvey | null }) {
  const { conditions } = draft
  const edit = (change: Partial<Conditions>) => onEdit({ conditions: { ...conditions, ...change } })
  const devices = conditions.deviceTypes ?? []
  return (
    <div className="flex flex-col gap-5">
      <Field label="Page address" hint="Empty shows it on every page.">
        <div className="grid gap-2 sm:grid-cols-[auto_1fr]">
          <Select
            aria-label="Compare the address"
            options={URL_MATCHES}
            value={conditions.urlMatchType ?? 'icontains'}
            onChange={(urlMatchType) => edit({ urlMatchType })}
          />
          <Input
            value={conditions.url ?? ''}
            placeholder="/pricing"
            onValueChange={(url) => edit({ url, urlMatchType: conditions.urlMatchType ?? 'icontains' })}
          />
        </div>
      </Field>
      <TextField
        label="Only if the page has this element"
        hint="A CSS selector, such as .checkout or #upgrade."
        mono
        value={conditions.selector ?? ''}
        onValueChange={(selector) => edit({ selector })}
      />
      <fieldset>
        <legend className="mb-2 font-medium">Devices</legend>
        <div className="flex flex-wrap gap-x-5 gap-y-2">
          {DEVICES.map((device) => (
            <Checkbox
              key={device}
              label={device}
              checked={devices.length === 0 || devices.includes(device)}
              onChange={(checked) => {
                const before = devices.length === 0 ? DEVICES : devices
                const next = DEVICES.filter((other) => (other === device ? checked : before.includes(other)))
                // None is the same as all.
                edit({ deviceTypes: next.length === DEVICES.length ? [] : next, deviceTypesMatchType: 'exact' })
              }}
            />
          ))}
        </div>
      </fieldset>
      <Triggers teamId={teamId} conditions={conditions} onChange={edit} />
      <CountField
        label="Days since the last survey"
        hint="People who saw any survey in this time do not see this one. Empty is no wait."
        value={conditions.seenSurveyWaitPeriodInDays}
        onChange={(days) => edit({ seenSurveyWaitPeriodInDays: days })}
      />
      <LinkedFlag teamId={teamId} draft={draft} onEdit={onEdit} saved={linkedFlag} />
      <TargetGroups teamId={teamId} draft={draft} onEdit={onEdit} />
    </div>
  )
}

function Triggers({
  teamId,
  conditions,
  onChange,
}: {
  teamId: number
  conditions: Conditions
  onChange: (change: Partial<Conditions>) => void
}) {
  const events = conditions.events?.values ?? []
  const actions = conditions.actions?.values ?? []
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 font-medium">After an event or action</legend>
      <p className="text-xs text-muted">
        With several, one of them is enough. Without any, it shows as soon as the page fits.
      </p>
      <ul className="flex flex-col gap-1.5">
        {events.map(({ name }, index) => (
          <Trigger
            key={`event ${name}`}
            name={name}
            onRemove={() => onChange({ events: { ...conditions.events, values: events.toSpliced(index, 1) } })}
          />
        ))}
        {actions.map(({ id, name }, index) => (
          <Trigger
            key={`action ${id}`}
            name={name ?? `Action ${id}`}
            onRemove={() => onChange({ actions: { values: actions.toSpliced(index, 1) } })}
          />
        ))}
      </ul>
      <div className="w-full max-w-72">
        <EventPicker
          teamId={teamId}
          value={null}
          onlyNamed
          aria-label="Add an event or action"
          onChange={(entity) => {
            if (entity.type === 'action') {
              if (actions.some(({ id }) => id === entity.id)) return
              onChange({ actions: { values: [...actions, { id: entity.id, name: entity.name }] } })
            } else if (entity.event !== null && !events.some(({ name }) => name === entity.event)) {
              onChange({ events: { ...conditions.events, values: [...events, { name: entity.event }] } })
            }
          }}
        />
      </div>
      {events.length > 0 && (
        <Switch
          label="Show it again each time the event happens"
          checked={conditions.events?.repeatedActivation ?? false}
          onChange={(repeatedActivation) => onChange({ events: { values: events, repeatedActivation } })}
        />
      )}
    </fieldset>
  )
}

function Trigger({ name, onRemove }: { name: string; onRemove: () => void }) {
  return (
    <li className="flex items-center justify-between gap-2 rounded-md bg-sunken py-0.5 pl-2.5">
      <span className="min-w-0 truncate">{name}</span>
      <IconButton size="sm" label={`Remove ${name}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />
    </li>
  )
}

function LinkedFlag({ teamId, draft, onEdit, saved }: EditorProps & { saved: FlagOfSurvey | null }) {
  const [search, setSearch] = useState('')
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const id = draft.linked_flag_id
  const options = (flags.data ?? []).map((flag) => ({ value: String(flag.id), label: flag.key }))
  const variants = saved?.id === id ? (saved?.filters.multivariate?.variants ?? []) : []
  const { linkedFlagVariant, ...conditions } = draft.conditions
  return (
    <div className="flex flex-col gap-3">
      <Field label="Only for people with this feature flag">
        <div className="flex gap-1.5">
          <div className="min-w-0 flex-1">
            <Combobox
              options={options}
              value={id === null ? null : String(id)}
              {...(saved && saved.id === id && { valueLabel: saved.key })}
              onSearch={setSearch}
              loading={flags.isFetching}
              placeholder="Any"
              onChange={(value) => onEdit({ linked_flag_id: Number(value), conditions })}
            />
          </div>
          {id !== null && (
            <IconButton
              label="Remove the flag"
              icon={<X size={14} aria-hidden />}
              onClick={() => onEdit({ linked_flag_id: null, conditions })}
            />
          )}
        </div>
      </Field>
      {variants.length > 0 && (
        <Field label="Variant">
          <Select
            options={[{ value: 'any', label: 'Any' }, ...variants.map(({ key }) => ({ value: key, label: key }))]}
            value={linkedFlagVariant ?? 'any'}
            onChange={(variant) => onEdit({ conditions: { ...conditions, linkedFlagVariant: variant } })}
          />
        </Field>
      )}
    </div>
  )
}

function TargetGroups({ teamId, draft, onEdit }: EditorProps) {
  const groups = draft.targeting?.groups ?? []
  const change = (next: TargetGroup[]) =>
    onEdit({ targeting: next.length === 0 ? null : { ...draft.targeting, groups: next } })
  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="mb-1 font-medium">People</legend>
      {groups.length === 0 && <p className="text-xs text-muted">Everybody can see it.</p>}
      {groups.map((group, index) => (
        <div key={index} className="flex flex-col gap-3 rounded-md border border-line p-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-muted">{index === 0 ? 'People who match' : 'Or people who match'}</span>
            <IconButton
              size="sm"
              label={`Remove group ${index + 1}`}
              icon={<Trash2 size={14} aria-hidden />}
              onClick={() => change(groups.toSpliced(index, 1))}
            />
          </div>
          <PropertyFilterEditor
            teamId={teamId}
            types={PERSON_FILTERS}
            filters={group.properties ?? []}
            onChange={(properties) => change(groups.with(index, { ...group, properties }))}
          />
          <CountField
            label="Percentage of them"
            value={group.rollout_percentage ?? 100}
            onChange={(percentage) =>
              change(groups.with(index, { ...group, rollout_percentage: Math.min(percentage ?? 0, 100) }))
            }
          />
        </div>
      ))}
      <div>
        <Button
          size="sm"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => change([...groups, { properties: [], rollout_percentage: 100 }])}
        >
          {groups.length === 0 ? 'Limit to some people' : 'Add group'}
        </Button>
      </div>
    </fieldset>
  )
}
