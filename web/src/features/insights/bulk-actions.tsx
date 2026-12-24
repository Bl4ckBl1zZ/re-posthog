import { useQueryClient } from '@tanstack/react-query'
import { Tag, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { BulkBar } from '@/components/bulk-bar'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Form } from '@/components/form'
import { useProjectTags } from '@/components/tag-editor'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import type { Insight } from './api'
import { changeAll, withTags } from './bulk'

/** What can be done with all insights that are ticked. */
export function BulkActions({ insights, onClear }: { insights: readonly Insight[]; onClear: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [open, setOpen] = useState<'tags' | 'delete' | null>(null)
  const refresh = () => Promise.all([client.invalidateQueries({ queryKey: ['insights', teamId] }), client.invalidateQueries({ queryKey: ['tags', teamId] }), client.invalidateQueries({ queryKey: ['dashboards', teamId] })])
  const change = useMutation({
    mutationFn: async (wanted: { add: string[]; remove: string[] } | 'delete') => {
      const { done, failed } = await changeAll(teamId, insights, ({ tags }) => (wanted === 'delete' ? { deleted: true } : { tags: withTags(tags, wanted.add, wanted.remove) }))
      return { done, failed, isDelete: wanted === 'delete' }
    },
    onSuccess: ({ done, failed, isDelete }) => {
      void refresh()
      setOpen(null)
      if (failed > 0) toast.error(`${plural(failed, 'insight')} could not be ${isDelete ? 'deleted' : 'changed'}`)
      if (done.length === 0) return
      onClear()
      toast.undo(`${plural(done.length, 'insight')} ${isDelete ? 'deleted' : 'updated'}`, async () => {
        const back = await changeAll(teamId, done, ({ tags }) => (isDelete ? { deleted: false } : { tags }))
        void refresh()
        if (back.failed > 0) throw new Error(`${plural(back.failed, 'insight')} stayed as they were.`)
      })
    },
  })
  const words = plural(insights.length, 'insight')
  return (
    <>
      <BulkBar count={insights.length} onClear={onClear}>
        <Button size="sm" icon={<Tag size={14} aria-hidden />} onClick={() => setOpen('tags')}>
          Edit tags
        </Button>
        <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setOpen('delete')}>
          Delete selected
        </Button>
      </BulkBar>
      {open === 'tags' && <TagsDialog insights={insights} isSaving={change.isPending} error={change.error} onSave={change.mutate} onClose={() => setOpen(null)} />}
      <ConfirmDialog
        open={open === 'delete'}
        onOpenChange={(next) => !next && setOpen(null)}
        title={`Delete ${words}?`}
        confirmLabel="Delete"
        onConfirm={() => change.mutate('delete')}
        pending={change.isPending}
        error={change.error}
      >
        They also disappear from the dashboards that show them, and their alerts and subscriptions stop.
      </ConfirmDialog>
    </>
  )
}

interface TagsDialogProps {
  insights: readonly Insight[]
  isSaving: boolean
  error: Error | null
  onSave: (tags: { add: string[]; remove: string[] }) => void
  onClose: () => void
}

function TagsDialog({ insights, isSaving, error, onSave, onClose }: TagsDialogProps) {
  const known = useProjectTags(useTeamId())
  const [add, setAdd] = useState<string[]>([])
  const [remove, setRemove] = useState<string[]>([])
  const used = [...new Set(insights.flatMap(({ tags }) => tags))].sort((a, b) => a.localeCompare(b))
  const optionsOf = (tags: readonly string[]) => tags.map((tag) => ({ value: tag, label: tag }))
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} size="sm" title={`Tags of ${plural(insights.length, 'insight')}`}>
      <Form error={error} onSubmit={() => onSave({ add, remove })}>
        <Field label="Add">
          <MultiCombobox allowCustom aria-label="Tags to add" placeholder="Choose or type a tag" loading={known.isPending} options={optionsOf(known.data ?? [])} values={add} onChange={setAdd} />
        </Field>
        {used.length > 0 && (
          <Field label="Remove">
            <MultiCombobox aria-label="Tags to remove" placeholder="Choose a tag" options={optionsOf(used)} values={remove} onChange={setRemove} />
          </Field>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={isSaving} disabled={add.length + remove.length === 0}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
