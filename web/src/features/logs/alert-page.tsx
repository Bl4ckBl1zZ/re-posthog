import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { Bell, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe, useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import {
  addDestination,
  type Alert,
  type AlertCheck,
  alertsKey,
  destinationsQuery,
  removeDestination,
} from '@/features/alerts/api'
import { StateBadge } from '@/features/alerts/status'
import { formatDateTime, formatNumber } from '@/lib/format'

import { AddDestination, ConfigureFields, DestinationList, NotifyFields, TriggerFields } from './alert-fields'
import { DeleteAlert, SNOOZES, Timeline, useAlertChange } from './alerts-page'
import { dayQuery, type Draft, logsOf, problemOf, toDraft } from './log-alerts'
import { saveAlert } from './save-alert'

const route = getRouteApi('/signed-in/project/$teamId/logs/alerts/$alertId')

export function LogsAlertPage() {
  const teamId = useTeamId()
  const { alertId } = route.useParams()
  const alert = useQuery(dayQuery(teamId, alertId))
  if (alert.error && !alert.data) return <ErrorState isPage error={alert.error} onRetry={() => void alert.refetch()} />
  if (!alert.data) return <LoadingState />
  if (logsOf(alert.data) === null) {
    return (
      <EmptyState
        isPage
        icon={<Bell size={20} aria-hidden />}
        title="This alert is not one of the form for logs"
        action={
          <LinkButton to="/project/$teamId/alerts" params={{ teamId }} search={{ alert: alertId }}>
            Open it at the alerts
          </LinkButton>
        }
      >
        It watches SQL of its own.
      </EmptyState>
    )
  }
  return <Page key={alertId} alert={alert.data} />
}

const HISTORY: Column<AlertCheck>[] = [
  { id: 'time', header: 'Time', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
  { id: 'state', header: 'State', cell: ({ state }) => <StateBadge state={state} /> },
  { id: 'value', header: 'Value', align: 'right', cell: ({ calculated_value: value }) => (value === null ? '' : formatNumber(value)) },
  {
    id: 'text',
    header: 'What happened',
    belowOnPhone: true,
    cell: ({ error, triggered_metadata }) => <span className="wrap-anywhere">{error?.message ?? triggered_metadata?.breaches?.join(' ')}</span>,
  },
  {
    id: 'sent',
    header: 'Messages',
    belowOnPhone: true,
    cell: ({ deliveries }) => <span className="wrap-anywhere">{deliveries.map(({ display_label, status }) => `${display_label} (${status})`).join(', ')}</span>,
  },
]

function Page({ alert }: { alert: Alert }) {
  const teamId = useTeamId()
  const me = useMe()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [saved, setSaved] = useState(() => toDraft(alert, {}, me.uuid))
  const [draft, setDraft] = useState(saved)
  const [leaving, setLeaving] = useState(false)
  const change = useAlertChange()
  const onChange = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const isDirty = JSON.stringify(draft) !== JSON.stringify(saved)
  const changed = () => queryClient.invalidateQueries({ queryKey: alertsKey(teamId) })
  const save = useMutation({
    mutationFn: async (next: Draft) => {
      await saveAlert(teamId, next, alert)
      return next
    },
    onSuccess: (next) => {
      setSaved(next)
      void changed()
      toast.success('Alert saved')
    },
  })
  const problem = draft.name.trim() === '' ? 'Give it a name.' : problemOf(draft)
  return (
    <>
      <UnsavedGuard when={isDirty} />
      <SceneHeader
        name={alert.name || 'Untitled alert'}
        back={
          <Link to="/project/$teamId/logs/alerts" params={{ teamId }} className="hover:underline">
            Alerts
          </Link>
        }
        onRename={async (name) => {
          await change.mutateAsync({ id: alert.id, name })
          setSaved((before) => ({ ...before, name }))
          onChange({ name })
        }}
        actions={
          <>
            <Switch label="Enabled" checked={alert.enabled} disabled={change.isPending} onChange={(enabled) => change.mutate({ id: alert.id, enabled })} />
            {alert.snoozed_until ? (
              <Button loading={change.isPending} onClick={() => change.mutate({ id: alert.id, snoozed_until: null })}>
                Unsnooze
              </Button>
            ) : (
              <Menu align="end" trigger={<Button disabled={!alert.enabled}>Snooze</Button>}>
                {SNOOZES.map(({ value, label }) => (
                  <MenuItem key={value} onSelect={() => change.mutate({ id: alert.id, snoozed_until: value })}>
                    {label}
                  </MenuItem>
                ))}
              </Menu>
            )}
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setLeaving(true)}>
              Delete
            </Button>
          </>
        }
      />
      <div className="mb-4 flex flex-wrap items-center gap-x-6 gap-y-2">
        <StateBadge state={alert.state} enabled={alert.enabled} />
        {alert.snoozed_until && <span className="text-muted">until {formatDateTime(alert.snoozed_until)}</span>}
        <span>
          <span className="text-muted">Last value</span> {alert.last_value === null ? 'None' : formatNumber(alert.last_value)}
        </span>
        <span>
          <span className="text-muted">Last checked</span> <TimeAgo value={alert.last_checked_at} />
        </span>
        <Timeline checks={alert.checks} />
      </div>
      <div className="flex flex-col gap-4">
        <div className="grid items-start gap-4 lg:grid-cols-2">
          <Panel title="Configure">
            <ConfigureFields draft={draft} onChange={onChange} />
          </Panel>
          <Panel title="Trigger">
            <TriggerFields draft={draft} onChange={onChange} />
          </Panel>
        </div>
        <Panel title="Notifications">
          <div className="flex flex-col gap-4">
            <NotifyFields draft={draft} onChange={onChange} />
            <Destinations alert={alert} onChanged={changed} />
          </div>
        </Panel>
        {save.error && <Banner tone="danger">{save.error.message}</Banner>}
        {isDirty && (
          <div className="sticky bottom-0 z-10 flex items-center gap-2 border-t border-line bg-page py-3">
            <Button variant="primary" loading={save.isPending} disabled={problem !== null} onClick={() => save.mutate(draft)}>
              Save changes
            </Button>
            <Button onClick={() => setDraft(saved)}>Discard</Button>
            {problem && <span className="text-warning">{problem}</span>}
          </div>
        )}
        <Panel flush title="History" description="The checks of the last 24 hours.">
          <DataTable
            label="History"
            columns={HISTORY}
            rows={alert.checks}
            rowKey={({ id }) => id}
            {...(alert.checks.length > 20 && { height: '30rem' })}
            empty={<EmptyState title="Not checked yet">The first check comes within a minute or two.</EmptyState>}
          />
        </Panel>
      </div>
      <DeleteAlert
        alert={leaving ? alert : null}
        onClose={() => setLeaving(false)}
        onDeleted={() => void navigate({ to: '/project/$teamId/logs/alerts', params: { teamId }, ignoreBlocker: true })}
      />
    </>
  )
}

function Destinations({ alert, onChanged }: { alert: Alert; onChanged: () => Promise<unknown> }) {
  const teamId = useTeamId()
  const destinations = useQuery(destinationsQuery(teamId, alert.id))
  const add = useMutation({
    mutationFn: (body: Parameters<typeof addDestination>[2]) => addDestination(teamId, alert.id, body),
    onSuccess: onChanged,
    onError: (error) => void toast.error(error.message),
  })
  const remove = useMutation({
    mutationFn: (id: string) => removeDestination(teamId, alert.id, id),
    onSuccess: onChanged,
    onError: (error) => void toast.error(error.message),
  })
  return (
    <>
      {destinations.error && <Banner tone="danger">{destinations.error.message}</Banner>}
      <DestinationList
        items={(destinations.data ?? []).map(({ id, type, webhook_url }) => ({ id, type, address: webhook_url }))}
        onRemove={remove.mutate}
      />
      <AddDestination onAdd={add.mutate} pending={add.isPending} />
    </>
  )
}
