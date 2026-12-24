import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { plural } from '@/lib/format'

import { changeDefinitions, definitionTagsQuery, type Kind, type TagsAction } from './api'

const ACTIONS: { value: TagsAction; label: string; description: string }[] = [
  { value: 'add', label: 'Add', description: 'To the tags that are there.' },
  { value: 'remove', label: 'Remove', description: 'Only these. All others stay.' },
  { value: 'set', label: 'Replace all', description: 'Every other tag is taken away.' },
]

interface BulkTagsDialogProps {
  kind: Kind
  ids: readonly string[]
  open: boolean
  onClose: () => void
  /** Gets how many were changed. */
  onDone: (updated: number) => void
}

export function BulkTagsDialog({ kind, ids, open, onClose, onDone }: BulkTagsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={`Update tags for ${plural(ids.length, 'item')}`}>
      <Content kind={kind} ids={ids} onClose={onClose} onDone={onDone} />
    </Dialog>
  )
}

function Content({ kind, ids, onClose, onDone }: Omit<BulkTagsDialogProps, 'open'>) {
  const teamId = useTeamId()
  const [action, setAction] = useState<TagsAction>('add')
  const [tags, setTags] = useState<string[]>([])
  const known = useQuery(definitionTagsQuery(teamId, kind))
  const save = useMutation({
    mutationFn: () => changeDefinitions(teamId, kind, ids, { tags_action: action, tags }),
    onSuccess: (updated) => {
      onClose()
      onDone(updated)
    },
  })
  return (
    <Form error={save.error} onSubmit={() => save.mutate()}>
      <Field label="Action">
        <Select aria-label="Action" options={ACTIONS} value={action} onChange={setAction} />
      </Field>
      <Field label="Tags">
        <MultiCombobox
          aria-label="Tags"
          placeholder="Choose or type tags"
          allowCustom={action !== 'remove'}
          options={(known.data ?? []).map((tag) => ({ value: tag, label: tag }))}
          values={tags}
          onChange={setTags}
          loading={known.isPending}
        />
      </Field>
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        {/* To replace all tags by none takes them away, which can be meant. */}
        <Button type="submit" variant="primary" disabled={tags.length === 0 && action !== 'set'} loading={save.isPending}>
          Update tags
        </Button>
      </DialogActions>
    </Form>
  )
}
