import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { Percentage } from '@/features/flags/conditions'

import { deleteHoldout, type Holdout, holdoutsQuery, keys, saveHoldout } from './api'

/** At the start, so that a holdout that is saved in a hurry does not stop every experiment. */
const FEW = 5

export function Holdouts() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const holdouts = useQuery(holdoutsQuery(teamId))
  const [editing, setEditing] = useState<Holdout | 'new' | null>(null)
  const [deleting, setDeleting] = useState<Holdout | null>(null)
  const [share, setShare] = useState(FEW)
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
    setShare(next === 'new' ? FEW : (next.filters[0]?.rollout_percentage ?? FEW))
    setEditing(next)
  }
  const columns: Column<Holdout>[] = [
    { id: 'name', header: 'Name', cell: ({ name }) => name, sortValue: ({ name }) => name },
    { id: 'description', header: 'Description', belowOnPhone: true, cell: ({ description }) => description },
    { id: 'share', header: 'Rollout Percentage', cell: ({ filters }) => `${filters[0]?.rollout_percentage ?? 0} %` },
    {
      id: 'actions',
      header: 'Actions',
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
    <div className="flex flex-col gap-4">
      <Banner>
        Holdouts are stable groups of users excluded from experiment variations. They act as a baseline, helping you see how users behave
        without any changes applied. This lets you directly compare their behavior to those exposed to the experiment variations. Once a
        holdout is configured, you can apply it to a draft of an experiment.
      </Banner>
      <div>
        <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => open('new')}>
          New holdout
        </Button>
      </div>
      <Panel flush>
        <DataTable
          label="Holdouts"
          columns={columns}
          rows={holdouts.data?.results}
          rowKey={(row) => row.id}
          error={holdouts.error}
          onRetry={() => void holdouts.refetch()}
          empty={<EmptyState title="You have not created any holdouts yet." />}
        />
      </Panel>
      <Dialog open={editing !== null} onOpenChange={(next) => !next && setEditing(null)} title={current ? 'Edit holdout' : 'Add holdout'}>
        <Form<{ name: string; description: string }> error={save.error} onSubmit={({ name, description }) => save.mutate({ name, description, share })}>
          <TextField label="Name" name="name" placeholder="e.g. 'Frontend holdout group 1'" required defaultValue={current?.name ?? ''} />
          <TextField label="Description" name="description" defaultValue={current?.description ?? ''} />
          <Banner tone={current ? 'warning' : 'info'}>
            {current
              ? 'This changes the flags of all experiments with this holdout, also of those that run.'
              : 'Specify the percentage population that should be included in this holdout group. This is stable across experiments.'}
          </Banner>
          <div className="flex flex-wrap items-end gap-3">
            <input
              type="range"
              min={0}
              max={100}
              step={1}
              aria-label="Roll out to, as a slider"
              value={Number.isNaN(share) ? 0 : share}
              onChange={(event) => setShare(Number(event.target.value))}
              className="h-8 min-w-40 flex-1 cursor-pointer accent-accent"
            />
            <Field label="Roll out to">
              <Percentage value={share} onChange={setShare} />
            </Field>
            <span className="pb-1.5">
              of <b>total users.</b>
            </span>
          </div>
          <DialogActions>
            <Button onClick={() => setEditing(null)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={save.isPending} disabledReason={Number.isNaN(share) ? 'Enter a percentage' : undefined}>
              {current ? 'Update' : 'Save'}
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title="Delete this holdout?"
        confirmLabel="Delete"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => deleting && remove.mutate(deleting)}
      >
        Are you sure you want to delete the holdout <b>“{deleting?.name}”</b>? Its people take part in the experiments from then on, also in
        those that run now. This action cannot be undone.
      </ConfirmDialog>
    </div>
  )
}
