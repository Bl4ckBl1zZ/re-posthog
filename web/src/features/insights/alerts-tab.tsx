import { useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Button, LinkButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { AlertDialog } from '@/features/alerts/alert-form'
import { type Alert, alertsKey, alertsPath, deleteAlert, intervalOf, isOnLogs, testAlert, updateAlert } from '@/features/alerts/api'
import { StateBadge } from '@/features/alerts/status'

const nameOf = ({ name }: Pick<Alert, 'name'>) => name || 'Untitled alert'

/** All alerts, as a tab of the list of insights. */
export function AlertsTab() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { rows, error, refetch, more } = usePages<Alert>([...alertsKey(teamId), 'list', {}], alertsPath(teamId), {})
  /** The open one, or `null` for a new one. */
  const [editing, setEditing] = useState<Alert | null | undefined>(undefined)
  const [deleting, setDeleting] = useState<Alert | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: alertsKey(teamId) })
  const onError = (failure: Error) => void toast.error(failure.message)
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => updateAlert(teamId, id, { enabled }),
    onSuccess: refresh,
    onError,
  })
  const test = useMutation({
    mutationFn: (id: string) => testAlert(teamId, id),
    onSuccess: ({ failed_delivery_channels }) => {
      if (failed_delivery_channels.length > 0) toast.error('This server cannot send e-mail. The chats get a test.')
      else toast.success('A test is on its way')
    },
    onError,
  })
  const remove = useMutation({
    mutationFn: (alert: Alert) => deleteAlert(teamId, alert),
    onSuccess: async () => {
      setDeleting(null)
      await refresh()
      toast.success('Alert deleted')
    },
  })
  const columns: Column<Alert>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (alert) =>
        isOnLogs(alert) ? (
          <Link to="/project/$teamId/logs/alerts/$alertId" params={{ teamId, alertId: alert.id }} className="font-medium wrap-anywhere hover:underline">
            {nameOf(alert)}
          </Link>
        ) : (
          <button type="button" onClick={() => setEditing(alert)} className="rounded-sm text-left font-medium wrap-anywhere hover:underline">
            {nameOf(alert)}
          </button>
        ),
    },
    { id: 'state', header: 'Status', cell: ({ state, enabled }) => <StateBadge state={state} enabled={enabled} /> },
    { id: 'interval', header: 'Interval', belowOnPhone: true, cell: ({ calculation_interval }) => intervalOf(calculation_interval).label },
    { id: 'checked', header: 'Last checked', belowOnPhone: true, cell: ({ last_checked_at }) => <TimeAgo value={last_checked_at} empty="N/A" /> },
    { id: 'notified', header: 'Last notified', belowOnPhone: true, cell: ({ last_notified_at }) => <TimeAgo value={last_notified_at} empty="N/A" /> },
    { id: 'creator', header: 'Created by', belowOnPhone: true, cell: ({ created_by }) => <Author of={created_by} /> },
    {
      id: 'insight',
      header: 'Insight',
      belowOnPhone: true,
      cell: ({ insight: { short_id }, insight_display_name }) => (
        <Link to="/project/$teamId/insights/$shortId" params={{ teamId, shortId: short_id }} className="font-medium wrap-anywhere hover:underline">
          {insight_display_name}
        </Link>
      ),
    },
    {
      id: 'enabled',
      header: 'Enabled',
      cell: (alert) => (
        <Switch
          label={<span className="sr-only">{`${alert.enabled ? 'Disable' : 'Enable'} ${nameOf(alert)}`}</span>}
          checked={alert.enabled}
          disabled={toggle.isPending}
          onChange={(enabled) => toggle.mutate({ id: alert.id, enabled })}
        />
      ),
    },
  ]
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2 pb-3">
        <p className="text-muted">Get told when a number leaves its limits, rises, falls or looks unusual.</p>
        <span className="flex gap-2">
          <LinkButton size="sm" to="/project/$teamId/alerts" params={{ teamId }}>
            Search and filter
          </LinkButton>
          <Button size="sm" onClick={() => setEditing(null)}>
            New alert
          </Button>
        </span>
      </div>
      <Panel flush>
        <DataTable
          label="Alerts"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          error={error}
          onRetry={refetch}
          more={more}
          rowMenu={(alert) => [
            (alert.subscribed_users.length > 0 || alert.destination_count > 0) && { label: 'Test delivery', onSelect: () => test.mutate(alert.id) },
            { label: 'Delete', danger: true, onSelect: () => setDeleting(alert) },
          ]}
          empty={<EmptyState title="No alerts yet">Choose “New alert” here, or “Alerts” on an insight.</EmptyState>}
        />
      </Panel>
      {editing !== undefined && (
        <AlertDialog
          key={editing?.id ?? 'new'}
          alert={editing}
          onClose={() => setEditing(undefined)}
          onSaved={() => {
            toast.success(editing ? 'Alert saved' : 'Alert created')
            setEditing(undefined)
            void refresh()
          }}
          onDeleted={() => setEditing(undefined)}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (open) return
          setDeleting(null)
          remove.reset()
        }}
        title={`Delete "${deleting ? nameOf(deleting) : ''}"?`}
        confirmLabel="Delete"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        The alert goes for good, with its history.
      </ConfirmDialog>
    </>
  )
}
