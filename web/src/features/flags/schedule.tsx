import { useQuery, useQueryClient } from '@tanstack/react-query'
import { CalendarClock, Pause, Play, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input } from '@/components/field'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatDateTime } from '@/lib/format'

import {
  createSchedule,
  deleteSchedule,
  type FeatureFlag,
  type Interval,
  listSchedule,
  type NewScheduledChange,
  repeatSchedule,
  type ScheduledChange,
  scheduleKey,
  type SchedulePayload,
} from './api'
import { ConditionsEditor } from './conditions'
import { VariantsEditor } from './flag-form'
import { describeCondition, everybody, findProblems, type FlagForm, hasProblems, toForm, variantsOf } from './model'

export function describePayload(payload: SchedulePayload): string {
  switch (payload.operation) {
    case 'update_status':
      return payload.value ? 'Turn on' : 'Turn off'
    case 'add_release_condition':
      return `Also release to ${payload.value.groups.map((group) => describeCondition(group)).join(', and to ')}`
    case 'update_variants':
      return payload.value.variants.length === 0
        ? 'Remove the variants'
        : `Set variants: ${payload.value.variants.map(({ key, rollout_percentage: share }) => `${key} ${share}%`).join(', ')}`
  }
}

const INTERVALS: Record<Interval, string> = {
  daily: 'Every day',
  weekly: 'Every week',
  monthly: 'Every month',
  yearly: 'Every year',
}

/** Undefined for a change that comes once. */
function describeRepeat(change: ScheduledChange): string | undefined {
  const { recurrence_interval: interval, cron_expression: cron, timezone, end_date: end } = change
  if (interval === null && cron === null) return undefined
  const times = interval !== null ? INTERVALS[interval] : `Cron ${cron} (${timezone ?? 'UTC'})`
  return end === null ? times : `${times}, until ${formatDateTime(end)}`
}

export function FlagSchedule({ flag }: { flag: FeatureFlag }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const queryKey = scheduleKey(teamId, flag.id)
  const schedule = useQuery({ queryKey, queryFn: ({ signal }) => listSchedule(teamId, flag.id, signal) })
  const [adding, setAdding] = useState(false)
  const [removing, setRemoving] = useState<ScheduledChange | null>(null)
  const remove = useMutation({
    mutationFn: (id: number) => deleteSchedule(teamId, id),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey })
      setRemoving(null)
      toast.success('Scheduled change removed')
    },
  })
  const repeat = useMutation({
    mutationFn: (change: ScheduledChange) => repeatSchedule(teamId, change.id, !change.is_recurring),
    onSuccess: async () => queryClient.invalidateQueries({ queryKey }),
    onError: (error) => toast.error(error.message),
  })
  const columns: Column<ScheduledChange>[] = [
    { id: 'what', header: 'Change', cell: (change) => describePayload(change.payload) },
    {
      id: 'when',
      header: 'When',
      belowOnPhone: true,
      sortValue: (change) => change.scheduled_at,
      cell: (change) => {
        const times = describeRepeat(change)
        return (
          <span className="flex flex-col">
            {formatDateTime(change.scheduled_at)}
            {times !== undefined && <span className="text-xs text-muted">{times}</span>}
          </span>
        )
      },
    },
    {
      id: 'state',
      header: 'State',
      belowOnPhone: true,
      cell: (change) =>
        change.failure_reason !== null ? (
          <span className="flex flex-col items-start gap-0.5">
            <Badge tone="danger">Failed</Badge>
            <span className="text-xs text-muted">{change.failure_reason}</span>
          </span>
        ) : change.executed_at !== null ? (
          <span className="flex items-center gap-1.5">
            <Badge tone="success">Done</Badge> <TimeAgo value={change.executed_at} />
          </span>
        ) : (
          <span className="flex flex-col items-start gap-0.5">
            {describeRepeat(change) !== undefined && !change.is_recurring ? (
              <Badge>Paused</Badge>
            ) : (
              <Badge tone="info">Waiting</Badge>
            )}
            {change.last_executed_at !== null && (
              <span className="text-xs text-muted">
                Last done <TimeAgo value={change.last_executed_at} />
              </span>
            )}
          </span>
        ),
    },
    { id: 'who', header: 'By', belowOnPhone: true, cell: ({ created_by: user }) => user?.first_name || user?.email || '–' },
    {
      id: 'remove',
      header: 'Remove',
      hideHeader: true,
      align: 'right',
      cell: (change) => (
        <span className="inline-flex gap-1">
          {change.executed_at === null && describeRepeat(change) !== undefined && (
            <IconButton
              size="sm"
              label={`${change.is_recurring ? 'Pause' : 'Resume'}: ${describePayload(change.payload)}`}
              icon={change.is_recurring ? <Pause size={14} aria-hidden /> : <Play size={14} aria-hidden />}
              disabled={repeat.isPending}
              onClick={() => repeat.mutate(change)}
            />
          )}
          <IconButton
            size="sm"
            label={`Remove: ${describePayload(change.payload)}`}
            icon={<Trash2 size={14} aria-hidden />}
            onClick={() => {
              remove.reset()
              setRemoving(change)
            }}
          />
        </span>
      ),
    },
  ]
  return (
    <Panel
      flush
      title="Scheduled changes"
      description="Changes that happen by themselves at a set time."
      actions={
        !flag.deleted && (
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
            Schedule a change
          </Button>
        )
      }
    >
      <DataTable
        label="Scheduled changes"
        columns={columns}
        rows={schedule.data?.results}
        rowKey={(change) => change.id}
        error={schedule.error}
        onRetry={() => void schedule.refetch()}
        defaultSort={{ column: 'when', descending: true }}
        empty={<EmptyState icon={<CalendarClock size={20} aria-hidden />} title="Nothing scheduled" />}
      />
      {adding && <ScheduleDialog flag={flag} onClose={() => setAdding(false)} />}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={removing?.executed_at === null ? 'Remove this scheduled change?' : 'Remove this entry?'}
        confirmLabel="Remove"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => removing && remove.mutate(removing.id)}
      >
        {removing?.executed_at === null ? 'The flag stays as it is.' : 'What it changed stays changed.'}
      </ConfirmDialog>
    </Panel>
  )
}

type Operation = SchedulePayload['operation']

/** The time in this browser, in the form that the input needs. */
function toLocalInput(date: Date): string {
  const two = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}T${two(date.getHours())}:${two(date.getMinutes())}`
}

function ScheduleDialog({ flag, onClose }: { flag: FeatureFlag; onClose: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const [operation, setOperation] = useState<Operation>('update_status')
  const [active, setActive] = useState(!flag.active)
  const [when, setWhen] = useState(() => toLocalInput(new Date(Date.now() + 3_600_000)))
  const [form, setForm] = useState<FlagForm>(() => ({ ...toForm(flag), conditions: [everybody()] }))
  const [repeat, setRepeat] = useState<Interval | 'never' | 'cron'>('never')
  const [cron, setCron] = useState('')
  const [until, setUntil] = useState('')
  const [problem, setProblem] = useState('')
  // A condition would be added again each time.
  const repeats = operation === 'add_release_condition' ? 'never' : repeat
  const variants = variantsOf(flag.filters)
  const create = useMutation({
    mutationFn: (body: NewScheduledChange) => createSchedule(teamId, flag.id, body),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: scheduleKey(teamId, flag.id) })
      toast.success('Change scheduled')
      onClose()
    },
  })
  const problems = findProblems(form)

  const toPayload = (): SchedulePayload => {
    if (operation === 'update_status') return { operation, value: active }
    if (operation === 'add_release_condition') return { operation, value: { groups: form.conditions } }
    const payloads = Object.fromEntries(
      form.variants.filter(({ payload }) => payload.trim() !== '').map(({ key, payload }) => [key, payload]),
    )
    return { operation, value: { variants: form.variants.map(({ payload: _, ...variant }) => variant), payloads } }
  }
  const submit = () => {
    const time = new Date(when)
    if (Number.isNaN(time.getTime())) return setProblem('Pick a date and a time.')
    if (time.getTime() <= Date.now()) return setProblem('Pick a time in the future.')
    const wrong =
      operation === 'add_release_condition'
        ? Object.values(problems.conditions)[0]
        : operation === 'update_variants'
          ? (Object.values(problems.variants)[0] ?? problems.variantSum)
          : undefined
    if (wrong !== undefined) return setProblem(wrong)
    const body: NewScheduledChange = { payload: toPayload(), scheduled_at: time.toISOString() }
    if (repeats !== 'never') {
      body.is_recurring = true
      if (repeats === 'cron') {
        if (cron.trim().split(/\s+/).length !== 5) return setProblem('A cron expression has five fields, such as 0 9 * * 1-5.')
        body.cron_expression = cron.trim()
      } else body.recurrence_interval = repeats
      if (until !== '') {
        const end = new Date(until)
        if (!(end.getTime() > time.getTime())) return setProblem('The end must be after the first time.')
        body.end_date = end.toISOString()
      }
    }
    setProblem('')
    create.mutate(body)
  }
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone

  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="Schedule a change">
      <form
        noValidate
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          submit()
        }}
      >
        {(problem !== '' || create.error) && <Banner tone="danger">{problem || create.error?.message}</Banner>}
        <Field label="Change">
          <Select
            options={[
              { value: 'update_status', label: 'Turn it on or off' },
              { value: 'add_release_condition', label: 'Add a condition', description: 'More people get it' },
              ...(variants.length > 0 ? [{ value: 'update_variants' as const, label: 'Change the variants' }] : []),
            ]}
            value={operation}
            onChange={setOperation}
          />
        </Field>
        {operation === 'update_status' && (
          <Field label="New state">
            <Select
              options={[
                { value: 'on', label: 'On' },
                { value: 'off', label: 'Off' },
              ]}
              value={active ? 'on' : 'off'}
              onChange={(next) => setActive(next === 'on')}
            />
          </Field>
        )}
        {operation === 'add_release_condition' && (
          <ConditionsEditor
            teamId={teamId}
            conditions={form.conditions}
            onChange={(conditions) => setForm({ ...form, conditions })}
            groupType={form.groupType}
            variants={variants.map(({ key }) => key)}
          />
        )}
        {operation === 'update_variants' && (
          <VariantsEditor
            variants={form.variants}
            onChange={(next) => setForm({ ...form, variants: next })}
            problems={hasProblems(problems) ? problems.variants : {}}
          />
        )}
        <Field label={repeats === 'never' ? 'Date and time' : 'First time'} hint={`In your time zone, ${zone}.`}>
          <Input type="datetime-local" value={when} onValueChange={setWhen} />
        </Field>
        {operation !== 'add_release_condition' && (
          <Field label="Repeat">
            <Select
              options={[
                { value: 'never', label: 'Never' },
                ...Object.entries(INTERVALS).map(([value, label]) => ({ value: value as Interval, label })),
                { value: 'cron', label: 'Cron expression', description: 'Such as every weekday at nine' },
              ]}
              value={repeat}
              onChange={setRepeat}
            />
          </Field>
        )}
        {repeats === 'cron' && (
          <Field
            label="Cron expression"
            hint="Minute, hour, day, month, weekday, in the time zone of the project. It counts from the first time on."
          >
            <Input value={cron} onValueChange={setCron} placeholder="0 9 * * 1-5" />
          </Field>
        )}
        {repeats !== 'never' && (
          <Field label="Until" hint="Leave it empty to go on without an end.">
            <Input type="datetime-local" value={until} onValueChange={setUntil} />
          </Field>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Schedule
          </Button>
        </DialogActions>
      </form>
    </Dialog>
  )
}
