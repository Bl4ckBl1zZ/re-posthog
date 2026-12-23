import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { MovedNote, SlackAddress } from '@/components/moved-note'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { LossBanner } from '@/features/insights/loss'
import { formatDateTime, formatNumber } from '@/lib/format'

import { AlertDialog } from './alert-form'
import {
  addDestination,
  type Alert,
  type AlertCheck,
  alertQuery,
  alertsKey,
  deleteAlert,
  DESTINATIONS,
  destinationsQuery,
  type DestinationType,
  INTERVALS,
  removeDestination,
  testAlert,
  updateAlert,
} from './api'
import { SentBadge, StateBadge } from './status'

const SNOOZES = [
  { value: '1h', label: 'For 1 hour' },
  { value: '4h', label: 'For 4 hours' },
  { value: '1d', label: 'For 1 day' },
  { value: '1w', label: 'For 1 week' },
]

export function AlertDetails({ id, onDeleted }: { id: string; onDeleted: () => void }) {
  const alert = useQuery(alertQuery(useTeamId(), id))
  if (alert.error && !alert.data) return <ErrorState error={alert.error} onRetry={() => void alert.refetch()} />
  if (!alert.data) return <LoadingState />
  return <Details alert={alert.data} onDeleted={onDeleted} />
}

function Details({ alert, onDeleted }: { alert: Alert; onDeleted: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey: alertsKey(teamId) })
  const failed = (error: Error) => void toast.error(error.message)
  const change = useMutation({
    mutationFn: (body: Parameters<typeof updateAlert>[2]) => updateAlert(teamId, alert.id, body),
    onSuccess: refresh,
    onError: failed,
  })
  const test = useMutation({
    mutationFn: () => testAlert(teamId, alert.id),
    onSuccess: ({ failed_delivery_channels }) => {
      if (failed_delivery_channels.length > 0) toast.error('This server cannot send e-mail. The chats get a test.')
      else toast.success('A test is on its way')
    },
    onError: failed,
  })
  const remove = useMutation({
    mutationFn: () => deleteAlert(teamId, alert.id),
    onSuccess: async () => {
      onDeleted()
      await refresh()
      toast.success('Alert deleted')
    },
  })
  const interval = INTERVALS.find(({ value }) => value === alert.calculation_interval)?.label

  return (
    <div className="flex flex-col gap-6">
      {alert.moved_note !== null && (
        <MovedNote note={alert.moved_note} start={() => change.mutate({ enabled: true })} pending={change.isPending} />
      )}
      <div className="flex flex-wrap items-center gap-2">
        <StateBadge state={alert.state} enabled={alert.enabled} />
        {alert.state === 'Snoozed' && alert.snoozed_until ? (
          <>
            <span className="text-muted">until {formatDateTime(alert.snoozed_until)}</span>
            <Button size="sm" loading={change.isPending} onClick={() => change.mutate({ snoozed_until: null })}>
              Wake up
            </Button>
          </>
        ) : (
          alert.enabled && (
            <Menu trigger={<Button size="sm">Snooze</Button>}>
              {SNOOZES.map(({ value, label }) => (
                <MenuItem key={value} onSelect={() => change.mutate({ snoozed_until: value })}>
                  {label}
                </MenuItem>
              ))}
            </Menu>
          )
        )}
        <Button size="sm" loading={test.isPending} onClick={() => test.mutate()}>
          Send a test
        </Button>
        <Button size="sm" onClick={() => setEditing(true)}>
          Change
        </Button>
        <IconButton size="sm" label="Delete alert" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(true)} />
      </div>
      <LossBanner loss={alert.insight.import_loss} />
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        <dt className="text-muted">Insight</dt>
        <dd className="wrap-anywhere">{alert.insight_display_name}</dd>
        <dt className="text-muted">Last value</dt>
        <dd>{alert.last_value === null ? 'None' : formatNumber(alert.last_value)}</dd>
        <dt className="text-muted">Checked</dt>
        <dd>{interval}</dd>
        <dt className="text-muted">Next check</dt>
        <dd>{alert.next_check_at ? <TimeAgo value={alert.next_check_at} /> : 'None'}</dd>
        <dt className="text-muted">E-mail to</dt>
        <dd className="wrap-anywhere">{alert.subscribed_users.map(({ email }) => email).join(', ') || 'Nobody'}</dd>
      </dl>
      <Switch
        label="On"
        hint="An alert that is off is not checked."
        checked={alert.enabled}
        disabled={change.isPending}
        onChange={(enabled) => change.mutate({ enabled })}
      />
      <Destinations alert={alert} onChanged={refresh} />
      <section>
        <h3 className="pb-2 font-semibold">History</h3>
        {alert.checks.length === 0 ? (
          <p className="text-muted">Not checked yet. The first check comes within a minute or two.</p>
        ) : (
          <ul className="divide-y divide-line border-y border-line" aria-label="History">
            {alert.checks.map((check) => (
              <Check key={check.id} check={check} />
            ))}
          </ul>
        )}
        {(alert.checks_total ?? 0) > alert.checks.length && (
          <p className="pt-2 text-xs text-muted">The latest {alert.checks.length} checks. All are kept for 14 days.</p>
        )}
      </section>
      {editing && (
        <AlertDialog
          alert={alert}
          onClose={() => setEditing(false)}
          onSaved={() => {
            setEditing(false)
            void refresh()
            toast.success('Alert saved')
          }}
        />
      )}
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={`Delete ${alert.name || 'alert'}?`}
        confirmLabel="Delete alert"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        Its history is lost as well. This cannot be undone.
      </ConfirmDialog>
    </div>
  )
}

function Check({ check }: { check: AlertCheck }) {
  const texts = check.error?.message ? [check.error.message] : (check.triggered_metadata?.breaches ?? [])
  return (
    <li className="flex flex-col gap-1 py-2">
      <div className="flex items-center gap-2">
        <StateBadge state={check.state} />
        {check.calculated_value !== null && <span>{formatNumber(check.calculated_value)}</span>}
        <span className="ml-auto text-muted">
          <TimeAgo value={check.created_at} />
        </span>
      </div>
      {texts.map((text) => (
        <p key={text} className="wrap-anywhere text-muted">
          {text}
        </p>
      ))}
      {check.deliveries.map(({ display_label, status, error }) => (
        <p key={display_label} className="flex flex-wrap items-center gap-2 text-xs">
          <SentBadge status={status} />
          <span className="wrap-anywhere">{display_label}</span>
          {error && <span className="text-muted">{error}</span>}
        </p>
      ))}
    </li>
  )
}

function Destinations({ alert, onChanged }: { alert: Alert; onChanged: () => Promise<unknown> }) {
  const teamId = useTeamId()
  const destinations = useQuery(destinationsQuery(teamId, alert.id))
  const [type, setType] = useState<DestinationType>('slack')
  const [address, setAddress] = useState('')
  const add = useMutation({
    mutationFn: (body: Parameters<typeof addDestination>[2]) => addDestination(teamId, alert.id, body),
    onSuccess: async () => {
      setAddress('')
      await onChanged()
      toast.success('Added')
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => removeDestination(teamId, alert.id, id),
    onSuccess: onChanged,
    onError: (error) => void toast.error(error.message),
  })
  const label = (value: DestinationType) => DESTINATIONS.find((item) => item.value === value)?.label ?? value
  return (
    <section className="flex flex-col gap-3">
      <h3 className="font-semibold">Chats and webhooks</h3>
      {destinations.error && <Banner tone="danger">{destinations.error.message}</Banner>}
      {destinations.data && destinations.data.length > 0 && (
        <ul className="divide-y divide-line border-y border-line" aria-label="Chats and webhooks">
          {destinations.data.map((destination) => (
            <li key={destination.id} className="flex flex-wrap items-center gap-2 py-1.5">
              <span className="font-medium">{label(destination.type)}</span>
              <span className="min-w-0 flex-1 truncate text-muted">{destination.webhook_url}</span>
              <IconButton
                size="sm"
                label={`Remove ${label(destination.type)} ${destination.webhook_url}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => remove.mutate(destination.id)}
              />
              {destination.needs_address && (
                <div className="flex w-full flex-col gap-2">
                  <p>PostHog posted to {destination.webhook_url} with its own app. It gets nothing until it has an address.</p>
                  <SlackAddress
                    channel={destination.webhook_url}
                    action="Save"
                    save={(webhook_url) => add.mutate({ type: destination.type, webhook_url, replaces: destination.id })}
                    pending={add.isPending}
                    error={add.variables?.replaces === destination.id ? add.error : null}
                  />
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      <Form<object>
        onSubmit={() => add.mutate({ type, webhook_url: address })}
        error={add.variables?.replaces === undefined ? add.error : null}
      >
        <div className="grid gap-3 sm:grid-cols-[10rem_1fr]">
          <Field label="Send to" name="type">
            <Select options={DESTINATIONS} value={type} onChange={setType} />
          </Field>
          <TextField
            label="Webhook address"
            name="webhook_url"
            type="url"
            required
            autoComplete="off"
            hint="It is a secret, so only its host is shown later."
            value={address}
            onValueChange={setAddress}
          />
        </div>
        <div>
          <Button type="submit" loading={add.isPending}>
            Add
          </Button>
        </div>
      </Form>
    </section>
  )
}
