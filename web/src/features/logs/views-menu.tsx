import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Bookmark, EllipsisVertical, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { createView, deleteView, type Product, type SavedView, viewsQuery } from './api'

/** What a page saves, and how it reads that again. */
export interface ViewKind {
  product: Product
  /** The filters of the page now, and in words. */
  current: { filters: Record<string, unknown>; columns: unknown[] | null; summary: string[] }
  /** The filters of a view in words. Null if this page cannot show them. */
  summarize: (view: SavedView) => string[] | null
  onOpen: (view: SavedView) => void
}

/** The button with the dialog of all views. */
export function SavedViews({ product, current, summarize, onOpen }: ViewKind) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const [isOpen, setOpen] = useState(false)
  const [isSaving, setSaving] = useState(false)
  const [leaving, setLeaving] = useState<SavedView | null>(null)
  const views = useQuery({ ...viewsQuery(teamId, product), enabled: isOpen })
  const changed = () => queryClient.invalidateQueries({ queryKey: viewsQuery(teamId, product).queryKey })
  const save = useMutation({
    mutationFn: ({ name }: { name: string }) => createView(teamId, product, { name, filters: current.filters, columns: current.columns }),
    onSuccess: async (view) => {
      await changed()
      setSaving(false)
      setOpen(false)
      toast.success(`Saved “${view.name}”`)
      onOpen(view)
    },
  })
  const remove = useMutation({
    mutationFn: async (view: SavedView) => {
      await deleteView(teamId, product, view.short_id)
      return view
    },
    onSuccess: async ({ name, filters, columns }) => {
      setLeaving(null)
      await changed()
      toast.undo(`Deleted “${name}”`, async () => {
        await createView(teamId, product, { name, filters, columns: Array.isArray(columns) ? columns : null })
        await changed()
      })
    },
  })
  const columns: Column<SavedView>[] = [
    { id: 'name', header: 'Name', sortValue: ({ name }) => name, cell: ({ name }) => <span className="font-medium wrap-anywhere">{name}</span> },
    {
      id: 'filters',
      header: 'Filters',
      belowOnPhone: true,
      cell: (view) => {
        const words = summarize(view)
        return <span className="line-clamp-2 text-xs text-muted">{words === null ? 'Has filters that cannot be shown here' : words.join(' · ')}</span>
      },
    },
    { id: 'by', header: 'Created by', belowOnPhone: true, cell: ({ created_by }) => <Author of={created_by} /> },
    { id: 'at', header: 'Created', belowOnPhone: true, sortValue: ({ created_at }) => created_at, cell: ({ created_at }) => <TimeAgo value={created_at} /> },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (view) => (
        <span className="inline-flex items-center gap-1">
          <Button
            size="sm"
            aria-label={`Load ${view.name}`}
            disabled={summarize(view) === null}
            onClick={() => {
              setOpen(false)
              onOpen(view)
            }}
          >
            Load
          </Button>
          <Menu align="end" trigger={<IconButton size="sm" label={`More for ${view.name}`} icon={<EllipsisVertical size={14} aria-hidden />} />}>
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setLeaving(view)}>
              Delete
            </MenuItem>
          </Menu>
        </span>
      ),
    },
  ]
  return (
    <>
      <IconButton variant="secondary" label="Saved views" icon={<Bookmark size={16} aria-hidden />} onClick={() => setOpen(true)} />
      <Dialog open={isOpen} onOpenChange={setOpen} size="lg" title="Saved views">
        <div className="flex flex-col gap-4">
          <div className="rounded-md border border-line">
            <DataTable
              label="Saved views"
              columns={columns}
              rows={views.data?.results}
              rowKey={({ id }) => id}
              error={views.error}
              onRetry={() => void views.refetch()}
              empty={
                <EmptyState icon={<Bookmark size={20} aria-hidden />} title="No saved views yet">
                  Save the filters and columns that you use often. Everybody in the project sees them.
                </EmptyState>
              }
            />
          </div>
          <DialogActions>
            <Button onClick={() => setSaving(true)}>Save current view</Button>
            <Button onClick={() => setOpen(false)}>Close</Button>
          </DialogActions>
        </div>
      </Dialog>
      <Dialog open={isSaving} onOpenChange={setSaving} closable={!save.isPending} title="Save current view">
        <Form<{ name: string }> onSubmit={save.mutate} error={save.error}>
          <TextField label="Name" name="name" required autoFocus maxLength={400} />
          <div>
            <p className="font-medium">Filters</p>
            <ul aria-label="Filters of the view" className="list-inside list-disc text-muted">
              {current.summary.map((words) => (
                <li key={words} className="wrap-anywhere">
                  {words}
                </li>
              ))}
            </ul>
          </div>
          <DialogActions>
            <Button onClick={() => setSaving(false)} disabled={save.isPending}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" loading={save.isPending}>
              Save
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={leaving !== null}
        onOpenChange={(open) => !open && setLeaving(null)}
        title={`Delete ${leaving?.name ?? ''}?`}
        confirmLabel="Delete view"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => leaving && remove.mutate(leaving)}
      >
        It goes for everybody in the project, and links to it no longer work.
      </ConfirmDialog>
    </>
  )
}
