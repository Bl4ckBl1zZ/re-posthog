import { useQueryClient } from '@tanstack/react-query'
import { RefreshCw, X } from 'lucide-react'
import type { ReactNode } from 'react'

import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { FilterBar } from '@/components/filter-bar'
import { Switch } from '@/components/switch'
import { PersonName } from '@/features/persons/person-card'

import type { AiState } from './state'

function Chip({ label, onRemove, children }: { label: string; onRemove: () => void; children: ReactNode }) {
  return (
    <Button size="sm" onClick={onRemove} aria-label={`Remove the filter for ${label}`}>
      <span className="max-w-72 truncate">{children}</span>
      <X size={12} aria-hidden />
    </Button>
  )
}

/** The line between the tabs and what they show. The same on all of them. */
export function FilterRow({ ai, children }: { ai: AiState; children?: ReactNode }) {
  const { search, change, filters } = ai
  const queryClient = useQueryClient()
  return (
    <div className="mb-4 flex flex-wrap items-center gap-2 border-b border-line pb-3">
      <DateRangePicker
        value={{ date_from: filters.date_from, date_to: filters.date_to }}
        onChange={({ date_from, date_to }) => change({ from: date_from ?? 'all', to: date_to ?? undefined })}
      />
      <FilterBar
        groups={['event_properties', 'person_properties', 'cohorts']}
        eventNames={['$ai_generation', '$ai_span', '$ai_trace', '$ai_embedding']}
        filters={search.filters ?? []}
        onChange={(next) => change({ filters: next.length > 0 ? next : undefined })}
      />
      {search.model !== undefined && (
        <Chip label="the model" onRemove={() => change({ model: undefined })}>
          Model: {search.model}
        </Chip>
      )}
      {search.user !== undefined && (
        <Chip label="the user" onRemove={() => change({ user: undefined })}>
          User: <PersonName plain person={{ distinctId: search.user }} />
        </Chip>
      )}
      {search.tool !== undefined && (
        <Chip label="the tool" onRemove={() => change({ tool: undefined })}>
          Tool: {search.tool}
        </Chip>
      )}
      {search.error !== undefined && (
        <Chip label="the error" onRemove={() => change({ error: undefined })}>
          Error: {search.error}
        </Chip>
      )}
      <span className="flex-1" />
      <Switch label="Leave out internal and test users" checked={ai.withoutTests} onChange={ai.setWithoutTests} />
      {children}
      <IconButton
        label="Reload"
        icon={<RefreshCw size={14} aria-hidden />}
        onClick={() => void queryClient.invalidateQueries({ queryKey: ['ai', ai.teamId] })}
      />
    </div>
  )
}

/** Only for traces and generations: another way to the ones that failed. */
export function OnlyErrors({ ai }: { ai: AiState }) {
  return <Switch label="Only with errors" checked={ai.search.errors ?? false} onChange={(on) => ai.change({ errors: on || undefined })} />
}
