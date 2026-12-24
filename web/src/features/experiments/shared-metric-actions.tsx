import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { ConfirmDialog } from '@/components/dialog'
import { toast } from '@/components/toast'

import { deleteSharedMetric, keys, saveSharedMetric, type SharedMetric, type SharedMetricChange, sharedMetricQuery } from './api'

export type LinkedExperiments = SharedMetric['linked_experiments']

/** Brings the lists and the experiments that use shared metrics up to date. */
export function useSharedChanged() {
  const teamId = useTeamId()
  const client = useQueryClient()
  return () =>
    Promise.all([client.invalidateQueries({ queryKey: keys.shared(teamId) }), client.invalidateQueries({ queryKey: keys.all(teamId) })])
}

export function useSharedChange(id: number | null) {
  const teamId = useTeamId()
  const changed = useSharedChanged()
  return useMutation({
    mutationFn: (change: SharedMetricChange) => saveSharedMetric(teamId, id, change),
    onSuccess: changed,
  })
}

/** Saves the tags of one of many. */
export function useSharedTags() {
  const teamId = useTeamId()
  const changed = useSharedChanged()
  return useMutation({
    mutationFn: ({ id, tags }: { id: number; tags: string[] }) => saveSharedMetric(teamId, id, { tags }),
    onSuccess: changed,
  })
}

export function ExperimentLinks({ experiments, mark }: { experiments: LinkedExperiments; mark?: ReactNode }) {
  const teamId = useTeamId()
  return (
    <ul className="flex flex-col gap-1">
      {experiments
        .toSorted((a, b) => Number(b.is_running) - Number(a.is_running))
        .map(({ id, name, is_running: isRunning }) => (
          <li key={id} className="flex items-center gap-2">
            <Link
              className="min-w-0 truncate text-accent hover:underline"
              to="/project/$teamId/experiments/$experimentId"
              params={{ teamId, experimentId: String(id) }}
              search={{}}
            >
              {name}
            </Link>
            {isRunning && mark}
          </li>
        ))}
    </ul>
  )
}

/** Asks, and says which running experiments lose results. */
export function DeleteSharedMetric({ metric, onClose, onDeleted }: { metric: SharedMetric; onClose: () => void; onDeleted?: () => void }) {
  const teamId = useTeamId()
  const changed = useSharedChanged()
  // The list may be a while old, and this cannot be undone.
  const now = useQuery({ ...sharedMetricQuery(teamId, metric.id), staleTime: 0 })
  const running = (now.data ?? metric).linked_experiments.filter(({ is_running: isRunning }) => isRunning)
  const remove = useMutation({
    mutationFn: () => deleteSharedMetric(teamId, metric.id),
    onSuccess: async () => {
      onClose()
      onDeleted?.()
      toast.success('Shared metric deleted')
      await changed()
    },
  })
  return (
    <ConfirmDialog
      open
      onOpenChange={(open) => !open && onClose()}
      title="Delete this metric?"
      confirmLabel="Delete"
      pending={remove.isPending || now.isPending}
      error={remove.error ?? now.error}
      onConfirm={() => remove.mutate()}
    >
      <div className="flex flex-col gap-2">
        {running.length > 0 && (
          <>
            <p>
              This metric is used by {running.length === 1 ? 'a running experiment' : `${running.length} running experiments`}. Deleting it also
              removes it from {running.length === 1 ? 'that experiment and its' : 'those experiments and their'} results.
            </p>
            <ExperimentLinks experiments={running} />
          </>
        )}
        <p>This action cannot be undone.</p>
      </div>
    </ConfirmDialog>
  )
}
