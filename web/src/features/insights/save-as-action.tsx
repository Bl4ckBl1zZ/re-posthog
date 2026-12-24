import { useQueryClient } from '@tanstack/react-query'
import { MousePointerClick } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { isComplete } from '@/components/property-filter/filter'
import { entityName, type EventGroup, type EventsNode, isEventGroup, type SeriesNode } from '@/components/series/series'
import { toast } from '@/components/toast'
import { createAction } from '@/features/actions/api'
import { eventLabel } from '@/lib/labels'


const hasFilters = (node: SeriesNode): node is EventsNode => node.kind === 'EventsNode' && (node.properties ?? []).some(isComplete)

interface SaveAsActionProps {
  teamId: number
  series: readonly SeriesNode[]
  onChange: (series: SeriesNode[]) => void
}

/** Offers an action for each event with filters, and splits events that were combined into series of their own. */
export function SeriesOffers({ teamId, series, onChange }: SaveAsActionProps) {
  const [index, setIndex] = useState<number | null>(null)
  const chosen = index === null ? undefined : series[index]
  const offers = series.flatMap((node, at) => (hasFilters(node) || (isEventGroup(node) && node.nodes.length > 1) ? [{ node, at }] : []))
  if (offers.length === 0) return null
  const split = (group: EventGroup, at: number) => onChange(series.toSpliced(at, 1, ...group.nodes))
  return (
    <>
      {offers.map(({ node, at }) => (
        <div key={at} className="flex flex-wrap items-center gap-2 rounded-md bg-sunken px-2.5 py-1.5 text-xs text-muted">
          <span className="min-w-0 flex-1 wrap-anywhere">
            {isEventGroup(node) ? `${entityName(node)} count as one series.` : `Use “${eventLabel(entityName(node))}” with these filters again?`}
          </span>
          {isEventGroup(node) ? (
            <Button size="sm" onClick={() => split(node, at)}>
              Split events
            </Button>
          ) : (
            <Button size="sm" icon={<MousePointerClick size={12} aria-hidden />} onClick={() => setIndex(at)}>
              Save as action
            </Button>
          )}
        </div>
      ))}
      {chosen && index !== null && hasFilters(chosen) && (
        <NewAction
          teamId={teamId}
          node={chosen}
          onClose={() => setIndex(null)}
          onSaved={(id, name) => {
            const { kind: _kind, event: _event, name: _name, properties: _filters, ...kept } = chosen
            onChange(series.with(index, { ...kept, kind: 'ActionsNode', id, name }))
            setIndex(null)
          }}
        />
      )}
    </>
  )
}

function NewAction({ teamId, node, onClose, onSaved }: { teamId: number; node: EventsNode; onClose: () => void; onSaved: (id: number, name: string) => void }) {
  const client = useQueryClient()
  const [name, setName] = useState(node.custom_name || `${eventLabel(entityName(node))} with filters`)
  const save = useMutation({
    mutationFn: () => createAction(teamId, { name, steps: [{ event: node.event, properties: (node.properties ?? []).filter(isComplete) }] }),
    onSuccess: (action) => {
      void client.invalidateQueries({ queryKey: ['actions', teamId] })
      void client.invalidateQueries({ queryKey: ['choices', teamId, 'actions/'] })
      toast.success('Action saved', 'The insight uses it now.')
      onSaved(action.id, action.name)
    },
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} size="sm" title="Save as action" description="An action is an event with conditions under one name. The insight counts it in place of the event.">
      <Form error={save.error} onSubmit={() => save.mutate()}>
        <TextField label="Name" name="name" required maxLength={400} value={name} onValueChange={setName} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save action
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
