import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'

import { deleteSharedMetric, keys, type Metric, saveSharedMetric, type SharedMetric, sharedMetricsQuery } from './api'
import { isOld, METRIC_TYPES } from './metric'
import { MetricDialog } from './metric-dialog'

export function SharedMetrics() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const metrics = useQuery(sharedMetricsQuery(teamId))
  const [editing, setEditing] = useState<SharedMetric | 'new' | null>(null)
  const [deleting, setDeleting] = useState<SharedMetric | null>(null)
  const changed = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: keys.shared(teamId) }),
      client.invalidateQueries({ queryKey: keys.all(teamId) }),
    ])
  const current = editing === 'new' ? null : editing
  const save = useMutation({
    mutationFn: ({ name = '', ...query }: Metric) =>
      saveSharedMetric(teamId, current?.id ?? null, { name, description: current?.description ?? '', query }),
    onSuccess: async () => {
      await changed()
      setEditing(null)
      toast.success('Metric saved')
    },
  })
  const remove = useMutation({
    mutationFn: (metric: SharedMetric) => deleteSharedMetric(teamId, metric.id),
    onSuccess: async () => {
      await changed()
      setDeleting(null)
      toast.success('Metric deleted')
    },
  })
  const open = (next: SharedMetric | 'new') => {
    save.reset()
    setEditing(next)
  }
  const columns: Column<SharedMetric>[] = [
    { id: 'name', header: 'Name', cell: ({ name }) => name, sortValue: ({ name }) => name },
    {
      id: 'type',
      header: 'Type',
      cell: ({ query }) =>
        isOld(query) ? <Badge tone="warning">Cannot be calculated</Badge> : METRIC_TYPES.find(({ value }) => value === query.metric_type)?.label ?? query.metric_type,
    },
    {
      id: 'experiments',
      header: 'Experiments',
      align: 'right',
      belowOnPhone: true,
      cell: ({ linked_experiments: linked }) => linked.length,
      sortValue: ({ linked_experiments: linked }) => linked.length,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (metric) => (
        <span className="inline-flex">
          <IconButton label={`Edit ${metric.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => open(metric)} />
          <IconButton label={`Delete ${metric.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(metric)} />
        </span>
      ),
    },
  ]
  return (
    <Panel
      flush
      title="Shared metrics"
      description="Written once and used in several experiments. A change applies to all of them."
      actions={
        <Button icon={<Plus size={14} aria-hidden />} onClick={() => open('new')}>
          New shared metric
        </Button>
      }
    >
      <DataTable
        label="Shared metrics"
        columns={columns}
        rows={metrics.data?.results}
        rowKey={(row) => row.id}
        error={metrics.error}
        onRetry={() => void metrics.refetch()}
        empty={<EmptyState title="No shared metrics">Use them for what every experiment should watch, such as revenue.</EmptyState>}
      />
      <MetricDialog
        open={editing !== null}
        onOpenChange={(next) => !next && setEditing(null)}
        title={current === null ? 'New shared metric' : isOld(current.query) ? 'Replace shared metric' : 'Edit shared metric'}
        metric={current && { ...current.query, name: current.name }}
        named
        onSave={save.mutate}
        pending={save.isPending}
        error={save.error}
      />
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title="Delete this metric?"
        confirmLabel="Delete metric"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => deleting && remove.mutate(deleting)}
      >
        It is removed from {deleting?.linked_experiments.length ?? 0} experiments, with its results there.
      </ConfirmDialog>
    </Panel>
  )
}
