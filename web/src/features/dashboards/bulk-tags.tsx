import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { useProjectTags } from '@/components/tag-editor'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { dashboardsKey, type DashboardSummary, updateDashboard } from './api'

export type TagChange = 'add' | 'remove' | 'set'

/** The tags of one thing after the change. Without those that it has twice. */
export function changedTags(before: readonly string[], how: TagChange, tags: readonly string[]): string[] {
  if (how === 'set') return [...new Set(tags)]
  if (how === 'remove') return before.filter((tag) => !tags.includes(tag))
  return [...new Set([...before, ...tags])]
}

interface BulkTagsDialogProps {
  dashboards: readonly Pick<DashboardSummary, 'id' | 'tags'>[]
  onClose: () => void
  onDone: () => void
}

/** Changes the tags of many dashboards at once. */
export function BulkTagsDialog({ dashboards, onClose, onDone }: BulkTagsDialogProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const known = useProjectTags(teamId)
  const [how, setHow] = useState<TagChange>('add')
  const [tags, setTags] = useState<string[]>([])
  const there = [...new Set(dashboards.flatMap((dashboard) => dashboard.tags))]
  const put = (wanted: readonly { id: number; tags: string[] }[]) =>
    wanted.reduce<Promise<unknown>>((before, { id, tags: next }) => before.then(() => updateDashboard(teamId, id, { tags: next })), Promise.resolve())
  const refresh = () => Promise.all([client.invalidateQueries({ queryKey: dashboardsKey(teamId) }), client.invalidateQueries({ queryKey: ['tags', teamId] })])
  const save = useMutation({
    mutationFn: async () => {
      const wanted = dashboards.map(({ id, tags: before }) => ({ id, tags: changedTags(before, how, tags), before }))
      const changed = wanted.filter((item) => item.tags.length !== item.before.length || item.tags.some((tag) => !item.before.includes(tag)))
      await put(changed)
      return changed.map(({ id, before }) => ({ id, tags: before }))
    },
    onSuccess: (before) => {
      onDone()
      onClose()
      if (before.length === 0) toast.success('The tags were like this already')
      else toast.undo(`Tags of ${plural(before.length, 'dashboard')} changed`, () => put(before).then(refresh))
    },
    // Also after an error: a part of many can be done.
    onSettled: refresh,
  })
  const options = (how === 'remove' ? there : (known.data ?? there)).map((tag) => ({ value: tag, label: tag }))
  return (
    <Dialog open size="sm" onOpenChange={(open) => !open && onClose()} title={`Update tags of ${plural(dashboards.length, 'dashboard')}`}>
      <Form error={save.error} onSubmit={() => save.mutate()}>
        <Field label="Change">
          <Select
            value={how}
            onChange={(next) => {
              setHow(next)
              setTags([])
            }}
            options={[
              { value: 'add', label: 'Add tags' },
              { value: 'remove', label: 'Remove tags' },
              { value: 'set', label: 'Replace all tags' },
            ]}
          />
        </Field>
        <Field label="Tags">
          <MultiCombobox options={options} values={tags} onChange={setTags} allowCustom={how !== 'remove'} loading={known.isPending} placeholder="Choose tags" />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={tags.length === 0 && how !== 'set'} loading={save.isPending}>
            Update tags
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
