import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { Bell, EllipsisVertical, History, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { type Alert, type AlertCheck, alertsKey, updateAlert } from '@/features/alerts/api'
import { StateBadge } from '@/features/alerts/status'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { AlertWizard } from './alert-wizard'
import { dayQuery, describeTrigger, logAlertsQuery, logsOf } from './log-alerts'
import { LogsScene } from './logs-scene'
import { removeAlert } from './save-alert'

export const SNOOZES = [
  { value: '1h', label: 'Snooze for 1 hour' },
  { value: '4h', label: 'Snooze for 4 hours' },
  { value: '1d', label: 'Snooze for 1 day' },
  { value: '1w', label: 'Snooze for 1 week' },
]

/** Changes an alert at once, from the list or its page. */
export function useAlertChange() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, ...body }: { id: string } & Parameters<typeof updateAlert>[2]) => updateAlert(teamId, id, body),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: alertsKey(teamId) }),
    onError: (error) => void toast.error(error.message),
  })
}

export function DeleteAlert({ alert, onClose, onDeleted }: { alert: Alert | null; onClose: () => void; onDeleted?: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const remove = useMutation({
    mutationFn: (one: Alert) => removeAlert(teamId, one),
    onSuccess: async () => {
      onClose()
      onDeleted?.()
      await queryClient.invalidateQueries({ queryKey: alertsKey(teamId) })
      toast.success('Alert deleted')
    },
  })
  return (
    <ConfirmDialog
      open={alert !== null}
      onOpenChange={(open) => !open && onClose()}
      title={`Delete ${alert?.name ?? ''}?`}
      confirmLabel="Delete alert"
      pending={remove.isPending}
      error={remove.error}
      onConfirm={() => alert && remove.mutate(alert)}
    >
      Its history is lost as well. This cannot be undone.
    </ConfirmDialog>
  )
}

const HOURS = 24
/** One part for each hour: red if it fired, yellow if a check failed, and grey without a check. */
export function Timeline({ checks }: { checks: readonly AlertCheck[] }) {
  const now = Date.now()
  const hours = Array.from({ length: HOURS }, (_, index) => {
    const own = checks.filter(({ created_at }) => Math.floor((now - Date.parse(created_at)) / 3_600_000) === HOURS - 1 - index)
    if (own.length === 0) return 'none'
    if (own.some(({ state }) => state === 'Firing')) return 'firing'
    return own.some(({ state }) => state === 'Errored') ? 'errored' : 'fine'
  })
  const count = (kind: string) => hours.filter((hour) => hour === kind).length
  return (
    <span
      role="img"
      aria-label={`Last 24 hours: fired in ${plural(count('firing'), 'hour')}, failed in ${plural(count('errored'), 'hour')}`}
      className="flex h-4 w-32 gap-px"
    >
      {hours.map((hour, index) => (
        <span
          key={index}
          className={cx('flex-1 rounded-[1px]', hour === 'firing' ? 'bg-danger' : hour === 'errored' ? 'bg-warning' : hour === 'fine' ? 'bg-success' : 'bg-sunken')}
        />
      ))}
    </span>
  )
}

function Day({ id }: { id: string }) {
  const { data } = useQuery(dayQuery(useTeamId(), id))
  return <Timeline checks={data?.checks ?? []} />
}

const nameOf = (alert: Alert) => alert.name || 'Untitled alert'

export function LogsAlertsPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const alerts = useQuery(logAlertsQuery(teamId))
  const change = useAlertChange()
  const [isNew, setNew] = useState(false)
  const [by, setBy] = useState('all')
  const [leaving, setLeaving] = useState<Alert | null>(null)
  const people = new Map((alerts.data ?? []).flatMap(({ created_by }) => (created_by ? [[String(created_by.id), created_by.first_name || created_by.email]] : [])))
  const rows = alerts.data?.filter(({ created_by }) => by === 'all' || String(created_by?.id) === by)
  const open = (alertId: string) => void navigate({ to: '/project/$teamId/logs/alerts/$alertId', params: { teamId, alertId } })
  const columns: Column<Alert>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: nameOf,
      cell: (alert) => (
        <Link
          to="/project/$teamId/logs/alerts/$alertId"
          params={{ teamId, alertId: alert.id }}
          className="font-medium text-accent wrap-anywhere hover:underline"
        >
          {nameOf(alert)}
        </Link>
      ),
    },
    { id: 'status', header: 'Status', sortValue: ({ state }) => state, cell: (alert) => <StateBadge state={alert.state} enabled={alert.enabled} /> },
    {
      id: 'threshold',
      header: 'Threshold',
      belowOnPhone: true,
      cell: (alert) => {
        const logs = logsOf(alert)
        return logs && describeTrigger(logs.trigger)
      },
    },
    {
      id: 'checked',
      header: 'Last checked',
      belowOnPhone: true,
      sortValue: ({ last_checked_at }) => last_checked_at,
      cell: ({ last_checked_at }) => <TimeAgo value={last_checked_at} />,
    },
    { id: 'next', header: 'Next check', belowOnPhone: true, cell: ({ enabled, next_check_at }) => enabled && <TimeAgo value={next_check_at} empty="Soon" /> },
    { id: 'day', header: 'Last 24h', belowOnPhone: true, cell: ({ id }) => <Day id={id} /> },
    {
      id: 'notifications',
      header: 'Notifications',
      belowOnPhone: true,
      cell: ({ subscribed_users, destination_count }) =>
        [
          ...(subscribed_users.length > 0 ? [plural(subscribed_users.length, 'e-mail')] : []),
          ...(destination_count > 0 ? [plural(destination_count, 'chat')] : []),
        ].join(', ') || <span className="text-muted">None</span>,
    },
    { id: 'by', header: 'Created by', belowOnPhone: true, cell: ({ created_by }) => created_by && (created_by.first_name || created_by.email) },
    {
      id: 'enabled',
      header: 'Enabled',
      cell: (alert) => (
        <button
          type="button"
          role="switch"
          aria-checked={alert.enabled}
          aria-label={`${nameOf(alert)} is on`}
          disabled={change.isPending}
          onClick={() => change.mutate({ id: alert.id, enabled: !alert.enabled })}
          className={cx('flex h-4.5 w-8 items-center rounded-full p-0.5 transition-colors disabled:opacity-50', alert.enabled ? 'justify-end bg-accent' : 'bg-muted')}
        >
          <span aria-hidden className="size-3.5 rounded-full bg-surface" />
        </button>
      ),
    },
    {
      id: 'menu',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (alert) => (
        <Menu align="end" trigger={<IconButton size="sm" label={`More for ${nameOf(alert)}`} icon={<EllipsisVertical size={14} aria-hidden />} />}>
          <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => open(alert.id)}>
            Edit
          </MenuItem>
          <MenuItem icon={<History size={14} aria-hidden />} onSelect={() => open(alert.id)}>
            View history
          </MenuItem>
          <MenuSeparator />
          {alert.snoozed_until ? (
            <MenuItem onSelect={() => change.mutate({ id: alert.id, snoozed_until: null })}>Unsnooze</MenuItem>
          ) : (
            SNOOZES.map(({ value, label }) => (
              <MenuItem key={value} disabled={!alert.enabled} onSelect={() => change.mutate({ id: alert.id, snoozed_until: value })}>
                {label}
              </MenuItem>
            ))
          )}
          <MenuSeparator />
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setLeaving(alert)}>
            Delete
          </MenuItem>
        </Menu>
      ),
    },
  ]
  return (
    <LogsScene tab="alerts">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <Select
          inline
          aria-label="Created by"
          options={[{ value: 'all', label: 'Created by anyone' }, ...[...people].map(([value, label]) => ({ value, label: `Created by ${label}` }))]}
          value={by}
          onChange={setBy}
        />
        <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setNew(true)}>
          New alert
        </Button>
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Alerts on logs"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          defaultSort={{ column: 'name', descending: false }}
          error={alerts.error}
          onRetry={() => void alerts.refetch()}
          empty={
            <EmptyState icon={<Bell size={20} aria-hidden />} title="No alerts yet">
              An alert counts the logs that match filters, and tells you when there are too many or too few.
            </EmptyState>
          }
        />
      </div>
      <p className="mt-3 text-muted">
        Alerts with SQL of their own are at{' '}
        <Link to="/project/$teamId/alerts" params={{ teamId }} className="text-accent hover:underline">
          Alerts
        </Link>
        .
      </p>
      {isNew && <AlertWizard onClose={() => setNew(false)} />}
      <DeleteAlert alert={leaving} onClose={() => setLeaving(null)} />
    </LogsScene>
  )
}
