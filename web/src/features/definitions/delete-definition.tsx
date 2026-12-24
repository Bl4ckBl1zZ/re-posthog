import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { ConfirmDialog } from '@/components/dialog'
import { RadioGroup } from '@/components/radio-group'
import { toast } from '@/components/toast'
import { tryEventFilter } from '@/features/settings/api'
import { formatNumber } from '@/lib/format'

import { deleteDefinition, type EventDefinition, type Kind, type PropertyDefinition, stopStoring } from './api'
import { labelOf } from './definition-name'
import { refreshDefinitions } from './refresh'

interface DeleteDefinitionProps {
  kind: Kind
  item: EventDefinition | PropertyDefinition
  open: boolean
  onClose: () => void
  onDeleted: () => void
}

/** Forgets a definition. Events can also be dropped from then on, instead of only being forgotten. */
export function DeleteDefinition({ kind, item, open, onClose, onDeleted }: DeleteDefinitionProps) {
  const { team, isProjectAdmin } = useCurrentProject()
  const client = useQueryClient()
  const [mode, setMode] = useState<'only' | 'stop'>('only')
  const noun = kind === 'event_definitions' ? 'event' : 'property'
  // Charts, recordings and other pages are made of the events of the libraries. The rules are a setting of admins.
  const canStop = kind === 'event_definitions' && !item.name.startsWith('$') && isProjectAdmin
  const stops = canStop && mode === 'stop'
  // Without an answer, the question is the same but for the number.
  const recent = useQuery({
    queryKey: ['event-filter-trial', team.id, 'name', item.name],
    queryFn: ({ signal }) => tryEventFilter(team.id, { type: 'condition', field: 'event_name', operator: 'exact', value: item.name }, signal),
    enabled: open && stops,
    staleTime: 60_000,
    retry: false,
  })
  const again = `The definition will be re-created if the ${noun} is seen again.`
  const remove = useMutation({
    mutationFn: async () => {
      // First, so that no event brings the definition back in between.
      if (stops) await stopStoring(client, team.id, item.name)
      await deleteDefinition(team.id, kind, item.id)
    },
    onSuccess: () => {
      toast.success('Definition deleted', stops ? 'Its events are dropped. Data management, Event ingestion filtering can store them again.' : undefined)
      onClose()
      onDeleted()
      void refreshDefinitions(client, team.id, kind)
    },
  })
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Delete ${noun} definition ${labelOf(kind, item.name)}?`}
      confirmLabel={stops ? 'Delete and drop events' : 'Delete definition'}
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      <div className="flex flex-col gap-3">
        <p>The {noun} definition will disappear from selectors. Existing event data will not be deleted.</p>
        {canStop ? (
          <RadioGroup
            label="What to delete"
            name="mode"
            value={mode}
            onChange={setMode}
            options={[
              { value: 'only', label: 'Delete definition only', hint: again },
              {
                value: 'stop',
                label: 'Delete and stop ingesting',
                hint: 'New events are dropped before they enter the database and can’t be recovered.',
              },
            ]}
          />
        ) : (
          <p>{again}</p>
        )}
        {stops && recent.data && (
          <p role="status">In the last 24 hours, {recent.data.dropped === 1 ? '1 event' : `${formatNumber(recent.data.dropped)} events`} had this name.</p>
        )}
      </div>
    </ConfirmDialog>
  )
}
