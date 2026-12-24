import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, Plus, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { PropertyFilterEditor } from '@/components/property-filter'
import { useFlagChoices } from '@/components/property-filter/api'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { Checkbox, Switch } from '@/components/switch'
import { plural } from '@/lib/format'
import { eventLabel, propertyLabel } from '@/lib/labels'
import { useSettled } from '@/lib/use-settled'

import { linkedFlagQuery } from './api'
import { conditionsOf } from './conditions'
import { CountField } from './count-field'
import type { PartProps } from './look-editor'
import { type Conditions, type EventTrigger, type FlagOfSurvey, type TargetGroup, TRIGGER_OPERATORS } from './model'

interface TargetingProps extends PartProps {
  /** The one that is saved with the survey. */
  linkedFlag: FlagOfSurvey | null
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

const useConditions = ({ draft, onEdit }: PartProps) => ({
  conditions: draft.conditions,
  edit: (change: Partial<Conditions>) => onEdit({ conditions: { ...draft.conditions, ...change } }),
})

/** Where, when and to whom a survey shows. */
export function TargetingEditor(props: TargetingProps) {
  const { draft, onEdit, linkedFlag } = props
  const [isOpen, setOpen] = useState(() => conditionsOf(draft, linkedFlag).length > 0)
  return (
    <div className="flex flex-col gap-5">
      <RadioGroup
        label="Who sees it"
        name="audience"
        value={isOpen ? 'some' : 'all'}
        onChange={(next) => {
          setOpen(next === 'some')
          if (next === 'all') {
            const { surveyPopupDelaySeconds: _, ...appearance } = draft.appearance
            onEdit({ conditions: {}, linked_flag_id: null, targeting: null, appearance })
          }
        }}
        options={[
          { value: 'all', label: 'Everybody', hint: 'On every page, as soon as it opens.' },
          { value: 'some', label: 'Only when all of these conditions fit' },
        ]}
      />
      {isOpen && (
        <>
          <LinkedFlag {...props} />
          <UrlField {...props} />
          <DeviceField {...props} />
          <SelectorField {...props} />
          <WaitField {...props} />
          <TargetGroups {...props} />
          <Triggers {...props} />
          <CancelEvents {...props} />
        </>
      )}
    </div>
  )
}

/** A pattern that browsers cannot read would never fit. */
export const isPattern = (text: string) => {
  try {
    new RegExp(text)
    return true
  } catch {
    return false
  }
}

export function UrlField(props: PartProps) {
  const { conditions, edit } = useConditions(props)
  const match = conditions.urlMatchType ?? 'icontains'
  const isWrong = match.endsWith('regex') && !isPattern(conditions.url ?? '')
  return (
    <div className="grid gap-2 sm:grid-cols-[auto_1fr]">
      {/* Beside the field and not in it, or its label would belong to both. */}
      <div className="sm:pt-6">
        <Select aria-label="Compare the address" options={URL_MATCHES} value={match} onChange={(urlMatchType) => edit({ urlMatchType })} />
      </div>
      <Field label="Page address" hint="Empty shows it on every page." error={isWrong ? 'This is no valid pattern, so it would never fit.' : undefined}>
        <Input value={conditions.url ?? ''} placeholder="/pricing" onValueChange={(url) => edit({ url, urlMatchType: match })} />
      </Field>
    </div>
  )
}

function SelectorField(props: PartProps) {
  const { conditions, edit } = useConditions(props)
  return (
    <TextField
      label="Only if the page has this element"
      hint="A CSS selector, such as .checkout or #upgrade."
      mono
      value={conditions.selector ?? ''}
      onValueChange={(selector) => edit({ selector })}
    />
  )
}

export function DeviceField(props: PartProps) {
  const { conditions, edit } = useConditions(props)
  const devices = conditions.deviceTypes ?? []
  return (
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
  )
}

function WaitField(props: PartProps) {
  const { conditions, edit } = useConditions(props)
  return (
    <CountField
      label="Days since the last survey"
      hint="People who saw any survey in this time do not see this one. Empty is no wait."
      value={conditions.seenSurveyWaitPeriodInDays}
      onChange={(days) => edit({ seenSurveyWaitPeriodInDays: days })}
    />
  )
}

/** Events, each with conditions on its properties, and a picker for more of them. */
function EventList({ values, onChange, label }: { values: readonly EventTrigger[]; onChange: (values: EventTrigger[]) => void; label: string }) {
  return (
    <ul aria-label={label} className="flex flex-col gap-1.5 empty:hidden">
      {values.map((trigger, index) => (
        <EventRow
          key={trigger.name}
          trigger={trigger}
          onChange={(next) => onChange(values.with(index, next))}
          onRemove={() => onChange(values.toSpliced(index, 1))}
        />
      ))}
    </ul>
  )
}

function EventRow({ trigger, onChange, onRemove }: { trigger: EventTrigger; onChange: (trigger: EventTrigger) => void; onRemove: () => void }) {
  const teamId = useTeamId()
  const { name, propertyFilters = {} } = trigger
  const filters = Object.entries(propertyFilters)
  const [open, setOpen] = useState(filters.length > 0)
  const [adding, setAdding] = useState(false)
  const save = (next: typeof filters) => onChange({ ...trigger, propertyFilters: Object.fromEntries(next) })
  const Arrow = open ? ChevronDown : ChevronRight
  return (
    <li className="rounded-md bg-sunken">
      <div className="flex items-center gap-1 py-0.5 pl-1">
        <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex min-w-0 flex-1 items-center gap-1.5 rounded-sm text-left">
          <Arrow size={14} className="shrink-0 text-muted" aria-hidden />
          <span className="min-w-0 truncate">{eventLabel(name)}</span>
          <span className="shrink-0 text-xs text-muted">{filters.length === 0 ? 'No filters' : plural(filters.length, 'filter')}</span>
        </button>
        <IconButton size="sm" label={`Remove ${eventLabel(name)}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />
      </div>
      {open && (
        <div className="flex flex-col gap-2 px-2.5 pb-2.5">
          {filters.map(([key, filter], index) => (
            <div key={key} className="grid items-center gap-1.5 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)_auto]">
              <span className="truncate" title={key}>
                {propertyLabel(key, 'event')}
              </span>
              <Select
                aria-label={`Compare ${key}`}
                options={TRIGGER_OPERATORS}
                value={TRIGGER_OPERATORS.find(({ value }) => value === filter.operator)?.value ?? 'exact'}
                onChange={(operator) => save(filters.with(index, [key, { ...filter, operator }]))}
              />
              <Input
                aria-label={`Value of ${key}`}
                placeholder="Several with commas"
                value={filter.values.join(', ')}
                onValueChange={(text) =>
                  save(filters.with(index, [key, { ...filter, values: text.split(/, ?/) }]))
                }
              />
              <IconButton size="sm" label={`Remove the filter on ${key}`} icon={<X size={14} aria-hidden />} onClick={() => save(filters.toSpliced(index, 1))} />
            </div>
          ))}
          {adding ? (
            <KeyPicker
              teamId={teamId}
              types={['event']}
              filter={null}
              defaultOpen
              eventNames={[name]}
              onPick={({ key }) => {
                setAdding(false)
                // One condition for each property is all that SDKs know.
                if (propertyFilters[key] === undefined) save([...filters, [key, { operator: 'exact', values: [''] }]])
              }}
            />
          ) : (
            <div>
              <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
                Add property filter
              </Button>
            </div>
          )}
          <p className="text-xs text-muted">Only texts, numbers and yes or no. Lists and objects cannot be compared.</p>
        </div>
      )}
    </li>
  )
}

export function Triggers(props: PartProps) {
  const teamId = useTeamId()
  const { conditions, edit } = useConditions(props)
  const events = conditions.events?.values ?? []
  const actions = conditions.actions?.values ?? []
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 font-medium">After an event or action</legend>
      <p className="text-xs text-muted">With several, one of them is enough. Without any, it shows as soon as the page fits.</p>
      <EventList label="Events that show it" values={events} onChange={(values) => edit({ events: { ...conditions.events, values } })} />
      {actions.length > 0 && (
        <ul aria-label="Actions that show it" className="flex flex-col gap-1.5">
          {actions.map(({ id, name }, index) => (
            <li key={id} className="flex items-center justify-between gap-2 rounded-md bg-sunken py-0.5 pl-2.5">
              <span className="min-w-0 truncate">{name ?? `Action ${id}`}</span>
              <IconButton
                size="sm"
                label={`Remove ${name ?? `Action ${id}`}`}
                icon={<X size={14} aria-hidden />}
                onClick={() => edit({ actions: { values: actions.toSpliced(index, 1) } })}
              />
            </li>
          ))}
        </ul>
      )}
      <div className="w-full max-w-72">
        <EventPicker
          teamId={teamId}
          value={null}
          onlyNamed
          aria-label="Add an event or action"
          onChange={(entity) => {
            if (entity.type === 'action') {
              if (actions.some(({ id }) => id === entity.id)) return
              edit({ actions: { values: [...actions, { id: entity.id, name: entity.name }] } })
            } else if (entity.event !== null && !events.some(({ name }) => name === entity.event)) {
              edit({ events: { ...conditions.events, values: [...events, { name: entity.event }] } })
            }
          }}
        />
      </div>
      {events.length > 0 && (
        <Switch
          label="Show it again each time the event happens"
          hint="Otherwise once for each person."
          checked={conditions.events?.repeatedActivation ?? false}
          onChange={(repeatedActivation) => edit({ events: { values: events, repeatedActivation } })}
        />
      )}
    </fieldset>
  )
}

/** During the wait, an event can say that the question is not needed any more. */
function CancelEvents(props: PartProps) {
  const teamId = useTeamId()
  const { conditions, edit } = useConditions(props)
  const delay = props.draft.appearance.surveyPopupDelaySeconds
  const events = conditions.cancelEvents?.values ?? []
  const hasDelay = typeof delay === 'number' && delay > 0
  if (!hasDelay && events.length === 0) return null
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 font-medium">Not after one of these events</legend>
      <p className="text-xs text-muted">
        {hasDelay
          ? `If one of them happens in the ${plural(delay, 'second')} before the survey opens, it does not open.`
          : 'They only count while the survey waits before it opens. It has no wait now.'}
      </p>
      <EventList label="Events that stop it" values={events} onChange={(values) => edit({ cancelEvents: values.length === 0 ? null : { values } })} />
      <div className="w-full max-w-72">
        <EventPicker
          teamId={teamId}
          value={null}
          onlyNamed
          onlyEvents
          aria-label="Add an event that stops it"
          onChange={(entity) => {
            if (entity.type === 'action' || entity.event === null || events.some(({ name }) => name === entity.event)) return
            edit({ cancelEvents: { values: [...events, { name: entity.event }] } })
          }}
        />
      </div>
    </fieldset>
  )
}

export function LinkedFlag({ draft, onEdit, linkedFlag }: TargetingProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const [picked, setPicked] = useState<{ id: number; key: string } | null>(linkedFlag)
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const id = draft.linked_flag_id
  // Its variants can be chosen at once, and not only after the survey was saved with it.
  const flag = useQuery({ ...linkedFlagQuery(teamId, id ?? 0), enabled: id !== null })
  const options = (flags.data ?? []).map(({ id: value, key }) => ({ value: String(value), label: key }))
  const saved = linkedFlag?.id === id ? linkedFlag : null
  const variants = flag.data?.filters?.multivariate?.variants ?? saved?.filters.multivariate?.variants ?? []
  const label = flag.data?.key ?? (picked?.id === id ? picked?.key : undefined)
  const { linkedFlagVariant, ...conditions } = draft.conditions
  return (
    <div className="flex flex-col gap-3">
      <Field label="Only for people with this feature flag">
        <div className="flex gap-1.5">
          <div className="min-w-0 flex-1">
            <Combobox
              options={options}
              value={id === null ? null : String(id)}
              {...(label !== undefined && { valueLabel: label })}
              onSearch={setSearch}
              loading={flags.isFetching}
              placeholder="Any"
              onChange={(value, option) => {
                setPicked({ id: Number(value), key: option.label })
                onEdit({ linked_flag_id: Number(value), conditions })
              }}
            />
          </div>
          {id !== null && (
            <IconButton label="Remove the flag" icon={<X size={14} aria-hidden />} onClick={() => onEdit({ linked_flag_id: null, conditions })} />
          )}
        </div>
      </Field>
      {id !== null && variants.length > 0 && (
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

export function TargetGroups({ draft, onEdit }: PartProps) {
  const teamId = useTeamId()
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
