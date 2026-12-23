import { useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { SidePanel } from '@/components/side-panel'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'

import {
  changeDefinition,
  definitionsKey,
  type DefinitionChange,
  deleteDefinition,
  type EventDefinition,
  type Kind,
  type PropertyDefinition,
  type PropertyType,
} from './api'

const TYPES: { value: PropertyType | 'unknown'; label: string }[] = [
  { value: 'unknown', label: 'Not known' },
  { value: 'String', label: 'Text' },
  { value: 'Numeric', label: 'Number' },
  { value: 'Boolean', label: 'True or false' },
  { value: 'DateTime', label: 'Date and time' },
  { value: 'Duration', label: 'Duration in seconds' },
]
export const typeLabel = (type: PropertyType | null) => TYPES.find(({ value }) => value === (type ?? 'unknown'))?.label

/** The name in a list, with what someone wrote about it. */
export function DefinitionName({ item, onOpen }: { item: EventDefinition | PropertyDefinition; onOpen: () => void }) {
  return (
    <div className="flex min-w-0 flex-col items-start gap-0.5">
      <span className="flex max-w-full flex-wrap items-center gap-1.5">
        <button type="button" onClick={onOpen} className="rounded-sm text-left font-medium wrap-anywhere text-accent hover:underline">
          {item.name}
        </button>
        {item.verified && <Badge tone="success">Verified</Badge>}
        {item.hidden && <Badge>Hidden</Badge>}
        {item.tags.map((tag) => (
          <Badge key={tag}>{tag}</Badge>
        ))}
      </span>
      {item.description && <span className="line-clamp-2 text-xs text-muted">{item.description}</span>}
    </div>
  )
}

interface PanelProps {
  kind: Kind
  /** Null closes the panel. */
  item: EventDefinition | PropertyDefinition | null
  onClose: () => void
}

export function DefinitionPanel({ kind, item, onClose }: PanelProps) {
  return (
    <SidePanel open={item !== null} onClose={onClose} title={item?.name ?? ''} contentKey={item?.id ?? ''}>
      {item && <Editor key={item.id} kind={kind} item={item} onClose={onClose} />}
    </SidePanel>
  )
}

function Editor({ kind, item, onClose }: PanelProps & { item: EventDefinition | PropertyDefinition }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [description, setDescription] = useState(item.description)
  const [tags, setTags] = useState(item.tags.join(', '))
  const [verified, setVerified] = useState(item.verified)
  const [hidden, setHidden] = useState(item.hidden)
  const [type, setType] = useState<PropertyType | 'unknown' | null>('property_type' in item ? (item.property_type ?? 'unknown') : null)
  const [asking, setAsking] = useState(false)
  const done = async (message: string) => {
    toast.success(message)
    onClose()
    // The pickers of the whole app show these too.
    await Promise.all([
      client.invalidateQueries({ queryKey: definitionsKey(teamId, kind) }),
      client.invalidateQueries({ queryKey: [kind === 'event_definitions' ? 'choices' : 'property-definitions', teamId] }),
    ])
  }
  const save = useMutation({
    mutationFn: (change: DefinitionChange) => changeDefinition(teamId, kind, item.id, change),
    onSuccess: () => done('Saved'),
  })
  const remove = useMutation({
    mutationFn: () => deleteDefinition(teamId, kind, item.id),
    onSuccess: () => done('Definition deleted'),
  })
  const noun = kind === 'event_definitions' ? 'event' : 'property'
  return (
    <Form
      error={save.error}
      onSubmit={() =>
        save.mutate({
          description: description.trim(),
          tags: [...new Set(tags.split(',').map((tag) => tag.trim()))].filter((tag) => tag !== ''),
          verified,
          hidden,
          ...(type !== null && { property_type: type === 'unknown' ? null : type }),
        })
      }
    >
      <Field label="Description" name="description">
        <TextArea
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          placeholder={`What this ${noun} means, and when it is sent`}
        />
      </Field>
      <TextField label="Tags" name="tags" hint="Separate them with commas." value={tags} onValueChange={setTags} />
      {type !== null && (
        <Field label="Kind of value" name="property_type" hint="Decides how filters compare it, also for past events.">
          <Select options={TYPES} value={type} onChange={setType} />
        </Field>
      )}
      <Checkbox label="Verified" hint="You checked that it is right." checked={verified} onChange={setVerified} />
      <Checkbox label="Hidden" hint="Left out where you pick an event or a property." checked={hidden} onChange={setHidden} />
      <div className="flex justify-between gap-2">
        <Button variant="ghost" icon={<Trash2 size={14} aria-hidden />} onClick={() => setAsking(true)}>
          Delete
        </Button>
        <Button type="submit" variant="primary" loading={save.isPending}>
          Save
        </Button>
      </div>
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`Delete the definition of ${item.name}?`}
        confirmLabel="Delete definition"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        The description and tags are lost. Events stay as they are, and the {noun} is listed again when your app sends it.
      </ConfirmDialog>
    </Form>
  )
}
