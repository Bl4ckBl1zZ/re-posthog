import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, ChevronDown, Layers, Lock, Pencil, Plus, Trash2, Users } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, type MenuEntry, MenuItems } from '@/components/menu'
import { RadioGroup } from '@/components/radio-group'
import { toast } from '@/components/toast'

import { createView, deleteView, isSameState, type SavedView, updateView, type ViewContext, viewsKey, viewsQuery, type ViewState } from './views'

/** A view that is always there. */
export interface ReadyView {
  name: string
  state: ViewState
}

interface ViewPickerProps {
  teamId: number
  context: ViewContext
  /** How the table is now. */
  state: ViewState
  /** Of the view that was picked last. */
  viewId: string | undefined
  ready?: readonly ReadyView[]
  /** The id is `undefined` for the ready ones. */
  onPick: (state: ViewState, id: string | undefined) => void
}

type Asking = { kind: 'new' } | { kind: 'rename' | 'delete'; view: SavedView }

/** Goes back to columns, filters and an order that were saved with a name. */
export function ViewPicker({ teamId, context, state, viewId, ready = [], onPick }: ViewPickerProps) {
  const client = useQueryClient()
  const views = useQuery(viewsQuery(teamId, context)).data ?? []
  const [asking, setAsking] = useState<Asking | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: viewsKey(teamId, context) })
  const current = views.find(({ id }) => id === viewId)
  const isChanged = current !== undefined && !isSameState(current, state)
  const readyNow = current ? undefined : ready.find((view) => isSameState(view.state, state))
  const update = useMutation({
    mutationFn: (view: SavedView) => updateView(teamId, view.id, state),
    onSuccess: async (view) => {
      toast.success(`View "${view.name}" updated`)
      await refresh()
    },
    onError: (error) => toast.error('The view was not updated', error.message),
  })
  const remove = useMutation({
    mutationFn: (view: SavedView) => deleteView(teamId, view.id),
    onSuccess: async (_, view) => {
      setAsking(null)
      if (view.id === viewId) onPick(state, undefined)
      await refresh()
    },
  })

  const entries: MenuEntry[] = [
    ...ready.map((view): MenuEntry => ({
      label: view.name,
      icon: view === readyNow ? <Check size={14} aria-hidden /> : <Layers size={14} aria-hidden className="text-muted" />,
      onSelect: () => onPick(view.state, undefined),
    })),
    ...views.map((view, index): MenuEntry => ({
      label: view.name,
      icon: view.is_shared ? <Users size={14} aria-label="Shared with team" className="text-muted" /> : <Lock size={14} aria-label="Private" className="text-muted" />,
      separator: index === 0 && ready.length > 0,
      ...(view.can_edit
        ? {
            items: [
              { label: 'Apply', icon: <Check size={14} aria-hidden />, onSelect: () => onPick(view, view.id) },
              { label: 'Rename', icon: <Pencil size={14} aria-hidden />, onSelect: () => setAsking({ kind: 'rename', view }) },
              { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => setAsking({ kind: 'delete', view }) },
            ],
          }
        : { onSelect: () => onPick(view, view.id) }),
    })),
    { label: 'Create new view…', icon: <Plus size={14} aria-hidden />, separator: true, onSelect: () => setAsking({ kind: 'new' }) },
  ]
  return (
    <>
      {views.length === 0 && ready.length === 0 ? (
        <Button icon={<Layers size={14} aria-hidden />} onClick={() => setAsking({ kind: 'new' })}>
          Save current view
        </Button>
      ) : (
        <Menu
          trigger={
            <Button icon={<Layers size={14} aria-hidden />}>
              <span className="max-w-48 truncate">{current?.name ?? readyNow?.name ?? 'Views'}</span>
              <ChevronDown size={14} aria-hidden />
            </Button>
          }
        >
          <MenuItems items={entries} />
        </Menu>
      )}
      {current && isChanged && current.can_edit && (
        <Button loading={update.isPending} onClick={() => update.mutate(current)}>
          Update &quot;{current.name}&quot;
        </Button>
      )}
      <Dialog
        open={asking?.kind === 'new' || asking?.kind === 'rename'}
        onOpenChange={(open) => !open && setAsking(null)}
        size="sm"
        title={asking?.kind === 'rename' ? 'Rename view' : 'Save current view'}
      >
        {asking && asking.kind !== 'delete' && (
          <ViewForm
            key={asking.kind}
            {...(asking.kind === 'rename' && { view: asking.view })}
            onSave={async (name, isShared) => {
              if (asking.kind === 'rename') await updateView(teamId, asking.view.id, { name, is_shared: isShared })
              else {
                const view = await createView(teamId, { ...state, context, name, is_shared: isShared })
                onPick(state, view.id)
                toast.success(`View "${view.name}" saved`)
              }
              setAsking(null)
              await refresh()
            }}
            onClose={() => setAsking(null)}
          />
        )}
      </Dialog>
      <ConfirmDialog
        open={asking?.kind === 'delete'}
        onOpenChange={(open) => !open && setAsking(null)}
        title={`Delete view ${asking?.kind === 'delete' ? `"${asking.view.name}"` : ''}?`}
        confirmLabel="Delete"
        onConfirm={() => asking?.kind === 'delete' && remove.mutate(asking.view)}
        pending={remove.isPending}
        error={remove.error}
      >
        This cannot be undone.{asking?.kind === 'delete' && asking.view.is_shared && ' It is gone for the whole team.'}
      </ConfirmDialog>
    </>
  )
}

interface ViewFormProps {
  view?: SavedView
  onSave: (name: string, isShared: boolean) => Promise<unknown>
  onClose: () => void
}

function ViewForm({ view, onSave, onClose }: ViewFormProps) {
  const [name, setName] = useState(view?.name ?? '')
  const [who, setWho] = useState<'private' | 'team'>(view?.is_shared ? 'team' : 'private')
  const save = useMutation({ mutationFn: () => onSave(name.trim(), who === 'team') })
  return (
    <Form onSubmit={() => save.mutate()} error={save.error}>
      <TextField label="Name" name="name" autoFocus autoComplete="off" maxLength={200} required value={name} onValueChange={setName} />
      <RadioGroup
        label="Who can see it"
        name="who"
        value={who}
        onChange={setWho}
        options={[
          { value: 'private', label: 'Private (only visible to me)' },
          { value: 'team', label: 'Shared with team' },
        ]}
      />
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" loading={save.isPending} disabled={name.trim() === ''}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}
