import { useQuery, useQueryClient } from '@tanstack/react-query'
import { CalendarClock, ChevronDown, ChevronRight, List, Pause, Pencil, Play, Plus, ToggleLeft, Trash2, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner, type Tone } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input } from '@/components/field'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { formatDate, formatDateTime, plural } from '@/lib/format'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import {
  createSchedule,
  deleteSchedule,
  type FeatureFlag,
  type Interval,
  listSchedule,
  type NewScheduledChange,
  type ScheduledChange,
  scheduleKey,
  type SchedulePayload,
  updateSchedule,
} from './api'
import { ConditionsEditor, useAudiences } from './conditions'
import { describeCron, nextRun } from './cron'
import { everybody, findProblems, type FlagForm, groupOf, summarizeCondition, toForm, variantsOf } from './model'
import { describeRepeat, isPaused, isWaiting, rolloutOf, upcoming } from './schedule-plan'
import { ScheduleTimeline } from './schedule-timeline'
import { VariantsEditor } from './variants'

type Repeat = 'none' | Interval | 'cron'
type Pair = 'business_hours' | 'weekdays_only' | 'custom_pair'
type Operation = SchedulePayload['operation']

const REPEATS: { value: Repeat; label: string }[] = [
  { value: 'none', label: 'Does not repeat' },
  { value: 'daily', label: 'Daily' },
  { value: 'weekly', label: 'Weekly' },
  { value: 'monthly', label: 'Monthly' },
  { value: 'yearly', label: 'Yearly' },
  { value: 'cron', label: 'Custom (cron)' },
]
const PAIRS: Record<Exclude<Pair, 'custom_pair'>, { label: string; about: string; on: string; off: string }> = {
  business_hours: {
    label: 'Business hours',
    about: 'Enabled on weekdays from 9:00 to 17:00, disabled at all other times.',
    on: '0 9 * * 1-5',
    off: '0 17 * * 1-5',
  },
  weekdays_only: {
    label: 'Weekdays only',
    about: 'Enabled from Monday to Friday, disabled at the weekend.',
    on: '0 0 * * 1',
    off: '0 0 * * 6',
  },
}

export function FlagSchedule({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const queryKey = scheduleKey(team.id, flag.id)
  const schedule = useQuery({ queryKey, queryFn: ({ signal }) => listSchedule(team.id, flag.id, signal) })
  // Null: open as long as nothing is planned.
  const [formOpen, setFormOpen] = useState<boolean | null>(null)
  const [editing, setEditing] = useState<ScheduledChange | null>(null)
  const [removing, setRemoving] = useState<ScheduledChange | null>(null)
  const [showsHistory, setShowsHistory] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey })
  const remove = useMutation({
    mutationFn: (id: number) => deleteSchedule(team.id, id),
    onSuccess: async () => {
      await refresh()
      setRemoving(null)
      toast.success('Scheduled change has been deleted')
    },
  })
  const repeat = useMutation({
    mutationFn: ({ id, on }: { id: number; on: boolean }) => updateSchedule(team.id, id, { is_recurring: on }),
    onSuccess: async (_, { on }) => {
      await refresh()
      toast.success(on ? 'Recurring schedule resumed' : 'Recurring schedule paused')
    },
    onError: (error) => toast.error(error.message),
  })
  if (schedule.error && !schedule.data) return <ErrorState error={schedule.error} onRetry={() => void schedule.refetch()} />
  if (!schedule.data) return <LoadingState />
  const all = schedule.data.results
  const waiting = all.filter(isWaiting).toSorted((a, b) => a.scheduled_at.localeCompare(b.scheduled_at))
  const over = all.filter((change) => !isWaiting(change)).toSorted((a, b) => b.scheduled_at.localeCompare(a.scheduled_at))
  const canEdit = flag.can_edit && !flag.deleted
  const isOpen = canEdit && (formOpen ?? waiting.length === 0)
  const occurrences = upcoming(waiting, flag, team.timezone)
  const card = (change: ScheduledChange) => (
    <ScheduleCard
      key={change.id}
      change={change}
      flag={flag}
      actions={
        canEdit && isWaiting(change) ? (
          <>
            <IconButton size="sm" label="Edit" icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(change)} />
            {change.is_recurring && (
              <IconButton
                size="sm"
                label="Pause recurring"
                icon={<Pause size={14} aria-hidden />}
                disabled={repeat.isPending}
                onClick={() => repeat.mutate({ id: change.id, on: false })}
              />
            )}
            {isPaused(change) && (
              <IconButton
                size="sm"
                label="Resume recurring"
                icon={<Play size={14} aria-hidden />}
                disabled={repeat.isPending}
                onClick={() => repeat.mutate({ id: change.id, on: true })}
              />
            )}
            <IconButton
              size="sm"
              label="Delete"
              icon={<Trash2 size={14} aria-hidden />}
              onClick={() => {
                remove.reset()
                setRemoving(change)
              }}
            />
          </>
        ) : null
      }
    />
  )
  return (
    <div className="flex flex-col gap-6">
      {(occurrences.length > 0 || (canEdit && !isOpen)) && (
        <section className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            {occurrences.length > 0 ? <h2 className="text-base font-semibold">What happens next</h2> : <span />}
            {canEdit && !isOpen && (
              <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setFormOpen(true)}>
                Schedule a change
              </Button>
            )}
          </div>
          <ScheduleTimeline occurrences={occurrences} rollout={rolloutOf(flag)} timeZone={team.timezone} />
        </section>
      )}
      {!flag.can_edit && <Banner>You may not edit this flag, so you cannot plan changes of it. Ask an administrator for the right to do so.</Banner>}
      {isOpen && (
        <ScheduleForm
          flag={flag}
          hasOthers={waiting.length > 0}
          onDone={async () => {
            await refresh()
            setFormOpen(null)
          }}
          {...(waiting.length > 0 && { onClose: () => setFormOpen(false) })}
        />
      )}
      {waiting.length > 0 && (
        <section className="flex flex-col gap-3">
          <h2 className="text-base font-semibold">
            Active & upcoming <span className="font-normal text-muted">({waiting.length})</span>
          </h2>
          <ul className="flex flex-col gap-2">{waiting.map(card)}</ul>
        </section>
      )}
      {over.length > 0 && (
        <section className="overflow-hidden rounded-lg border border-line bg-surface">
          <h2>
            <button
              type="button"
              aria-expanded={showsHistory}
              onClick={() => setShowsHistory(!showsHistory)}
              className="flex w-full items-center gap-2 px-3 py-2.5 text-left font-medium hover:bg-sunken"
            >
              {showsHistory ? <ChevronDown size={16} aria-hidden /> : <ChevronRight size={16} aria-hidden />}
              History ({over.length})
            </button>
          </h2>
          {showsHistory && <ul className="flex flex-col gap-2 border-t border-line p-3">{over.map(card)}</ul>}
        </section>
      )}
      {all.length === 0 && (
        <div className="flex flex-col items-center gap-1 rounded-lg border border-dashed border-line px-4 py-8 text-center text-muted">
          <span className="font-medium">No scheduled changes yet</span>
          {canEdit && <span>Use the form above to schedule flag changes for a future date.</span>}
        </div>
      )}
      {editing && (
        <EditDialog
          key={editing.id}
          change={editing}
          onClose={() => setEditing(null)}
          onDone={async () => {
            await refresh()
            setEditing(null)
          }}
        />
      )}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title="Delete this scheduled change?"
        confirmLabel="Delete"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => removing && remove.mutate(removing.id)}
      >
        The flag stays as it is now.
      </ConfirmDialog>
    </div>
  )
}

function StatusTag({ change, timeZone }: { change: ScheduledChange; timeZone: string }) {
  const tag = (text: string, tone?: Tone, help?: string) => {
    const badge = <Badge {...(tone && { tone })}>{text}</Badge>
    if (help === undefined) return badge
    return (
      <Tooltip content={help}>
        <span tabIndex={0} className="rounded-sm">
          {badge}
        </span>
      </Tooltip>
    )
  }
  if (change.failure_reason !== null) return tag('Error', 'danger')
  if (change.executed_at !== null) return tag('Complete', 'success', `Completed: ${formatDateTime(change.executed_at, timeZone)} (${timeZone})`)
  if (isPaused(change)) return tag('Paused', 'warning', 'Recurring schedule is paused. It will not execute until resumed.')
  return change.is_recurring ? tag('Recurring', 'info') : tag('Scheduled')
}

function WhatChanges({ payload, flag }: { payload: SchedulePayload; flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const audienceOf = useAudiences(team.id)
  switch (payload.operation) {
    case 'update_status':
      return (
        <span className="flex items-center gap-2">
          <ToggleLeft size={16} aria-hidden className="text-muted" />
          <Badge {...(payload.value && { tone: 'success' as const })}>{payload.value ? 'Enable' : 'Disable'}</Badge>
        </span>
      )
    case 'add_release_condition':
      return (
        <span className="flex min-w-0 items-start gap-2">
          <CalendarClock size={16} aria-hidden className="mt-0.5 shrink-0 text-muted" />
          <span className="min-w-0 wrap-anywhere">
            Add condition:{' '}
            {payload.value.groups
              .map((group) => {
                const audience = audienceOf(groupOf(group, flag.filters?.aggregation_group_type_index ?? null))
                return `${group.rollout_percentage ?? 100}% of ${summarizeCondition(group, audience)}`
              })
              .join(', and ')}
          </span>
        </span>
      )
    case 'update_variants':
      return (
        <span className="flex min-w-0 items-start gap-2">
          <List size={16} aria-hidden className="mt-0.5 shrink-0 text-muted" />
          <span className="min-w-0">
            Update variants: <Badge tone="info">{plural(payload.value.variants.length, 'variant')}</Badge>{' '}
            <span className="text-muted wrap-anywhere">
              {payload.value.variants.map(({ key, rollout_percentage: share }) => `${key} ${share}%`).join(', ')}
            </span>
          </span>
        </span>
      )
  }
}

function ScheduleCard({ change, flag, actions }: { change: ScheduledChange; flag: FeatureFlag; actions: ReactNode }) {
  const { team } = useCurrentProject()
  const next = `${formatDateTime(change.scheduled_at, team.timezone).slice(0, 16)} (${team.timezone})`
  const times = describeRepeat(change, change.timezone ?? team.timezone)
  const user = change.created_by
  return (
    <li className="flex items-start justify-between gap-3 rounded-lg border border-line bg-surface p-3">
      <div className="flex min-w-0 flex-col gap-1.5">
        <div className="flex flex-wrap items-center gap-2">
          <WhatChanges payload={change.payload} flag={flag} />
          <StatusTag change={change} timeZone={team.timezone} />
        </div>
        <p>
          {times ?? next}
          {times !== undefined && isWaiting(change) && !isPaused(change) && (
            <span className="block text-xs text-muted">
              Next: {next}
              {change.end_date !== null && ` · Ends ${formatDate(change.end_date, team.timezone)}`}
            </span>
          )}
          {change.last_executed_at !== null && change.executed_at === null && (
            <span className="block text-xs text-muted">
              Last run <TimeAgo value={change.last_executed_at} />
            </span>
          )}
        </p>
        {change.failure_reason !== null && <p className="text-danger wrap-anywhere">{change.failure_reason}</p>}
        {user && <p className="text-xs text-muted">{user.first_name || user.email}</p>}
      </div>
      {actions && <div className="flex shrink-0 gap-1">{actions}</div>}
    </li>
  )
}

/** The last minute of a day that was picked. */
const endOf = (day: string, timeZone: string) => fromLocalInput(`${day}T23:59`, timeZone).toISOString()

interface Times {
  when: string
  repeat: Repeat
  cron: string
  /** A day, or empty for no end. */
  until: string
}

/** Reads the times of a form. */
function readTimes({ when, repeat, cron, until }: Times, timeZone: string): Partial<NewScheduledChange> | string {
  let first: Date | null
  if (repeat === 'cron') {
    if (cron.trim() === '') return 'Enter a cron expression'
    if (describeCron(cron) === undefined) return 'Enter a valid cron expression'
    first = nextRun(cron, new Date(), timeZone)
    if (!first) return 'This cron expression never runs'
  } else {
    if (when === '') return 'Select the scheduled date and time'
    first = fromLocalInput(when, timeZone)
    if (first.getTime() <= Date.now()) return 'Pick a time in the future'
  }
  const times: Partial<NewScheduledChange> = {
    scheduled_at: first.toISOString(),
    is_recurring: repeat !== 'none',
    recurrence_interval: repeat === 'none' || repeat === 'cron' ? null : repeat,
    cron_expression: repeat === 'cron' ? cron.trim() : null,
    end_date: null,
  }
  if (repeat !== 'none' && until !== '') {
    times.end_date = endOf(until, timeZone)
    if (Date.parse(times.end_date) <= first.getTime()) return 'The end must be after the first time'
  }
  return times
}

function CronField({ label = 'Cron expression', placeholder = '0 9 * * 1-5', value, onChange }: { label?: string; placeholder?: string; value: string; onChange: (value: string) => void }) {
  const text = describeCron(value)
  return (
    <Field label={label} hint={text} {...(value.trim() !== '' && text === undefined && { error: 'Invalid cron expression' })}>
      <Input mono autoComplete="off" placeholder={placeholder} value={value} onValueChange={onChange} />
    </Field>
  )
}

interface FormProps {
  flag: FeatureFlag
  hasOthers: boolean
  onDone: () => Promise<void>
  onClose?: () => void
}

function ScheduleForm({ flag, hasOthers, onDone, onClose }: FormProps) {
  const { team } = useCurrentProject()
  const zone = team.timezone
  const [operation, setOperation] = useState<Operation>('update_status')
  const [active, setActive] = useState(!flag.active)
  const [form, setForm] = useState<FlagForm>(() => ({ ...toForm(flag), conditions: [everybody()] }))
  const [when, setWhen] = useState('')
  const [repeat, setRepeat] = useState<Repeat>('none')
  const [pair, setPair] = useState<Pair | null>(null)
  const [cron, setCron] = useState('')
  const [own, setOwn] = useState({ on: '', off: '' })
  const [until, setUntil] = useState('')
  const variants = variantsOf(flag.filters)
  const audienceOf = useAudiences(team.id)
  // A condition would be added again each time.
  const repeats = operation === 'add_release_condition' ? 'none' : repeat
  const pairOf = operation === 'update_status' ? pair : null
  const problems = findProblems(form)
  const create = useMutation({
    mutationFn: async (bodies: NewScheduledChange[]) => {
      const made: ScheduledChange[] = []
      try {
        for (const body of bodies) made.push(await createSchedule(team.id, flag.id, body))
      } catch (error) {
        // Half of a pair would leave the flag on, or off, for good.
        await Promise.allSettled(made.map(({ id }) => deleteSchedule(team.id, id)))
        throw error
      }
    },
    onSuccess: async (_, bodies) => {
      toast.success(bodies.length > 1 ? 'Paired schedules created' : 'Change scheduled successfully')
      await onDone()
    },
  })

  const toPayload = (): SchedulePayload => {
    if (operation === 'update_status') return { operation, value: active }
    if (operation === 'add_release_condition') return { operation, value: { groups: form.conditions } }
    const payloads = Object.fromEntries(form.variants.filter(({ payload }) => payload.trim() !== '').map(({ key, payload }) => [key, payload]))
    return { operation, value: { variants: form.variants.map(({ payload: _, ...variant }) => variant), payloads } }
  }
  const crons = pairOf === null ? null : pairOf === 'custom_pair' ? own : PAIRS[pairOf]
  const read = (): NewScheduledChange[] | string => {
    if (crons) {
      const bodies: NewScheduledChange[] = []
      for (const [text, value] of [
        [crons.on, true],
        [crons.off, false],
      ] as const) {
        const times = readTimes({ when: '', repeat: 'cron', cron: text, until }, zone)
        if (typeof times === 'string') return pairOf === 'custom_pair' && !until ? 'Enter valid enable and disable cron expressions' : times
        bodies.push({ ...times, scheduled_at: times.scheduled_at ?? '', payload: { operation: 'update_status', value } })
      }
      return bodies
    }
    const times = readTimes({ when, repeat: repeats, cron, until }, zone)
    if (typeof times === 'string') return times
    if (operation === 'add_release_condition' && Object.keys(problems.conditions).length > 0) return 'Fix release condition errors'
    if (operation === 'update_variants') {
      if (Object.keys(problems.variants).length > 0) return 'Fix schedule variant changes errors'
      if (problems.variantSum !== undefined) return problems.variantSum
    }
    return [{ ...times, scheduled_at: times.scheduled_at ?? '', payload: toPayload() }]
  }
  const ready = read()

  const served = rolloutOf(flag)
  const wanted = Math.max(0, ...form.conditions.map(({ rollout_percentage: share }) => share ?? 100))
  const groupType = flag.filters?.aggregation_group_type_index ?? null
  const reachesNobodyNew =
    operation === 'add_release_condition' &&
    served !== null &&
    wanted > 0 &&
    wanted <= served &&
    form.conditions.every((condition) => groupOf(condition, groupType) === groupType)
  const isDark = !flag.active || (flag.filters?.groups ?? []).every(({ rollout_percentage: share }) => share === 0)
  const next = repeat === 'cron' ? nextRun(cron, new Date(), zone) : null

  return (
    <section aria-label="Schedule a change" className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold">Schedule a change</h2>
          <p className="text-muted">Automatically change flag properties at a future point in time.</p>
        </div>
        {onClose && <IconButton size="sm" label="Close" icon={<X size={14} aria-hidden />} onClick={onClose} />}
      </div>
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <Field label="Change type">
          <Select<Operation>
            options={[
              { value: 'update_status', label: 'Change status', description: 'Enable or disable the flag' },
              { value: 'add_release_condition', label: 'Add a condition', description: 'Append a new release condition' },
              ...(variants.length > 0
                ? [{ value: 'update_variants' as const, label: 'Update variants', description: 'Replace variant configuration' }]
                : []),
            ]}
            value={operation}
            onChange={setOperation}
          />
        </Field>
        {!pairOf && repeats !== 'cron' && (
          <Field label="Date and time" hint={`In the time zone of the project, ${zone}.`}>
            <Input type="datetime-local" min={toLocalInput(new Date(), zone)} value={when} onValueChange={setWhen} />
          </Field>
        )}
        {operation !== 'add_release_condition' && (
          <Field label="Repeats">
            <Select<Repeat | Pair>
              options={[
                ...REPEATS,
                ...(operation === 'update_status'
                  ? [
                      { value: 'business_hours' as const, label: 'Business hours', description: 'Paired schedules' },
                      { value: 'weekdays_only' as const, label: 'Weekdays only', description: 'Paired schedules' },
                      { value: 'custom_pair' as const, label: 'Custom pair', description: 'Paired schedules' },
                    ]
                  : []),
              ]}
              value={pairOf ?? repeat}
              onChange={(value) => {
                if (value === 'business_hours' || value === 'weekdays_only' || value === 'custom_pair') return setPair(value)
                setPair(null)
                setRepeat(value)
              }}
            />
          </Field>
        )}
        {!pairOf && repeats === 'cron' && <CronField value={cron} onChange={setCron} />}
        {!pairOf && repeats === 'cron' && (
          <div className="flex flex-col gap-1">
            <span className="font-medium">Next run</span>
            <span className="flex h-8 items-center text-muted">{next ? formatDateTime(next, zone).slice(0, 16) : '–'}</span>
          </div>
        )}
        {(pairOf || repeats !== 'none') && (
          <Field label="Ends" hint={until === '' ? 'Never' : 'Runs through the end of this day.'}>
            <Input type="date" min={toLocalInput(new Date(), zone).slice(0, 10)} value={until} onValueChange={setUntil} />
          </Field>
        )}
      </div>
      {pairOf && pairOf !== 'custom_pair' && (
        <div className="rounded-md bg-sunken p-3">
          <p className="font-medium">{PAIRS[pairOf].label}</p>
          <p className="text-muted">{PAIRS[pairOf].about}</p>
          <dl className="mt-2 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
            <dt>Enable</dt>
            <dd>
              <code>{PAIRS[pairOf].on}</code> <span className="text-muted">{describeCron(PAIRS[pairOf].on)}</span>
            </dd>
            <dt>Disable</dt>
            <dd>
              <code>{PAIRS[pairOf].off}</code> <span className="text-muted">{describeCron(PAIRS[pairOf].off)}</span>
            </dd>
          </dl>
        </div>
      )}
      {pairOf === 'custom_pair' && (
        <div className="flex flex-col gap-3 rounded-md bg-sunken p-3">
          <div>
            <p className="font-medium">Custom paired schedule</p>
            <p className="text-muted">Enter two cron expressions: one to enable the flag and one to disable it.</p>
          </div>
          <div className="grid gap-4 sm:grid-cols-2">
            <CronField label="Enable cron" value={own.on} onChange={(on) => setOwn({ ...own, on })} />
            <CronField label="Disable cron" placeholder="0 17 * * 1-5" value={own.off} onChange={(off) => setOwn({ ...own, off })} />
          </div>
        </div>
      )}
      {operation === 'update_status' && !pairOf && (
        <div className="flex flex-col gap-2 rounded-md bg-sunken p-3">
          <p>
            The flag will be <strong>{active ? 'enabled' : 'disabled'}</strong>
            {repeats === 'cron' ? (next ? ` on ${formatDateTime(next, zone).slice(0, 16)} (${zone})` : ' at each run') : when === '' ? ' on the scheduled date' : ` on ${when.replace('T', ' ')} (${zone})`}.
          </p>
          <Switch label={active ? 'Flag will be enabled' : 'Flag will be disabled'} checked={active} onChange={setActive} />
        </div>
      )}
      {operation === 'add_release_condition' && (
        <div className="flex flex-col gap-3">
          <p>This condition will be appended to the flag's existing release conditions; it will not replace them.</p>
          <ConditionsEditor
            teamId={team.id}
            conditions={form.conditions}
            onChange={(conditions) => setForm({ ...form, conditions })}
            groupType={form.groupType}
            variants={variants.map(({ key }) => key)}
            problems={problems.conditions}
          />
        </div>
      )}
      {operation === 'update_variants' && (
        <VariantsEditor
          variants={form.variants}
          onChange={(list) => setForm({ ...form, variants: list })}
          problems={problems.variants}
          sumProblem={problems.variantSum}
        />
      )}
      <div aria-live="polite" className="empty:hidden">
        {reachesNobodyNew && (
          <Banner tone="warning">
            {flag.active ? 'This flag already serves' : 'This flag is disabled, but it is already set to serve'} {served}% of all{' '}
            {audienceOf(groupType)}, and release conditions are combined with OR. A condition at {wanted}% will not change who sees the flag.
            To stage a rollout, lower the existing condition first, then schedule the increases.
          </Banner>
        )}
      </div>
      {operation === 'update_variants' && isDark && (
        <Banner tone="warning">
          This flag is currently {flag.active ? 'set to 0% rollout on all release conditions' : 'disabled'}, so nobody will see any variant when
          this change runs. Updating variants alone won't make the rollout go live. Also schedule a status change or update the release conditions.
        </Banner>
      )}
      {operation === 'update_variants' && repeats !== 'none' && (
        <Banner tone="warning">
          This will reset variants to the configuration above on each recurrence. Any manual changes made between runs will be overwritten.
        </Banner>
      )}
      {operation === 'update_status' && repeats !== 'none' && !pairOf && !hasOthers && (
        <Banner>
          Recurring schedules work best when paired with a complementary schedule. For example, enable the flag on weekday mornings and disable
          it on Friday evenings. Try the paired schedules in "Repeats" above.
        </Banner>
      )}
      {create.error && <Banner tone="danger">{create.error.message}</Banner>}
      <div className="flex justify-end">
        <Button
          variant="primary"
          loading={create.isPending}
          disabledReason={typeof ready === 'string' ? ready : undefined}
          onClick={() => typeof ready !== 'string' && create.mutate(ready)}
        >
          {pairOf ? 'Schedule pair' : 'Schedule'}
        </Button>
      </div>
    </section>
  )
}

function EditDialog({ change, onClose, onDone }: { change: ScheduledChange; onClose: () => void; onDone: () => Promise<void> }) {
  const { team } = useCurrentProject()
  const zone = team.timezone
  const { payload } = change
  const start = (): Times & { active: boolean } => ({
    when: toLocalInput(change.scheduled_at, zone),
    repeat: change.cron_expression !== null ? 'cron' : (change.recurrence_interval ?? 'none'),
    cron: change.cron_expression ?? '',
    until: change.end_date === null ? '' : toLocalInput(change.end_date, zone).slice(0, 10),
    active: payload.operation === 'update_status' && payload.value,
  })
  const [before] = useState(start)
  const [form, setForm] = useState(start)
  const save = useMutation({
    mutationFn: (body: Partial<NewScheduledChange>) => updateSchedule(team.id, change.id, body),
    onSuccess: async () => {
      toast.success('Scheduled change updated')
      await onDone()
    },
  })
  const times = readTimes(form, zone)
  const isSame = JSON.stringify(before) === JSON.stringify(form)
  const reason = isSame ? 'No changes to save' : typeof times === 'string' ? times : undefined
  const next = form.repeat === 'cron' ? nextRun(form.cron, new Date(), zone) : null
  const submit = () => {
    if (reason !== undefined || typeof times === 'string') return
    save.mutate({
      ...times,
      // A paused one stays paused.
      ...(isPaused(change) && { is_recurring: false }),
      ...(payload.operation === 'update_status' && { payload: { ...payload, value: form.active } }),
    })
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="Edit scheduled change">
      <div className="flex flex-col gap-4">
        {payload.operation === 'update_status' && (
          <Switch
            label={form.active ? 'Flag will be enabled' : 'Flag will be disabled'}
            checked={form.active}
            onChange={(active) => setForm({ ...form, active })}
          />
        )}
        {form.repeat === 'cron' ? (
          <p>
            <span className="font-medium">Next run:</span> {next ? `${formatDateTime(next, zone).slice(0, 16)} (${zone})` : '–'}
          </p>
        ) : (
          <Field label="Date and time" hint={`In the time zone of the project, ${zone}.`}>
            <Input type="datetime-local" value={form.when} onValueChange={(when) => setForm({ ...form, when })} />
          </Field>
        )}
        {payload.operation !== 'add_release_condition' && (
          <Field label="Repeats">
            <Select<Repeat> options={REPEATS} value={form.repeat} onChange={(repeat) => setForm({ ...form, repeat })} />
          </Field>
        )}
        {form.repeat === 'cron' && <CronField value={form.cron} onChange={(cron) => setForm({ ...form, cron })} />}
        {form.repeat !== 'none' && (
          <Field label="Ends" hint={form.until === '' ? 'Never' : 'Runs through the end of this day.'}>
            <Input type="date" value={form.until} onValueChange={(until) => setForm({ ...form, until })} />
          </Field>
        )}
        {payload.operation === 'add_release_condition' && (
          <p className="text-muted">To change the release condition, delete this schedule and create a new one.</p>
        )}
        {save.error && <Banner tone="danger">{save.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={save.isPending} disabledReason={reason} onClick={submit}>
            Save changes
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
