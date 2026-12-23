import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { RotateCw } from 'lucide-react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import {
  type Delivery,
  DELIVERY_STATES,
  type DeliveryState,
  type Destination,
  destinationKeys,
  getDeliveries,
  retryDeliveries,
} from './api'

const LABELS: Record<DeliveryState, string> = {
  pending: 'Waiting',
  sent: 'Sent',
  failed: 'Failed',
  skipped: 'Left out',
}
const TONES = { pending: 'info', sent: 'success', failed: 'danger', skipped: 'warning' } as const

/** What was sent in the last days, and why something was not. */
export function Deliveries({ destination }: { destination: Destination }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const client = useQueryClient()
  const { status } = useSearch({ from: '/signed-in/project/$teamId/destinations/$destinationId' })
  const queryKey = [...destinationKeys(teamId), destination.id, 'deliveries']
  const list = useInfiniteQuery({
    queryKey: [...queryKey, status],
    queryFn: ({ pageParam, signal }) =>
      getDeliveries(teamId, destination.id, { status, before: pageParam, signal }),
    initialPageParam: null as number | null,
    getNextPageParam: ({ next }) => next,
  })
  const retry = useMutation({
    mutationFn: (ids: number[] | undefined) => retryDeliveries(teamId, destination.id, ids),
    onSuccess: async ({ count }) => {
      await client.invalidateQueries({ queryKey: destinationKeys(teamId) })
      toast.success(`${plural(count, 'event')} will be sent again`)
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          inline
          aria-label="State"
          value={status ?? 'all'}
          options={[
            { value: 'all', label: 'All states' },
            ...DELIVERY_STATES.map((value) => ({ value, label: LABELS[value] })),
          ]}
          onChange={(next) =>
            void navigate({
              to: '/project/$teamId/destinations/$destinationId',
              params: { teamId, destinationId: destination.id },
              search: { tab: 'deliveries', status: next === 'all' ? undefined : next },
            })
          }
        />
        <Button
          icon={<RotateCw size={14} aria-hidden />}
          loading={list.isRefetching}
          onClick={() => void list.refetch()}
        >
          Refresh
        </Button>
        <Button disabled={!destination.enabled} loading={retry.isPending} onClick={() => retry.mutate(undefined)}>
          Send all failed again
        </Button>
        <p className="text-muted">Kept for 7 days.</p>
      </div>
      <DataTable<Delivery>
        label="Deliveries"
        rows={list.data?.pages.flatMap(({ results }) => results)}
        rowKey={(row) => row.id}
        error={list.error}
        onRetry={() => void list.refetch()}
        empty={<EmptyState title="Nothing here">Events that match are listed as soon as they arrive.</EmptyState>}
        columns={[
          { id: 'event', header: 'Event', cell: (row) => row.event },
          { id: 'time', header: 'Time', cell: (row) => <TimeAgo value={row.event_timestamp} />, belowOnPhone: true },
          { id: 'state', header: 'State', cell: (row) => <Badge tone={TONES[row.status]}>{LABELS[row.status]}</Badge> },
          {
            id: 'details',
            header: 'Details',
            belowOnPhone: true,
            cell: (row) => (
              <span className="wrap-anywhere">
                {row.error ?? (row.status_code === null ? '' : `Status ${row.status_code}`)}
                {row.status === 'pending' && row.attempts > 0 && (
                  <span className="text-muted">
                    {' '}
                    Attempt {row.attempts + 1}: <TimeAgo value={row.next_at} />
                  </span>
                )}
              </span>
            ),
          },
          {
            id: 'duration',
            header: 'Took',
            align: 'right',
            belowOnPhone: true,
            cell: (row) => (row.duration_ms === null ? '' : `${row.duration_ms} ms`),
          },
          {
            id: 'again',
            header: 'Send again',
            hideHeader: true,
            align: 'right',
            cell: (row) =>
              row.status !== 'pending' && (
                <IconButton
                  label="Send again"
                  icon={<RotateCw size={14} aria-hidden />}
                  size="sm"
                  disabled={!destination.enabled}
                  onClick={() => retry.mutate([row.id])}
                />
              ),
          },
        ]}
      />
      {list.hasNextPage && (
        <div>
          <Button loading={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>
            Show more
          </Button>
        </div>
      )}
    </div>
  )
}
