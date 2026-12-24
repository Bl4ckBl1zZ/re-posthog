import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions, Navigate } from '@tanstack/react-router'
import { Bell, Ellipsis, Plus, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable, type Sort } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useListMemory } from '@/lib/list-memory'
import { useSearchText } from '@/lib/search-text'

import { AlertDialog } from './alert-form'
import { type Alert, alertQuery, alertsKey, alertsPath, deleteAlert, intervalOf, isOnLogs, testAlert, updateAlert } from './api'
import { CreatedBy, ListFilters } from './created-by'
import type { AlertsSearch } from './routes'
import { StateBadge } from './status'

const route = getRouteApi('/signed-in/project/$teamId/alerts')

const toSort = (order: string | undefined): Sort | undefined =>
  order === undefined ? undefined : { column: order.replace('-', ''), descending: order.startsWith('-') }

const nameOf = ({ name }: Pick<Alert, 'name'>) => name || 'Untitled alert'

export function AlertsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const search = route.useSearch()
  const { alert: open, insight, dashboard, created_by, order } = search
  const navigate = route.useNavigate()
  const [creating, setCreating] = useState(false)
  const [deleting, setDeleting] = useState<Alert | null>(null)
  useListMemory<AlertsSearch>({
    key: 'alerts',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['search', 'created_by', 'order'],
  })
  // A dialog may have been opened since, which holds other changes of the address back.
  const [text, setText] = useSearchText(search.search, (next) =>
    void navigate({ search: (now) => ({ ...now, search: next }), replace: true, ignoreBlocker: true }),
  )
  const wanted = search.search?.trim() ?? ''
  const query = {
    ...(insight !== undefined && { insight }),
    ...(dashboard !== undefined && { dashboard }),
    ...(wanted !== '' && { search: wanted }),
    ...(created_by !== undefined && { created_by }),
    ...(order !== undefined && { order }),
  }
  const alerts = usePages<Alert>([...alertsKey(teamId), 'list', query], alertsPath(teamId), query)
  const listed = alerts.rows?.find(({ id }) => id === open)
  // From a link in a mail, it can be on a later page or behind a filter.
  const linked = useQuery({ ...alertQuery(teamId, open ?? ''), enabled: open !== undefined && listed === undefined })
  const opened = listed ?? (open === undefined ? undefined : linked.data)
  const refresh = () => client.invalidateQueries({ queryKey: alertsKey(teamId) })
  // The dialog, which keeps people on the page, is only just closing.
  const show = (alert: string | undefined) => void navigate({ search: { ...search, alert }, ignoreBlocker: true })
  const failed = (error: Error) => void toast.error(error.message)
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => updateAlert(teamId, id, { enabled }),
    onSuccess: refresh,
    onError: failed,
  })
  const test = useMutation({
    mutationFn: (id: string) => testAlert(teamId, id),
    onSuccess: ({ failed_delivery_channels }) => {
      if (failed_delivery_channels.length > 0) toast.error('This server cannot send e-mail. The chats get a test.')
      else toast.success('A test is on its way')
    },
    onError: failed,
  })
  const remove = useMutation({
    mutationFn: (alert: Alert) => deleteAlert(teamId, alert),
    onSuccess: async () => {
      setDeleting(null)
      await refresh()
      toast.success('Alert deleted')
    },
  })
  const isFiltering = wanted !== '' || created_by !== undefined || insight !== undefined || dashboard !== undefined
  const columns: Column<Alert>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: ({ name }) => name,
      cell: (alert) => <span className={alert.enabled ? 'wrap-anywhere' : 'wrap-anywhere text-muted'}>{nameOf(alert)}</span>,
    },
    { id: 'state', header: 'Status', cell: ({ state, enabled }) => <StateBadge state={state} enabled={enabled} /> },
    {
      id: 'interval',
      header: 'Interval',
      belowOnPhone: true,
      cell: ({ calculation_interval }) => <span className="whitespace-nowrap">{intervalOf(calculation_interval).label}</span>,
    },
    {
      id: 'last_checked_at',
      header: 'Last checked',
      belowOnPhone: true,
      sortValue: ({ last_checked_at }) => last_checked_at,
      cell: ({ last_checked_at }) => <TimeAgo value={last_checked_at} empty="N/A" />,
    },
    {
      id: 'last_notified_at',
      header: 'Last notified',
      belowOnPhone: true,
      sortValue: ({ last_notified_at }) => last_notified_at,
      cell: ({ last_notified_at }) => <TimeAgo value={last_notified_at} empty="N/A" />,
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    {
      id: 'insight',
      header: 'Insight',
      belowOnPhone: true,
      cell: ({ insight: { short_id }, insight_display_name }) => (
        <Link
          to="/project/$teamId/insights/$shortId"
          params={{ teamId, shortId: short_id }}
          className="rounded-sm font-medium wrap-anywhere hover:underline"
        >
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
          disabled={toggle.isPending && toggle.variables.id === alert.id}
          onChange={(enabled) => toggle.mutate({ id: alert.id, enabled })}
        />
      ),
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (alert) => (
        <Menu
          align="end"
          trigger={<IconButton size="sm" label={`More options for ${nameOf(alert)}`} icon={<Ellipsis size={14} aria-hidden />} />}
        >
          {(alert.subscribed_users.length > 0 || alert.destination_count > 0) && (
            <MenuItem icon={<Send size={14} aria-hidden />} disabled={test.isPending} onSelect={() => test.mutate(alert.id)}>
              Test delivery
            </MenuItem>
          )}
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(alert)}>
            Delete
          </MenuItem>
        </Menu>
      ),
    },
  ]

  // Changes here would leave the form on the page of logs behind.
  if (opened && isOnLogs(opened)) return <Navigate to="/project/$teamId/logs/alerts/$alertId" params={{ teamId, alertId: opened.id }} replace />

  return (
    <>
      <SceneHeader
        name="Alerts"
        canEdit={false}
        icon={<Bell size={18} aria-hidden />}
        description="Get told when a number leaves its limits, rises, falls or looks unusual."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
            New alert
          </Button>
        }
      />
      {(insight !== undefined || dashboard !== undefined) && (
        <div className="mb-4">
          <Banner>
            <div className="flex flex-wrap items-center gap-2">
              <span className="flex-1 basis-60">Only those of one {insight !== undefined ? 'insight' : 'dashboard'} are shown.</span>
              <Button size="sm" onClick={() => void navigate({ search: { ...search, insight: undefined, dashboard: undefined } })}>
                Show all
              </Button>
            </div>
          </Banner>
        </div>
      )}
      <ListFilters search={text} placeholder="Search for alerts" onSearch={setText}>
        <CreatedBy value={created_by} onChange={(next) => void navigate({ search: { ...search, created_by: next } })} />
      </ListFilters>
      <Panel flush>
        <DataTable
          label="Alerts"
          columns={columns}
          rows={alerts.rows}
          rowKey={({ id }) => id}
          error={alerts.error}
          onRetry={alerts.refetch}
          more={alerts.more}
          selectedKey={open ?? null}
          sort={toSort(order)}
          onSortChange={({ column, descending }) =>
            void navigate({ search: { ...search, order: `${descending ? '-' : ''}${column}` as AlertsSearch['order'] } })
          }
          rowLink={(alert) =>
            isOnLogs(alert)
              ? linkOptions({ to: '/project/$teamId/logs/alerts/$alertId', params: { teamId, alertId: alert.id } })
              : linkOptions({ to: '/project/$teamId/alerts', params: { teamId }, search: { ...search, alert: alert.id } })
          }
          empty={
            isFiltering ? (
              <EmptyState title="No alerts match your filters" />
            ) : (
              <EmptyState title="No alerts yet">
                Choose New alert here, or open a{' '}
                <Link to="/project/$teamId/insights" params={{ teamId }} className="text-accent hover:underline">
                  saved insight
                </Link>{' '}
                and pick Alerts in its actions.
              </EmptyState>
            )
          }
        />
      </Panel>
      {opened && (
        <AlertDialog
          key={opened.id}
          alert={opened}
          onClose={() => show(undefined)}
          onSaved={() => {
            show(undefined)
            void refresh()
            toast.success('Alert saved')
          }}
          onDeleted={() => show(undefined)}
        />
      )}
      {open !== undefined && !opened && linked.error && (
        <Dialog open size="sm" title="Alert not found" onOpenChange={(next) => !next && show(undefined)}>
          <div className="flex flex-col gap-4">
            <ErrorState error={linked.error} title="It was deleted, or you cannot see it" />
            <DialogActions>
              <Button onClick={() => show(undefined)}>Close</Button>
            </DialogActions>
          </div>
        </Dialog>
      )}
      {creating && (
        <AlertDialog
          alert={null}
          onClose={() => setCreating(false)}
          onSaved={() => {
            setCreating(false)
            void refresh()
            toast.success('Alert created')
          }}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => {
          if (next) return
          setDeleting(null)
          remove.reset()
        }}
        title={`Delete "${deleting ? nameOf(deleting) : ''}"?`}
        confirmLabel="Delete"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        This alert will be permanently deleted, with its history. This action cannot be undone.
      </ConfirmDialog>
    </>
  )
}
