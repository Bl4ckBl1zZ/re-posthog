import { useQuery } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { DESTINATIONS, type DestinationType } from '@/features/alerts/api'
import { membersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { formatCompact, formatNumber, plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Level, LEVELS, servicesQuery, type Simulation, simulationQuery } from './api'
import { Segmented } from './controls'
import { AttributeFilters } from './filters'
import { formatLogTime } from './format'
import { type Draft, problemOf, toLogsAlert, WINDOWS } from './log-alerts'
import { useTimeZone } from './time-zone'
import { Ticks, tickOf } from './volume-chart'

export interface FieldsProps {
  draft: Draft
  onChange: (next: Partial<Draft>) => void
}

const DAY = { date_from: '-24h', date_to: null }
const isLevel = (value: string): value is Level => (LEVELS as readonly string[]).includes(value)

/** Step 1: its name, and which logs count. */
export function ConfigureFields({ draft, onChange }: FieldsProps) {
  const { team } = useCurrentProject()
  const services = useQuery(servicesQuery(team.id, { dateRange: DAY }))
  return (
    <div className="flex flex-col gap-4">
      <TextField label="Name" name="name" required maxLength={255} value={draft.name} onValueChange={(name) => onChange({ name })} />
      <Field label="Severity" hint="All of them without a choice.">
        <MultiCombobox
          options={LEVELS.map((value) => ({ value, label: value }))}
          values={draft.levels}
          onChange={(values) => onChange({ levels: values.filter(isLevel) })}
          placeholder="All levels"
        />
      </Field>
      <Field label="Service">
        <MultiCombobox
          options={(services.data?.results ?? []).map(({ value, count }) => ({ value, label: value, description: plural(count, 'log') }))}
          values={draft.services}
          onChange={(values) => onChange({ services: values })}
          loading={services.isPending}
          allowCustom
          placeholder="All services"
        />
      </Field>
      <TextField label="Text in the message" value={draft.search} onValueChange={(search) => onChange({ search })} />
      <div>
        <p className="mb-1 font-medium">Attributes</p>
        <AttributeFilters product="logs" dateRange={DAY} filters={draft.filters} onChange={(filters) => onChange({ filters })} />
      </div>
    </div>
  )
}

const HISTORY = [
  { value: '-1h', label: '1h' },
  { value: '-6h', label: '6h' },
  { value: '-24h', label: '24h' },
  { value: '-7d', label: '7d' },
] as const

const COOLDOWNS = [
  { value: '0', label: 'No pause' },
  { value: '15', label: '15 minutes' },
  { value: '30', label: '30 minutes' },
  { value: '60', label: '1 hour' },
  { value: '360', label: '6 hours' },
  { value: '1440', label: '1 day' },
]
const withOwn = (options: readonly { value: string; label: string }[], value: string) =>
  options.some((option) => option.value === value) ? options : [...options, { value, label: `${value} minutes` }]

/** Step 2: when it fires, with a trial on what has happened. */
export function TriggerFields({ draft, onChange }: FieldsProps) {
  const { team } = useCurrentProject()
  const [hasMore, setMore] = useState(draft.periods !== '1' || draft.cooldown !== '0' || !draft.tellEnd || draft.quietFrom !== '' || draft.skipWeekend)
  const problem = problemOf(draft)
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <span>Fires when there are</span>
        <Select
          inline
          aria-label="Direction"
          options={[
            { value: 'above', label: 'more than' },
            { value: 'below', label: 'fewer than' },
          ]}
          value={draft.operator}
          onChange={(operator) => onChange({ operator })}
        />
        <span className="w-28">
          <Input type="number" min={0} step={1} aria-label="Number of logs" value={draft.threshold} onValueChange={(threshold) => onChange({ threshold })} />
        </span>
        <span>logs in the last</span>
        <Select inline aria-label="Window" options={withOwn(WINDOWS, draft.window)} value={draft.window} onChange={(window) => onChange({ window })} />
      </div>
      {problem && <Banner tone="warning">{problem}</Banner>}
      <Switch
        label="Advanced"
        hint="Several bad checks before it fires, a pause between messages, a message at the end, and quiet hours."
        checked={hasMore}
        onChange={(on) => {
          setMore(on)
          if (!on) onChange({ datapoints: '1', periods: '1', cooldown: '0', tellEnd: true, quietFrom: '', quietTo: '', skipWeekend: false })
        }}
      />
      {hasMore && (
        <div className="grid gap-4 border-l-2 border-line pl-4 sm:grid-cols-2">
          <div className="flex flex-wrap items-center gap-2 sm:col-span-2">
            <span>Fire if</span>
            <span className="w-16">
              <Input type="number" min={1} max={10} aria-label="Bad checks" value={draft.datapoints} onValueChange={(datapoints) => onChange({ datapoints })} />
            </span>
            <span>of the last</span>
            <span className="w-16">
              <Input type="number" min={1} max={10} aria-label="Checks" value={draft.periods} onValueChange={(periods) => onChange({ periods })} />
            </span>
            <span>checks are over the limit</span>
          </div>
          <Field label="Pause between messages">
            <Select options={withOwn(COOLDOWNS, draft.cooldown)} value={draft.cooldown} onChange={(cooldown) => onChange({ cooldown })} />
          </Field>
          <div className="self-end pb-1">
            <Switch label="Not on weekends" checked={draft.skipWeekend} onChange={(skipWeekend) => onChange({ skipWeekend })} />
          </div>
          <div className="sm:col-span-2">
            <Switch
              label="Tell me when it is over"
              hint="Without it, a message comes only when the alert fires."
              checked={draft.tellEnd}
              onChange={(tellEnd) => onChange({ tellEnd })}
            />
          </div>
          <TextField
            label="Quiet from"
            type="time"
            hint={`No checks at this time of the day, in ${team.timezone}.`}
            value={draft.quietFrom}
            onValueChange={(quietFrom) => onChange({ quietFrom })}
          />
          <TextField label="Quiet until" type="time" value={draft.quietTo} onValueChange={(quietTo) => onChange({ quietTo })} />
        </div>
      )}
      {problem === null && <Trial draft={draft} />}
    </div>
  )
}

function Trial({ draft }: { draft: Draft }) {
  const { team } = useCurrentProject()
  const [from, setFrom] = useState<(typeof HISTORY)[number]['value']>('-24h')
  const [timeZone] = useTimeZone()
  // Not for each digit.
  const settled = useSettled(JSON.stringify(toLogsAlert(draft)), 500)
  const { filter, trigger } = JSON.parse(settled) as ReturnType<typeof toLogsAlert>
  const trial = useQuery(simulationQuery(team.id, filter, trigger, from))
  const data = trial.data
  return (
    <section aria-label="Simulation" className="flex flex-col gap-3 rounded-md border border-line p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="font-semibold">Simulation</h3>
        <Segmented label="Time to try" options={HISTORY} value={from} onChange={setFrom} />
      </div>
      {trial.error ? (
        <Banner tone="danger">{trial.error.message}</Banner>
      ) : !data ? (
        <Skeleton className="h-32" />
      ) : (
        <div className={cx('flex flex-col gap-3', trial.isPlaceholderData && 'opacity-60')}>
          <TrialChart data={data} threshold={trigger.threshold} timeZone={timeZone} />
          <dl className="grid grid-cols-3 gap-2">
            <Figure name="Alerts">{formatNumber(data.fire_count)}</Figure>
            <Figure name="Total firing time">{describeSeconds(data.firing_seconds)}</Figure>
            <Figure name="Resolutions">{formatNumber(data.resolve_count)}</Figure>
          </dl>
          {data.incidents.length === 0 ? (
            <p className="text-muted">It would not have fired in this time.</p>
          ) : (
            <ul aria-label="Incidents" className="max-h-40 divide-y divide-line overflow-y-auto rounded-md border border-line text-xs">
              {data.incidents.map((one) => (
                <li key={one.from} className="flex flex-wrap items-center gap-x-3 px-2 py-1.5">
                  <span className="tabular-nums">{formatLogTime(one.from, timeZone).slice(0, 19)}</span>
                  <span className="text-muted">
                    {one.to === null ? 'still going on' : `for ${describeSeconds((Date.parse(one.to) - Date.parse(one.from)) / 1000)}`}
                  </span>
                  <span className="ml-auto">{plural(one.worst, 'log')} at worst</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  )
}

export function describeSeconds(seconds: number): string {
  const minutes = Math.round(seconds / 60)
  if (minutes < 60) return `${minutes} min`
  const hours = Math.floor(minutes / 60)
  return hours < 24 ? `${hours} h ${minutes % 60} min` : `${Math.floor(hours / 24)} d ${hours % 24} h`
}

function Figure({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="rounded-md bg-sunken px-3 py-2">
      <dt className="text-xs text-muted">{name}</dt>
      <dd className="text-base font-semibold">{children}</dd>
    </div>
  )
}

/** Each check as a bar, red while the alert would fire, with a line at the limit. */
function TrialChart({ data, threshold, timeZone }: { data: Simulation; threshold: number; timeZone: string }) {
  const { points } = data
  const most = Math.max(1, threshold * 1.2, ...points.map(({ count }) => count))
  const start = Date.parse(points[0]?.time ?? '')
  const end = Date.parse(points.at(-1)?.time ?? '')
  if (points.length === 0) return <p className="text-muted">No checks in this time.</p>
  return (
    <div>
      <div role="img" aria-label={`Logs at each check, the limit is ${threshold}`} className="relative h-32 border-b border-line">
        <div className="flex h-full items-end">
          {points.map(({ time, count, firing }) => (
            <span
              key={time}
              title={`${formatLogTime(time, timeZone).slice(0, 16)}: ${formatNumber(count)}`}
              className={cx('min-w-0 flex-1', firing ? 'bg-danger' : 'bg-accent')}
              style={{ height: `${(count / most) * 100}%` }}
            />
          ))}
        </div>
        <span aria-hidden className="absolute inset-x-0 border-t border-dashed border-danger" style={{ bottom: `${(threshold / most) * 100}%` }}>
          <span className="absolute right-0 bottom-0 bg-raised/80 px-1 text-xs text-danger">{formatCompact(threshold)}</span>
        </span>
      </div>
      <Ticks labels={[start, end].map((time) => tickOf(time, 60_000, end - start, timeZone))} />
    </div>
  )
}

export interface NewDestination {
  type: DestinationType
  webhook_url: string
}

/** Step 3: who hears of it. */
export function NotifyFields({ draft, onChange }: FieldsProps) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  return (
    <Field label="Send e-mail to">
      <MultiCombobox
        options={(members.data ?? []).map(({ user }) => ({ value: user.uuid, label: user.name || user.email, description: user.email }))}
        values={draft.people}
        onChange={(people) => onChange({ people })}
        loading={members.isPending}
        placeholder="Nobody"
      />
    </Field>
  )
}

export const labelOfDestination = (type: DestinationType) => DESTINATIONS.find(({ value }) => value === type)?.label ?? type

/** Adds a chat or webhook. Its address is a secret. */
export function AddDestination({ onAdd, pending = false }: { onAdd: (destination: NewDestination) => void; pending?: boolean }) {
  const [type, setType] = useState<DestinationType>('slack')
  const [address, setAddress] = useState('')
  const isValid = /^https?:\/\/\S+$/.test(address.trim())
  return (
    <div className="flex flex-wrap items-end gap-2">
      <Field label="Chat or webhook">
        <Select inline options={DESTINATIONS} value={type} onChange={setType} />
      </Field>
      <div className="min-w-60 flex-1">
        <TextField label="Webhook address" type="url" autoComplete="off" placeholder="https://…" value={address} onValueChange={setAddress} />
      </div>
      <Button
        icon={<Plus size={14} aria-hidden />}
        disabled={!isValid}
        loading={pending}
        onClick={() => {
          onAdd({ type, webhook_url: address.trim() })
          setAddress('')
        }}
      >
        Add
      </Button>
    </div>
  )
}

export function DestinationList({ items, onRemove }: { items: { id: string; type: DestinationType; address: string }[]; onRemove: (id: string) => void }) {
  if (items.length === 0) return null
  return (
    <ul aria-label="Chats and webhooks" className="divide-y divide-line rounded-md border border-line">
      {items.map(({ id, type, address }) => (
        <li key={id} className="flex items-center gap-2 px-2 py-1">
          <span className="font-medium">{labelOfDestination(type)}</span>
          <span className="min-w-0 flex-1 truncate text-muted">{address}</span>
          <IconButton size="sm" label={`Remove ${labelOfDestination(type)} ${address}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => onRemove(id)} />
        </li>
      ))}
    </ul>
  )
}
