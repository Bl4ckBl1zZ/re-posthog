import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { toast } from '@/components/toast'
import { TEXT_LINK } from '@/features/auth/layout'
import { useSettled } from '@/lib/use-settled'

import { createEvent, definitionsKey, definitionTagsQuery, eventByNameQuery } from './api'

export function CreateEventDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Create event"
      description="Create a new event definition before any events are captured. First seen and last seen will be set when the first event is ingested."
    >
      <Content onClose={onClose} />
    </Dialog>
  )
}

function Content({ onClose }: { onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [tags, setTags] = useState<string[]>([])
  const known = useQuery(definitionTagsQuery(teamId, 'event_definitions'))
  const settled = useSettled(name.trim())
  const same = useQuery({ ...eventByNameQuery(teamId, settled), enabled: settled !== '' })
  const existing = settled !== '' && settled === name.trim() ? (same.data ?? null) : null
  const create = useMutation({
    mutationFn: () => createEvent(teamId, { name: name.trim(), description: description.trim(), tags }),
    onSuccess: async (event) => {
      toast.success('Event created')
      onClose()
      void client.invalidateQueries({ queryKey: definitionsKey(teamId, 'event_definitions') })
      void client.invalidateQueries({ queryKey: ['choices', teamId] })
      await navigate({ to: '/project/$teamId/data-management/events/$definitionId', params: { teamId, definitionId: event.id } })
    },
  })
  return (
    <Form error={create.error} onSubmit={() => create.mutate()}>
      <Banner>
        <strong>Note:</strong> Event names cannot be changed after creation. Choose your name carefully.
      </Banner>
      {existing && (
        <Banner tone="warning">
          An event with the name “{existing.name}” already exists.{' '}
          <Link
            to="/project/$teamId/data-management/events/$definitionId"
            params={{ teamId, definitionId: existing.id }}
            onClick={onClose}
            className={TEXT_LINK}
          >
            View existing event
          </Link>
        </Banner>
      )}
      <TextField
        label="Event name"
        name="name"
        placeholder="e.g., user_signed_up"
        value={name}
        onValueChange={setName}
        maxLength={200}
        autoComplete="off"
        required
        autoFocus
      />
      <Field label="Description (optional)" name="description">
        <TextArea value={description} onChange={(event) => setDescription(event.target.value)} placeholder="What does this event represent?" />
      </Field>
      <Field label="Tags (optional)">
        <MultiCombobox
          aria-label="Tags"
          placeholder="Add tags…"
          allowCustom
          options={(known.data ?? []).map((tag) => ({ value: tag, label: tag }))}
          values={tags}
          onChange={setTags}
          loading={known.isPending}
        />
      </Field>
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={name.trim() === '' || existing !== null} loading={create.isPending}>
          Create event
        </Button>
      </DialogActions>
    </Form>
  )
}
