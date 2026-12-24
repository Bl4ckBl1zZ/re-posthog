import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { ConfirmDialog } from '@/components/dialog'
import { toast } from '@/components/toast'
import { kindOfReference } from '@/features/definitions/references'
import type { Reference } from '@/features/definitions/api'
import { plural } from '@/lib/format'

import { type Action, actionReferencesQuery, updateAction } from './api'

type Named = Pick<Action, 'id' | 'name'>

/**
 * Deletes an action, with a way back. It asks first only if something uses the action. Put `dialog` on the page.
 */
export function useDeleteAction(onDeleted?: () => void) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [asking, setAsking] = useState<{ action: Named; references: Reference[] } | null>(null)
  const refresh = () =>
    Promise.all([client.invalidateQueries({ queryKey: ['actions', teamId] }), client.invalidateQueries({ queryKey: ['choices', teamId] })])
  const change = useMutation({
    mutationFn: ({ id }: Named) => updateAction(teamId, id, { deleted: true }),
    onSuccess: async (_, { id, name }) => {
      setAsking(null)
      toast.undo(`${name} has been deleted`, async () => {
        await updateAction(teamId, id, { deleted: false })
        await refresh()
      })
      onDeleted?.()
      await refresh()
    },
    onError: (error) => {
      if (!asking) toast.error('The action was not deleted', error.message)
    },
  })
  const start = useMutation({
    mutationFn: async (action: Named) => {
      // If this fails, there is still the way back.
      const references = await client.fetchQuery({ ...actionReferencesQuery(teamId, action.id), staleTime: 0, retry: false }).catch(() => [])
      return { action, references }
    },
    onSuccess: (found) => {
      if (found.references.length > 0) setAsking(found)
      else change.mutate(found.action)
    },
  })
  const references = asking?.references ?? []
  const shown = references.slice(0, 5)
  return {
    remove: (action: Named) => start.mutate(action),
    isPending: start.isPending || change.isPending,
    dialog: (
      <ConfirmDialog
        open={asking !== null}
        onOpenChange={(open) => !open && setAsking(null)}
        title="This action is used by other resources"
        confirmLabel="Delete anyway"
        pending={change.isPending}
        error={asking ? change.error : null}
        onConfirm={() => asking && change.mutate(asking.action)}
      >
        <p>
          <strong>{asking?.action.name}</strong> is referenced by {plural(references.length, 'resource')}. Deleting it may break them.
        </p>
        <ul className="mt-2 list-inside list-disc">
          {shown.map(({ type, id, name }) => (
            <li key={`${type} ${id}`} className="wrap-anywhere">
              {name || 'Untitled'} <span className="text-muted">({kindOfReference(type).toLowerCase()})</span>
            </li>
          ))}
          {references.length > shown.length && <li>and {references.length - shown.length} more</li>}
        </ul>
      </ConfirmDialog>
    ),
  }
}
