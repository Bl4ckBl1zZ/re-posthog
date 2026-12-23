import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { deletePerson, deletePersons, mergePersons, peopleKey, type Person, personChoicesQuery, personQuery } from './api'

interface ActionProps {
  person: Person
  open: boolean
  onClose: () => void
}

export function MergePerson({ person, open, onClose }: ActionProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [search, setSearch] = useState('')
  const [other, setOther] = useState<{ id: string; name: string } | null>(null)
  const settled = useSettled(search.trim())
  const choices = useQuery({
    ...personChoicesQuery(teamId, settled),
    enabled: open,
    placeholderData: keepPreviousData,
  })
  const found = choices.data?.results.filter(({ uuid }) => uuid !== person.uuid) ?? []
  const merge = useMutation({
    mutationFn: (id: string) => mergePersons(teamId, person.uuid, [id]),
    onSuccess: async (merged) => {
      toast.success('Merged', `${other?.name ?? 'The other person'} is now a part of ${merged.name}.`)
      setOther(null)
      onClose()
      await client.invalidateQueries({ queryKey: peopleKey(teamId) })
      client.setQueryData(personQuery(teamId, person.uuid).queryKey, merged)
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Merge another person into ${person.name}`}
      description="For someone who appears twice."
    >
      <div className="flex flex-col gap-4">
        <Field label="Other person" hint="Search by name, e-mail address or whole distinct ID.">
          <Combobox
            options={found.map(({ uuid, name, distinct_ids: ids }) => ({
              value: uuid,
              label: name,
              ...(ids[0] !== undefined && ids[0] !== name && { description: ids[0] }),
            }))}
            // The server also finds by distinct ids that are not in the list.
            value={other?.id ?? null}
            valueLabel={other?.name ?? ''}
            onChange={(id, option) => setOther({ id, name: option.label })}
            onSearch={setSearch}
            loading={choices.isFetching}
            aria-label="Other person"
          />
        </Field>
        <p className="text-muted">
          {person.name} gets all events, distinct IDs and recordings of the other person, and the properties that it does not
          have yet. You can split the IDs off again later, but the properties of the other person stay here.
        </p>
        {merge.error && <Banner tone="danger">{merge.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!other} loading={merge.isPending} onClick={() => other && merge.mutate(other.id)}>
            Merge
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

export function DeletePerson({ person, open, onClose }: ActionProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [withEvents, setWithEvents] = useState(false)
  const remove = useMutation({
    mutationFn: () => deletePerson(teamId, person.uuid, withEvents),
    onSuccess: async () => {
      toast.success('Person deleted', withEvents ? 'The events are deleted in the background.' : undefined)
      await navigate({ to: '/project/$teamId/persons', params: { teamId } })
      client.removeQueries({ queryKey: personQuery(teamId, person.uuid).queryKey })
      await client.invalidateQueries({ queryKey: peopleKey(teamId) })
    },
  })
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Delete ${person.name}?`}
      confirmLabel="Delete person"
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      <div className="flex flex-col gap-3">
        <p>The person and all its properties are deleted for good. It comes back empty if it sends events again.</p>
        <Checkbox
          label="Delete all events too"
          hint="Otherwise they still count in insights."
          checked={withEvents}
          onChange={setWithEvents}
        />
      </div>
    </ConfirmDialog>
  )
}

/** For several persons from the list. */
export function DeletePersons({
  ids,
  open,
  onClose,
  onDeleted,
}: {
  ids: readonly string[]
  open: boolean
  onClose: () => void
  onDeleted: () => void
}) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [withEvents, setWithEvents] = useState(false)
  const remove = useMutation({
    mutationFn: () => deletePersons(teamId, ids, withEvents),
    onSuccess: (count) => {
      toast.success(`${plural(count, 'person')} deleted`, withEvents ? 'The events are deleted in the background.' : undefined)
      onDeleted()
      onClose()
    },
    // Some may be gone, even if the rest was refused.
    onSettled: () => client.invalidateQueries({ queryKey: peopleKey(teamId) }),
  })
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Delete ${plural(ids.length, 'person')}?`}
      confirmLabel={`Delete ${plural(ids.length, 'person')}`}
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      <div className="flex flex-col gap-3">
        <p>They are deleted for good with all their properties. They come back empty if they send events again.</p>
        <Checkbox
          label="Delete all their events too"
          hint="Otherwise they still count in insights."
          checked={withEvents}
          onChange={setWithEvents}
        />
      </div>
    </ConfirmDialog>
  )
}
