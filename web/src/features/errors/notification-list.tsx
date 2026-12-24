import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Bell, Pause, Pencil, Play, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { ConfirmDialog } from '@/components/dialog'
import type { PropertyFilter } from '@/components/property-filter'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { deleteDestination, type Destination, destinationKeys, destinationsQuery, updateDestination } from '@/features/destinations/api'

interface Trigger {
  /** Name of the event that is sent. */
  value: string
  label: string
}

const has = (filters: readonly PropertyFilter[] | undefined, key: string, value: string) =>
  filters?.some((filter) => filter.key === key && 'value' in filter && [filter.value].flat().includes(value)) ?? false

/** The destinations that send one of these events. With `only`, those for one thing, such as one survey. */
export function useNotifications(triggers: readonly Trigger[], only?: { property: string; value: string }) {
  const list = useQuery(destinationsQuery(useTeamId()))
  const data = list.data?.filter(({ filters }) => {
    const sent = filters.events?.filter(({ id }) => triggers.some(({ value }) => value === id)) ?? []
    if (sent.length === 0) return false
    return (
      only === undefined ||
      has(filters.properties, only.property, only.value) ||
      sent.some(({ properties }) => has(properties, only.property, only.value))
    )
  })
  return { ...list, data }
}

interface NotificationListProps {
  triggers: readonly Trigger[]
  only?: { property: string; value: string }
  /** What is said when there is none. */
  empty: string
}

/** Messages that are set up already: where they go, when, and whether they are on. */
export function NotificationList({ triggers, only, empty }: NotificationListProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const list = useNotifications(triggers, only)
  const [deleting, setDeleting] = useState<Destination | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: destinationKeys(teamId) })
  const change = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => updateDestination(teamId, id, { enabled }),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not change the notification', error.message),
  })
  const remove = useMutation({
    mutationFn: ({ id }: Destination) => deleteDestination(teamId, id),
    onSuccess: async () => {
      await refresh()
      setDeleting(null)
    },
  })
  const linkOf = ({ id }: Destination) => ({
    to: '/project/$teamId/destinations/$destinationId' as const,
    params: { teamId, destinationId: id },
    search: { tab: undefined, status: undefined },
  })
  const columns: Column<Destination>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (one) => (
        <span className="flex flex-col">
          <Link {...linkOf(one)} className="rounded-sm font-medium wrap-anywhere hover:text-accent hover:underline">
            {one.name}
          </Link>
          {one.description && <span className="text-xs text-muted">{one.description}</span>}
        </span>
      ),
      sortValue: ({ name }) => name,
    },
    {
      id: 'when',
      header: 'When',
      belowOnPhone: true,
      cell: ({ filters }) =>
        triggers
          .filter(({ value }) => filters.events?.some(({ id }) => id === value))
          .map(({ label }) => label)
          .join(', '),
    },
    { id: 'updated', header: 'Last changed', belowOnPhone: true, cell: ({ updated_at }) => <TimeAgo value={updated_at} />, sortValue: ({ updated_at }) => updated_at },
    { id: 'status', header: 'Status', cell: ({ enabled }) => (enabled ? <Badge tone="success">Active</Badge> : <Badge>Paused</Badge>), sortValue: ({ enabled }) => String(enabled) },
  ]
  return (
    <>
      <DataTable
        label="Notifications"
        columns={columns}
        rows={list.data}
        rowKey={({ id }) => id}
        error={list.error}
        onRetry={() => void list.refetch()}
        rowMenu={(one) => [
          { label: 'Edit', icon: <Pencil size={14} aria-hidden />, link: linkOf(one) },
          one.enabled
            ? { label: 'Pause', icon: <Pause size={14} aria-hidden />, onSelect: () => change.mutate({ id: one.id, enabled: false }) }
            : { label: 'Resume', icon: <Play size={14} aria-hidden />, onSelect: () => change.mutate({ id: one.id, enabled: true }) },
          { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => setDeleting(one) },
        ]}
        empty={
          <EmptyState icon={<Bell size={20} aria-hidden />} title={empty}>
            A notification sends a message at once, wherever your team reads it.
          </EmptyState>
        }
      />
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={() => setDeleting(null)}
        title={`Delete ${deleting?.name ?? 'this notification'}?`}
        confirmLabel="Delete notification"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        Nobody gets this message any more. This cannot be undone.
      </ConfirmDialog>
    </>
  )
}
