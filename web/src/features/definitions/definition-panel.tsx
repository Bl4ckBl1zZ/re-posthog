import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, TextArea } from '@/components/field'
import { Form } from '@/components/form'
import { Select, type SelectOption } from '@/components/select'
import { SidePanel } from '@/components/side-panel'
import { toast } from '@/components/toast'

import {
  changeDefinition,
  type DefinitionChange,
  definitionTagsQuery,
  type EventDefinition,
  type Kind,
  type PropertyDefinition,
  type PropertyType,
} from './api'
import { labelOf, TYPES } from './definition-name'
import { OwnerSelect } from './owner-select'
import { PrimaryPropertyField } from './primary-property'
import { refreshDefinitions } from './refresh'

export type Status = 'verified' | 'visible' | 'hidden'
export const statusOf = ({ verified, hidden }: { verified: boolean; hidden: boolean }): Status =>
  verified ? 'verified' : hidden ? 'hidden' : 'visible'

/** What each state means for the pickers. */
export const statusText = (status: Status, noun: string) =>
  ({
    verified: `This ${noun} is verified and can be used in filters and other selection components.`,
    visible: `This ${noun} is visible and can be used in filters and other selection components.`,
    hidden: `This ${noun} is hidden and will not appear in filters and other selection components.`,
  })[status]

interface PanelProps {
  kind: Kind
  /** Null closes the panel. */
  item: EventDefinition | PropertyDefinition | null
  onClose: () => void
}

/** Edits a definition next to the list, or next to its page. */
export function DefinitionPanel({ kind, item, onClose }: PanelProps) {
  return (
    <SidePanel open={item !== null} onClose={onClose} title={item ? `Edit ${labelOf(kind, item.name)}` : ''} contentKey={item?.id ?? ''}>
      {item && <Editor key={item.id} kind={kind} item={item} onClose={onClose} />}
    </SidePanel>
  )
}

function Editor({ kind, item, onClose }: PanelProps & { item: EventDefinition | PropertyDefinition }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const noun = kind === 'event_definitions' ? 'event' : 'property'
  const [description, setDescription] = useState(item.description)
  const [tags, setTags] = useState(item.tags)
  const [status, setStatus] = useState(statusOf(item))
  const [type, setType] = useState<PropertyType | 'unknown' | null>('property_type' in item ? (item.property_type ?? 'unknown') : null)
  const isEvent = kind === 'event_definitions'
  const event = isEvent ? (item as EventDefinition) : null
  const [owner, setOwner] = useState(event?.owner?.id ?? null)
  const [primary, setPrimary] = useState(event?.primary_property ?? null)
  const known = useQuery(definitionTagsQuery(teamId, kind))
  const save = useMutation({
    mutationFn: (change: DefinitionChange) => changeDefinition(teamId, kind, item.id, change),
    onSuccess: async () => {
      toast.success('Saved')
      onClose()
      await refreshDefinitions(client, teamId, kind)
    },
  })
  const states: SelectOption<Status>[] = [
    { value: 'verified', label: 'Verified', description: statusText('verified', noun) },
    { value: 'visible', label: 'Visible', description: statusText('visible', noun) },
    { value: 'hidden', label: 'Hidden', description: statusText('hidden', noun) },
  ]
  return (
    <Form
      error={save.error}
      onSubmit={() =>
        save.mutate({
          tags,
          description: description.trim(),
          verified: status === 'verified',
          hidden: status === 'hidden',
          ...(type !== null && { property_type: type === 'unknown' ? null : type }),
          ...(event && owner !== (event.owner?.id ?? null) && { owner }),
          ...(event && primary !== (event.primary_property ?? null) && { primary_property: primary }),
        })
      }
    >
      <div className="flex flex-wrap items-center gap-2 text-muted">
        {noun === 'event' ? 'Event name:' : 'Property name:'}
        <Badge>
          <span className="font-mono">{item.name}</span>
        </Badge>
      </div>
      <Field label="Tags">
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
      <Field label="Description" name="description">
        <TextArea
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          placeholder={`What this ${noun} means, and when it is sent`}
        />
      </Field>
      <Field label="Status">
        <Select aria-label="Status" options={states} value={status} onChange={setStatus} />
      </Field>
      {event && (
        <>
          <Field label="Owner" name="owner">
            <OwnerSelect value={owner} current={event.owner ?? null} onChange={setOwner} />
          </Field>
          <PrimaryPropertyField event={item.name} value={primary} onChange={setPrimary} />
        </>
      )}
      {type !== null && (
        <Field label="Property type" name="property_type" hint="Decides how filters compare it, also for past events.">
          <Select options={TYPES} value={type} onChange={setType} />
        </Field>
      )}
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" loading={save.isPending}>
          Save
        </Button>
      </div>
    </Form>
  )
}
