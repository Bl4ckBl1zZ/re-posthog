import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query'
import { Settings2, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type Page, projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { type QuickFilter, QuickFilterBar, type QuickChoices } from '@/features/dashboards/quick-filters'

/** PostHog's name of the place where they stand. */
const CONTEXT = 'error-tracking-issue-filters'

const path = (teamId: number, rest = '') => projectPath(teamId, `quick_filters/${rest}`)

export const quickFiltersQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['quick-filters', teamId, CONTEXT],
    queryFn: ({ signal }) =>
      request<Page<QuickFilter>>('GET', path(teamId), { query: { context: CONTEXT }, signal }).then(({ results }) => results),
    refetchOnWindowFocus: false,
  })

interface QuickFiltersProps {
  filters: readonly QuickFilter[]
  choices: QuickChoices
  onChange: (choices: QuickChoices) => void
}

/** Lists of choices for properties that people often filter by, and the button to change which there are. */
export function QuickFilters({ filters, choices, onChange }: QuickFiltersProps) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <QuickFilterBar filters={filters} choices={choices} onChange={onChange} />
      <IconButton label="Configure quick filters" icon={<Settings2 size={14} aria-hidden />} onClick={() => setOpen(true)} />
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Quick filters"
        description="Lists of values on top of the issues, for everybody in the project. What somebody picks is only for them."
      >
        <Edit filters={filters} onClose={() => setOpen(false)} />
      </Dialog>
    </>
  )
}

function Edit({ filters, onClose }: { filters: readonly QuickFilter[]; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [property, setProperty] = useState('')
  const [round, setRound] = useState(0)
  const refresh = () => client.invalidateQueries({ queryKey: ['quick-filters', teamId] })
  const add = useMutation({
    mutationFn: ({ name, values }: { name: string; values: string }) => {
      const options = values
        .split(',')
        .map((value) => value.trim())
        .filter((value) => value !== '')
        .map((value) => ({ id: crypto.randomUUID(), label: value, operator: 'exact', value }))
      const type = options.length > 0 ? 'manual-options' : 'auto-discovery'
      return request<QuickFilter>('POST', path(teamId), { body: { name, property_name: property, type, options, contexts: [CONTEXT] } })
    },
    onSuccess: async () => {
      await refresh()
      setProperty('')
      setRound(round + 1)
    },
  })
  const remove = useMutation({
    mutationFn: ({ id, contexts }: QuickFilter) => {
      // Other pages can have the same one.
      const others = contexts.filter((context) => context !== CONTEXT)
      return others.length > 0
        ? request<unknown>('PATCH', path(teamId, `${id}/`), { body: { contexts: others } })
        : request<unknown>('DELETE', path(teamId, `${id}/`))
    },
    onSuccess: refresh,
  })
  return (
    <div className="flex flex-col gap-4">
      {filters.length > 0 && (
        <ul aria-label="Quick filters" className="flex flex-col rounded-md border border-line">
          {filters.map((filter) => (
            <li key={filter.id} className="flex items-center gap-2 border-b border-line px-3 py-1.5 last:border-b-0">
              <span className="min-w-0 flex-1 wrap-anywhere">
                {filter.name} <span className="font-mono text-xs text-muted">{filter.property_name}</span>
              </span>
              <IconButton
                size="sm"
                label={`Remove ${filter.name}`}
                icon={<Trash2 size={14} aria-hidden />}
                disabled={remove.isPending}
                onClick={() => remove.mutate(filter)}
              />
            </li>
          ))}
        </ul>
      )}
      <Form<{ name: string; values: string }> key={round} error={add.error ?? remove.error} onSubmit={add.mutate}>
        <TextField name="name" label="Name" required maxLength={200} placeholder="Plan" />
        <Field label="Property of the event">
          <KeyPicker
            teamId={teamId}
            types={['event']}
            placeholder="Choose a property"
            filter={property === '' ? null : { type: 'event', key: property, operator: 'exact' }}
            onPick={({ key }) => setProperty(key)}
          />
        </Field>
        <TextField
          name="values"
          label="Values"
          hint="With commas between them. Leave it empty to offer all values that events have."
          placeholder="free, paid"
        />
        <DialogActions>
          <Button onClick={onClose}>Close</Button>
          <Button type="submit" variant="primary" disabled={property === ''} loading={add.isPending}>
            Add quick filter
          </Button>
        </DialogActions>
      </Form>
    </div>
  )
}
