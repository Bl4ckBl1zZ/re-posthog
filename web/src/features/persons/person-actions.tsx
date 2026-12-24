import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { formatNumber, plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Also, deletePerson, deletePersons, mergePersons, peopleKey, type Person, personChoicesQuery, personQuery, splitPerson } from './api'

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

/** What is deleted together with a person. */
function AlsoDelete({ also, onChange }: { also: Also; onChange: (also: Also) => void }) {
  return (
    <>
      <Checkbox label="Also delete all corresponding events." hint="Otherwise they still count in insights." checked={also.events} onChange={(events) => onChange({ ...also, events })} />
      <Checkbox label="Also delete all corresponding recordings." checked={also.recordings} onChange={(recordings) => onChange({ ...also, recordings })} />
      {(also.events || also.recordings) && (
        <p className="text-muted">This happens in the background and can take some time. What was sent after the deletion stays.</p>
      )}
    </>
  )
}

const NOTHING: Also = { events: false, recordings: false }
function noteOf({ events, recordings }: Also): string | undefined {
  const things = [events && 'events', recordings && 'recordings'].filter(Boolean).join(' and ')
  return things ? `The ${things} are deleted in the background.` : undefined
}

export function DeletePerson({ person, open, onClose }: ActionProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [also, setAlso] = useState(NOTHING)
  const remove = useMutation({
    mutationFn: () => deletePerson(teamId, person.uuid, also),
    onSuccess: async () => {
      toast.success('Person deleted', noteOf(also))
      await navigate({ to: '/project/$teamId/persons', params: { teamId } })
      client.removeQueries({ queryKey: personQuery(teamId, person.uuid).queryKey })
      await client.invalidateQueries({ queryKey: peopleKey(teamId) })
    },
  })
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Are you sure you want to delete "${person.name}"?`}
      confirmLabel="Delete person"
      typeToConfirm="delete"
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      <div className="flex flex-col gap-3">
        <p>This action cannot be undone. The person comes back without properties if it sends events again.</p>
        <AlsoDelete also={also} onChange={setAlso} />
      </div>
    </ConfirmDialog>
  )
}

interface DeletePersonsProps {
  ids: readonly string[]
  /** Of the only one. */
  name?: string
  open: boolean
  onClose: () => void
  onDeleted: () => void
}

/** For one or several persons from the list. */
export function DeletePersons({ ids, name, open, onClose, onDeleted }: DeletePersonsProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [also, setAlso] = useState(NOTHING)
  const remove = useMutation({
    mutationFn: () => deletePersons(teamId, ids, also),
    onSuccess: (count) => {
      toast.success(`${plural(count, 'person')} deleted`, noteOf(also))
      setAlso(NOTHING)
      onDeleted()
      onClose()
    },
    // Some may be gone, even if the rest was refused.
    onSettled: () => client.invalidateQueries({ queryKey: peopleKey(teamId) }),
  })
  const what = name === undefined ? plural(ids.length, 'person') : `"${name}"`
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Are you sure you want to delete ${what}?`}
      confirmLabel={`Delete ${plural(ids.length, 'person')}`}
      typeToConfirm="delete"
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      <div className="flex flex-col gap-3">
        <p>This action cannot be undone. They come back without properties if they send events again.</p>
        <AlsoDelete also={also} onChange={setAlso} />
      </div>
    </ConfirmDialog>
  )
}

type SplitMode = 'all' | 'some'
/** Of the server, in one call. */
const MOST_SPLIT = 10_000

/** Undoes merges: IDs of a person become persons of their own. */
export function SplitPerson({ person, open, onClose }: ActionProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Split IDs">
      <SplitForm person={person} onClose={onClose} />
    </Dialog>
  )
}

function SplitForm({ person, onClose }: { person: Person; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const ids = person.distinct_ids
  const [mode, setMode] = useState<SplitMode>('all')
  const [main, setMain] = useState<string | null>(null)
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [search, setSearch] = useState('')
  const split = useMutation({
    mutationFn: () => splitPerson(teamId, person.uuid, mode === 'some' ? { distinct_ids_to_split: [...chosen] } : main === null ? {} : { main_distinct_id: main }),
    onSuccess: async () => {
      toast.success('The IDs are split', 'The events move within a few seconds.')
      onClose()
      await client.invalidateQueries({ queryKey: peopleKey(teamId) })
    },
  })
  const fits = ids.filter((id) => id.toLowerCase().includes(search.trim().toLowerCase()))
  const isAll = chosen.size === ids.length
  const reason = mode === 'all' ? undefined : chosen.size === 0 ? 'Select at least one ID' : isAll ? 'One ID must stay with this person' : chosen.size > MOST_SPLIT ? `Select at most ${formatNumber(MOST_SPLIT)}` : undefined
  const toggle = (id: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(id)
    else next.delete(id)
    setChosen(next)
  }
  return (
    <div className="flex flex-col gap-4">
      <RadioGroup
        label="What should be split?"
        name="mode"
        value={mode}
        onChange={setMode}
        options={[
          { value: 'all', label: 'Split all distinct IDs', hint: `Each of the ${formatNumber(ids.length)} IDs becomes a person of its own.` },
          { value: 'some', label: 'Extract specific distinct IDs', hint: 'Only the selected ones become persons of their own. All others stay here.' },
        ]}
      />
      {mode === 'all' ? (
        <Field label="Main distinct ID (optional)" hint="It stays with this person and keeps the properties. Without a choice, the server takes one.">
          <Combobox
            options={ids.slice(0, 500).map((id) => ({ value: id, label: id }))}
            value={main}
            valueLabel={main ?? ''}
            onChange={(id) => setMain(id)}
            aria-label="Main distinct ID"
          />
        </Field>
      ) : (
        <div className="flex flex-col gap-2">
          {ids.length > 10 && <Input type="search" aria-label="Search IDs" placeholder="Search IDs" value={search} onValueChange={setSearch} />}
          <ul aria-label="Distinct IDs" className="flex max-h-60 flex-col gap-1.5 overflow-y-auto rounded-md border border-line p-3">
            {fits.slice(0, 200).map((id) => (
              <li key={id}>
                <Checkbox label={<span className="font-mono text-xs font-normal wrap-anywhere">{id}</span>} checked={chosen.has(id)} onChange={(on) => toggle(id, on)} />
              </li>
            ))}
            {fits.length > 200 && <li className="text-muted">Search to see the other {formatNumber(fits.length - 200)}.</li>}
          </ul>
        </div>
      )}
      <Banner tone="warning">
        New persons start with the events of their ID, and without properties. This cannot be undone at once: you would have to merge them again.
        {ids.length >= 1000 && ' This person has very many IDs, so it takes a while until all events have moved.'}
      </Banner>
      {split.error && <Banner tone="danger">{split.error.message}</Banner>}
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" loading={split.isPending} disabledReason={reason} onClick={() => split.mutate()}>
          Split
        </Button>
      </DialogActions>
    </div>
  )
}
