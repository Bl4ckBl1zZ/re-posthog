import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'

import { deleteHoldout, type Holdout, holdoutsQuery, keys, saveHoldout } from './api'

export function Holdouts() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const holdouts = useQuery(holdoutsQuery(teamId))
  const [editing, setEditing] = useState<Holdout | 'new' | null>(null)
  const [deleting, setDeleting] = useState<Holdout | null>(null)
  const changed = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: keys.holdouts(teamId) }),
      client.invalidateQueries({ queryKey: keys.all(teamId) }),
    ])
  }
  const id = editing === 'new' || editing === null ? null : editing.id
  const save = useMutation({
    mutationFn: (body: { name: string; description: string; share: number }) => saveHoldout(teamId, id, body),
    onSuccess: async () => {
      await changed()
      setEditing(null)
      toast.success('Holdout saved')
    },
  })
  const remove = useMutation({
    mutationFn: (holdout: Holdout) => deleteHoldout(teamId, holdout.id),
    onSuccess: async () => {
      await changed()
      setDeleting(null)
      toast.success('Holdout deleted')
    },
  })
  const open = (next: Holdout | 'new') => {
    save.reset()
    setEditing(next)
  }
  const columns: Column<Holdout>[] = [
    { id: 'name', header: 'Name', cell: ({ name }) => name, sortValue: ({ name }) => name },
    { id: 'share', header: 'Kept out', align: 'right', cell: ({ filters }) => `${filters[0]?.rollout_percentage ?? 0}%` },
    { id: 'description', header: 'Description', belowOnPhone: true, cell: ({ description }) => description },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (holdout) => (
        <span className="inline-flex">
          <IconButton label={`Edit ${holdout.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => open(holdout)} />
          <IconButton label={`Delete ${holdout.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(holdout)} />
        </span>
      ),
    },
  ]
  const current = editing === 'new' ? null : editing
  return (
    <Panel
      flush
      title="Holdouts"
      description="People who see none of the experiments that use the holdout. They show what all your changes do together."
      actions={
        <Button icon={<Plus size={14} aria-hidden />} onClick={() => open('new')}>
          New holdout
        </Button>
      }
    >
      <DataTable
        label="Holdouts"
        columns={columns}
        rows={holdouts.data?.results}
        rowKey={(row) => row.id}
        error={holdouts.error}
        onRetry={() => void holdouts.refetch()}
        empty={<EmptyState title="No holdouts">Choose one for a draft to keep some people out of it.</EmptyState>}
      />
      <Dialog open={editing !== null} onOpenChange={(next) => !next && setEditing(null)} title={current ? 'Edit holdout' : 'New holdout'}>
        <Form<{ name: string; description: string; share: string }>
          error={save.error}
          onSubmit={({ share, ...rest }) => save.mutate({ ...rest, share: Number(share) })}
        >
          <TextField label="Name" name="name" required defaultValue={current?.name ?? ''} />
          <TextField label="Description" name="description" defaultValue={current?.description ?? ''} />
          <TextField
            label="Share of people kept out, in percent"
            name="share"
            type="number"
            min={0}
            max={100}
            step="any"
            required
            defaultValue={String(current?.filters[0]?.rollout_percentage ?? 5)}
            {...(current && { hint: 'Changes the flags of all experiments with this holdout, also of those that run.' })}
          />
          <DialogActions>
            <Button onClick={() => setEditing(null)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={save.isPending}>
              Save holdout
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title="Delete this holdout?"
        confirmLabel="Delete holdout"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => deleting && remove.mutate(deleting)}
      >
        Its people take part in the experiments from then on, also in those that run now.
      </ConfirmDialog>
    </Panel>
  )
}
