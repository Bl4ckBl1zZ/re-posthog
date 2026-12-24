import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { Bookmark, Check, Pencil, Pin, PinOff, Plus, RefreshCw, Trash2, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Popover } from '@/components/popover'
import { ErrorState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'

import { changePreset, createPreset, deletePreset, type Preset, type PresetChange, presetsKey, presetsQuery } from './presets-api'
import { hasFilters, isSameFilters, NO_FILTERS, savedFilters, withSaved } from './search'
import { useWebState } from './use-search'

/** The saved filters that the page uses, and whether something was changed since. */
export function useActivePreset() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const { data } = useQuery({ ...presetsQuery(teamId), enabled: search.preset !== undefined })
  const preset = data?.find(({ short_id }) => short_id === search.preset)
  return { preset, isChanged: preset !== undefined && !isSameFilters(search, withSaved(search, preset.filters)) }
}

/** A link can have only the id of saved filters. Puts what they hold into the address, once. */
export function useLinkedPreset() {
  const { search } = useWebState()
  const { preset } = useActivePreset()
  const navigate = useNavigate()
  const seen = useRef<string>(undefined)
  useEffect(() => {
    if (!preset || seen.current === preset.short_id) return
    seen.current = preset.short_id
    if (!hasFilters(search) && Object.keys(preset.filters).length > 0) {
      void navigate({ to: '.', search: (before) => withSaved(before, preset.filters), replace: true })
    }
  }, [preset, search, navigate])
}

type Editing = 'new' | Preset

export function Presets() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { search, change } = useWebState()
  const { preset: active, isChanged } = useActivePreset()
  const [open, setOpen] = useState(false)
  const [editing, setEditing] = useState<Editing | null>(null)
  const [deleting, setDeleting] = useState<Preset | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: presetsKey(teamId) })

  const save = useMutation({
    mutationFn: ({ id, body }: { id: string | null; body: PresetChange }) => (id === null ? createPreset(teamId, body) : changePreset(teamId, id, body)),
    onSuccess: async (saved, { id }) => {
      await refresh()
      // A new one is what the page shows now.
      if (id === null) change({ preset: saved.short_id })
      setEditing(null)
    },
  })
  const quick = useMutation({
    mutationFn: ({ id, body }: { id: string; body: PresetChange }) => changePreset(teamId, id, body),
    onSuccess: async ({ name }, { body }) => {
      if (body.filters) toast.success(`“${name}” updated`)
      await refresh()
    },
    onError: (error) => toast.error('This was not saved', error.message),
  })
  const remove = useMutation({
    mutationFn: ({ short_id }: Preset) => deletePreset(teamId, short_id),
    onSuccess: async (_, { short_id }) => {
      if (search.preset === short_id) change({ preset: undefined })
      setDeleting(null)
      await refresh()
    },
  })
  const startEditing = (next: Editing) => {
    save.reset()
    setOpen(false)
    setEditing(next)
  }

  return (
    <>
      <span className="inline-flex">
        <Popover
          label="Saved filters"
          open={open}
          onOpenChange={setOpen}
          trigger={
            <Button icon={<Bookmark size={14} aria-hidden fill={active ? 'currentColor' : 'none'} />}>
              {active ? (
                <span className="flex items-center gap-1">
                  <span className="max-w-32 truncate">{active.name}</span>
                  {isChanged && <span className="text-warning">(modified)</span>}
                </span>
              ) : (
                'Presets'
              )}
            </Button>
          }
        >
          <div className="w-72">
            <div className="flex flex-col gap-1 p-2">
              {active && isChanged && (
                <Button
                  variant="primary"
                  icon={<RefreshCw size={14} aria-hidden />}
                  onClick={() => {
                    setOpen(false)
                    quick.mutate({ id: active.short_id, body: { filters: savedFilters(search) } })
                  }}
                >
                  <span className="truncate">Update “{active.name}”</span>
                </Button>
              )}
              <Button variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => startEditing('new')}>
                {active && isChanged ? 'Save as new preset' : 'Save current filters'}
              </Button>
            </div>
            <PresetList
              activeId={active?.short_id}
              onApply={({ short_id, filters }) => {
                setOpen(false)
                change({ ...withSaved({}, filters), preset: short_id })
              }}
              onPin={({ short_id, pinned }) => quick.mutate({ id: short_id, body: { pinned: !pinned } })}
              onEdit={startEditing}
              onDelete={(preset) => {
                remove.reset()
                setOpen(false)
                setDeleting(preset)
              }}
            />
          </div>
        </Popover>
        {active && (
          <IconButton label="Clear preset" variant="ghost" icon={<X size={14} aria-hidden />} onClick={() => change({ ...NO_FILTERS, preset: undefined })} />
        )}
      </span>
      <Dialog
        open={editing !== null}
        onOpenChange={(next) => !next && setEditing(null)}
        title={editing === null || editing === 'new' ? 'Save filter preset' : `Edit “${editing.name}”`}
      >
        <Form<{ name: string; description: string }>
          error={save.error}
          onSubmit={({ name, description }) => {
            const body = { name: name.trim(), description: description.trim() }
            save.mutate(editing === 'new' ? { id: null, body: { ...body, filters: savedFilters(search) } } : { id: editing!.short_id, body })
          }}
        >
          <TextField label="Name" name="name" required maxLength={400} autoFocus placeholder="US visitors on phones" defaultValue={editing === 'new' ? '' : editing?.name} />
          <Field label="Description (optional)" name="description">
            <TextArea rows={2} maxLength={1000} placeholder="What these filters are for" defaultValue={editing === 'new' ? '' : editing?.description} />
          </Field>
          <DialogActions>
            <Button onClick={() => setEditing(null)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={save.isPending}>
              {editing === 'new' ? 'Save preset' : 'Update preset'}
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(next) => !next && setDeleting(null)}
        title={`Delete “${deleting?.name ?? ''}”?`}
        confirmLabel="Delete"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        It is gone for everybody in the project. The filters of this page stay as they are.
      </ConfirmDialog>
    </>
  )
}

interface PresetListProps {
  activeId: string | undefined
  onApply: (preset: Preset) => void
  onPin: (preset: Preset) => void
  onEdit: (preset: Preset) => void
  onDelete: (preset: Preset) => void
}

function PresetList({ activeId, onApply, onPin, onEdit, onDelete }: PresetListProps) {
  const { data, error, refetch } = useQuery(presetsQuery(useTeamId()))
  if (error && !data) return <ErrorState error={error} onRetry={() => void refetch()} />
  if (!data) {
    return (
      <div className="flex flex-col gap-2 p-3">
        <Skeleton className="h-8 w-full" />
        <Skeleton className="h-8 w-full" />
      </div>
    )
  }
  if (data.length === 0) {
    return <p className="px-3 pb-3 text-center text-muted">No saved presets yet. Save your current filters to create one.</p>
  }
  const groups = [
    { title: 'Pinned', presets: data.filter(({ pinned }) => pinned) },
    { title: 'Recent', presets: data.filter(({ pinned }) => !pinned) },
  ]
  return groups.map(
    ({ title, presets }) =>
      presets.length > 0 && (
        <section key={title} aria-label={title} className="border-t border-line p-2">
          <h3 className="px-2 pb-1 text-xs font-semibold text-muted uppercase">{title}</h3>
          <ul>
            {presets.map((preset) => (
              <li key={preset.short_id} className="group flex items-center gap-1 rounded-md pr-1 hover:bg-sunken">
                <button
                  type="button"
                  aria-current={preset.short_id === activeId || undefined}
                  onClick={() => onApply(preset)}
                  className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left"
                >
                  {preset.short_id === activeId && <Check size={14} className="shrink-0 text-success" aria-hidden />}
                  <span className="min-w-0">
                    <span className="block truncate font-medium">{preset.name}</span>
                    {preset.description && <span className="block truncate text-xs text-muted">{preset.description}</span>}
                  </span>
                </button>
                <span className="flex shrink-0 pointer-fine:opacity-0 pointer-fine:group-focus-within:opacity-100 pointer-fine:group-hover:opacity-100">
                  <IconButton
                    size="sm"
                    variant="ghost"
                    label={preset.pinned ? `Unpin ${preset.name}` : `Pin ${preset.name}`}
                    icon={preset.pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />}
                    onClick={() => onPin(preset)}
                  />
                  <IconButton size="sm" variant="ghost" label={`Edit ${preset.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => onEdit(preset)} />
                  <IconButton size="sm" variant="ghost" label={`Delete ${preset.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => onDelete(preset)} />
                </span>
              </li>
            ))}
          </ul>
        </section>
      ),
  )
}
