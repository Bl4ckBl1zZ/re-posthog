import { getRouteApi } from '@tanstack/react-router'
import { Tags } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Input } from '@/components/field'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { useSettled } from '@/lib/use-settled'

import { type EventDefinition, useEventDefinitions } from './api'
import { DefinitionName, DefinitionPanel } from './definition-panel'
import { DefinitionsHeader } from './header'

const route = getRouteApi('/signed-in/project/$teamId/data-management/events')

const FILTERS = [
  { value: 'all', label: 'All events' },
  { value: 'event_custom', label: 'Your own events' },
  { value: 'event_posthog', label: 'Events of the SDKs' },
  { value: 'verified', label: 'Verified events' },
] as const

const HOUR = 3_600_000

/** The server only keeps the hour, so minutes would be made up. */
function Seen({ value }: { value: string | null }) {
  if (value !== null && Date.now() - Date.parse(value) < HOUR) return 'this hour'
  return <TimeAgo value={value} />
}

export function EventDefinitionsPage() {
  const teamId = useTeamId()
  const { q: first, only } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(first ?? '')
  const q = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: (search) => ({ ...search, q: q || undefined }), replace: true })
  }, [navigate, q])
  const [open, setOpen] = useState<EventDefinition | null>(null)
  const isVerified = only === 'verified'
  const events = useEventDefinitions(teamId, q, isVerified ? null : (only ?? null), isVerified || null)
  const columns: Column<EventDefinition>[] = [
    { id: 'name', header: 'Event', cell: (item) => <DefinitionName item={item} onOpen={() => setOpen(item)} /> },
    {
      id: 'seen',
      header: 'Last seen',
      belowOnPhone: true,
      cell: (item) => <Seen value={item.last_seen_at} />,
    },
    {
      id: 'created',
      header: 'First seen',
      belowOnPhone: true,
      cell: (item) => item.created_at !== null && <Seen value={item.created_at} />,
    },
  ]
  return (
    <>
      <DefinitionsHeader />
      <div className="mb-3 flex flex-wrap gap-2">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search events" placeholder="Search events" value={text} onValueChange={setText} />
        </div>
        <Select
          inline
          aria-label="Which events"
          options={FILTERS}
          value={only ?? 'all'}
          onChange={(next) =>
            void navigate({ search: (search) => ({ ...search, only: next === 'all' ? undefined : next }), replace: true })
          }
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Events"
          columns={columns}
          rows={events.rows}
          rowKey={(item) => item.id}
          selectedKey={open?.id ?? null}
          error={events.error}
          onRetry={events.refetch}
          more={events.more}
          empty={
            q || only ? (
              <EmptyState title="Nothing found" />
            ) : (
              <EmptyState icon={<Tags size={20} aria-hidden />} title="No events yet">They are listed here after your app has sent them.</EmptyState>
            )
          }
        />
      </div>
      <DefinitionPanel kind="event_definitions" item={open} onClose={() => setOpen(null)} />
    </>
  )
}
