import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useSaveSettings } from '@/app/prefs'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { Checkbox, Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { preflightQuery } from '@/features/auth/api'
import { formatDateTime } from '@/lib/format'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import {
  createReminder,
  deleteReminder,
  type Frequency,
  type Notifications,
  readNotifications,
  type Reminder,
  remindersQuery,
  storedNotifications,
  updateReminder,
} from './api'

export function NotificationsPage() {
  const me = useMe()
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? true
  return (
    <>
      <PageHeader title="Notifications" description={`Mails to ${me.email}. Only you see and change these.`} />
      <div className="flex flex-col gap-5">
        {!canMail && <Banner tone="warning">This server cannot send mails yet, so nothing of this arrives. Who runs it can set up a mail server.</Banner>}
        <Mails />
        <Projects />
        <Reminders />
      </div>
    </>
  )
}

function useNotifications() {
  const me = useMe()
  const current = readNotifications(me)
  const save = useSaveSettings()
  return {
    current,
    // An error is shown already, and the switch goes back.
    change: (part: Partial<Notifications>) => void save('notifications', { ...storedNotifications(me), ...current, ...part }).catch(() => undefined),
  }
}

const PIPELINES = [
  { value: 'none', label: 'None' },
  { value: 'own', label: 'Those that I have made' },
  { value: 'all', label: 'All of them' },
] as const

function Mails() {
  const { current, change } = useNotifications()
  const [failures, setFailures] = useState(String(current.pipeline_failures))
  return (
    <Panel title="Mails" description="From all projects that you can open, unless one is switched off below. Only those about mentions and new members come before you switch them on.">
      <div className="flex flex-col gap-4">
        <Switch
          label="Mentions"
          hint="When somebody writes @ and your name in a discussion."
          checked={current.mentions}
          onChange={(mentions) => change({ mentions })}
        />
        <Switch
          label="Errors assigned to you"
          hint="When somebody makes you responsible for an error."
          checked={current.issue_assigned}
          onChange={(issue_assigned) => change({ issue_assigned })}
        />
        <Field label="Failing destinations" hint="When one fails again and again, or was switched off for it.">
          <Select options={PIPELINES} value={current.pipeline_failed} onChange={(pipeline_failed) => change({ pipeline_failed })} />
        </Field>
        {current.pipeline_failed !== 'none' && (
          <div className="flex items-center gap-2">
            <label htmlFor="failures">After</label>
            <span className="w-20">
              <Input
                id="failures"
                type="number"
                min={1}
                max={9999}
                value={failures}
                onValueChange={setFailures}
                onBlur={() => {
                  const next = Math.round(Number(failures))
                  if (next >= 1 && next <= 9999) change({ pipeline_failures: next })
                  else setFailures(String(current.pipeline_failures))
                }}
              />
            </span>
            <span>failures in a row</span>
          </div>
        )}
        <Switch
          label="Weekly digest"
          hint="On Mondays: the dashboards, insights, flags and more that were made in the week."
          checked={current.weekly_digest}
          onChange={(weekly_digest) => change({ weekly_digest })}
        />
        <Switch
          label="Weekly summary of errors"
          hint="On Mondays: how many new errors there were, and the latest of them."
          checked={current.weekly_errors}
          onChange={(weekly_errors) => change({ weekly_errors })}
        />
        <Switch
          label="Weekly summary of web analytics"
          hint="On Mondays: visitors and page views, with the week before."
          checked={current.weekly_web}
          onChange={(weekly_web) => change({ weekly_web })}
        />
        <NewMembers />
      </div>
    </Panel>
  )
}

/** Each organisation by itself: somebody can look after one and only visit another. */
function NewMembers() {
  const { organizations } = useMe()
  const { current, change } = useNotifications()
  const off = current.member_joined_off
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 font-medium">New members</legend>
      <p className="text-xs text-muted">When somebody has accepted an invite to one of these organisations.</p>
      {organizations.map(({ id, name }) => (
        <Checkbox
          key={id}
          label={name}
          checked={!off.includes(id)}
          onChange={(isOn) => change({ member_joined_off: isOn ? off.filter((other) => other !== id) : [...off, id] })}
        />
      ))}
    </fieldset>
  )
}

function Projects() {
  const { organization } = useCurrentProject()
  const { current, change } = useNotifications()
  const muted = new Set(current.muted_teams)
  return (
    <Panel title="Projects" description={`Projects of ${organization.name} that send you mails. Others are chosen from inside of their organisation.`}>
      <div className="flex flex-col gap-2.5">
        {organization.teams.map(({ id, name, project_id }) => {
          const project = organization.projects.find((item) => item.id === project_id)
          const isOneOfMany = organization.teams.filter((item) => item.project_id === project_id).length > 1
          return (
            <Checkbox
              key={id}
              label={isOneOfMany ? `${project?.name ?? ''}, ${name}` : (project?.name ?? name)}
              checked={!muted.has(id)}
              onChange={(isOn) => change({ muted_teams: isOn ? current.muted_teams.filter((other) => other !== id) : [...current.muted_teams, id] })}
            />
          )
        })}
      </div>
    </Panel>
  )
}

const FREQUENCIES: { value: Frequency; label: string }[] = [
  { value: 'once', label: 'Once' },
  { value: 'daily', label: 'Every day' },
  { value: 'weekly', label: 'Every week' },
  { value: 'monthly', label: 'Every month' },
]

function Reminders() {
  const client = useQueryClient()
  const { team, project } = useCurrentProject()
  const reminders = useQuery(remindersQuery(team.id))
  const [editing, setEditing] = useState<Reminder | 'new' | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: remindersQuery(team.id).queryKey })
  const remove = useMutation({
    mutationFn: ({ id }: Reminder) => deleteReminder(team.id, id),
    onSuccess: async (_, { title, frequency, next_at }) => {
      await refresh()
      // One that has passed cannot be made again.
      if (next_at !== null && Date.parse(next_at) > Date.now()) {
        toast.undo('Reminder deleted', () => createReminder(team.id, { title, frequency, next_at }).then(refresh))
      } else toast.success('Reminder deleted')
    },
    onError: (error) => toast.error('The reminder could not be deleted', error.message),
  })
  return (
    <Panel
      title="Reminders"
      description={`A mail to yourself, such as to look at an experiment again. It leads to ${project.name}.`}
      flush
      actions={
        <Button icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
          New reminder
        </Button>
      }
    >
      {reminders.error ? (
        <ErrorState error={reminders.error} onRetry={() => void reminders.refetch()} />
      ) : !reminders.data ? (
        <div className="p-4">
          <Skeleton className="h-16 w-full" />
        </div>
      ) : reminders.data.length === 0 ? (
        <EmptyState title="No reminders yet">Write down what you want to be reminded of, and when.</EmptyState>
      ) : (
        <ul className="divide-y divide-line">
          {reminders.data.map((reminder) => (
            <li key={reminder.id} className="flex items-center gap-2 px-4 py-2">
              <div className="min-w-0 flex-1">
                <p className="wrap-anywhere">{reminder.title}</p>
                <p className="text-xs text-muted">
                  {FREQUENCIES.find(({ value }) => value === reminder.frequency)?.label}
                  {reminder.next_at === null ? ', sent' : `, next on ${formatDateTime(reminder.next_at, team.timezone)}`}
                </p>
              </div>
              <IconButton size="sm" label={`Change ${reminder.title}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(reminder)} />
              <IconButton
                size="sm"
                label={`Delete ${reminder.title}`}
                loading={remove.isPending && remove.variables.id === reminder.id}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => remove.mutate(reminder)}
              />
            </li>
          ))}
        </ul>
      )}
      {editing !== null && <ReminderDialog reminder={editing === 'new' ? null : editing} onClose={() => setEditing(null)} onSaved={refresh} />}
    </Panel>
  )
}

/** Tomorrow at nine, by the clock of the project. */
const usualTime = (timeZone: string) => `${toLocalInput(new Date(Date.now() + 86_400_000), timeZone).slice(0, 10)}T09:00`

function ReminderDialog({ reminder, onClose, onSaved }: { reminder: Reminder | null; onClose: () => void; onSaved: () => Promise<unknown> }) {
  const { team } = useCurrentProject()
  const [at, setAt] = useState(() => (reminder?.next_at ? toLocalInput(reminder.next_at, team.timezone) : usualTime(team.timezone)))
  const [frequency, setFrequency] = useState<Frequency>(reminder?.frequency ?? 'once')
  const save = useMutation({
    mutationFn: ({ title }: { title: string }) => {
      const body = { title, frequency, next_at: fromLocalInput(at, team.timezone).toISOString() }
      return reminder ? updateReminder(team.id, reminder.id, body) : createReminder(team.id, body)
    },
    onSuccess: async () => {
      await onSaved()
      onClose()
      toast.success('Reminder saved')
    },
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={reminder ? 'Change reminder' : 'New reminder'}>
      <Form<{ title: string }> onSubmit={save.mutate} error={save.error}>
        <TextField label="Remind me of" name="title" defaultValue={reminder?.title ?? ''} required autoFocus maxLength={400} autoComplete="off" />
        <Field label="When" name="next_at" hint={`In the time zone of the project, ${team.timezone}.`}>
          <Input type="datetime-local" value={at} onValueChange={setAt} required />
        </Field>
        <Field label="How often">
          <Select options={FREQUENCIES} value={frequency} onChange={setFrequency} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
