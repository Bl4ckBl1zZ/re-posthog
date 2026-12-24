import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import type { MoreRows } from '@/api/pages'
import { useCurrentProject } from '@/app/session'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { TEXT_LINK } from '@/features/auth/layout'
import { EventDetails } from '@/features/events/event-details'
import { DEFAULT_COLUMNS, DEFAULT_RANGE, type EventRow, toText, useEvents } from '@/features/events/explore'
import { PersonName } from '@/features/persons/person-card'
import { eventLabel } from '@/lib/labels'

import { TableBox } from './section'

/** Of an event or an action that is saved. */
type Which = { event: string } | { action: number; name: string }

export interface ShownEvent {
  uuid: string
  timestamp: string
  event: string
  /** Such as the text of a button. */
  note?: string | null
  distinctId: string
  personId: string | null
  place: string
  library: string
}

interface EventsTableProps {
  rows: ShownEvent[] | undefined
  error: Error | null
  onRetry: () => void
  more?: MoreRows
  /** Where a filter from the details of an event leads to. */
  search: { event?: string; action?: number; action_name?: string }
}

/** Newest events, each of which opens with all of its properties. */
export function EventsTable({ rows, error, onRetry, more, search }: EventsTableProps) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const [open, setOpen] = useState<ShownEvent | null>(null)
  const columns: Column<ShownEvent>[] = [
    {
      id: 'event',
      header: 'Event',
      cell: (row) => (
        <button type="button" onClick={() => setOpen(row)} className="rounded-sm text-left font-medium wrap-anywhere hover:underline">
          {eventLabel(row.event)}
          {row.note && <span className="font-normal text-muted"> “{row.note}”</span>}
        </button>
      ),
    },
    {
      id: 'person',
      header: 'Person',
      belowOnPhone: true,
      cell: ({ distinctId, personId }) => <PersonName person={{ distinctId, ...(personId && { id: personId }) }} />,
    },
    { id: 'place', header: 'URL / Screen', belowOnPhone: true, cell: ({ place }) => <span className="wrap-anywhere">{place}</span> },
    { id: 'library', header: 'Library', belowOnPhone: true, cell: ({ library }) => library },
    { id: 'time', header: 'Time', align: 'right', belowOnPhone: true, cell: ({ timestamp }) => <TimeAgo value={timestamp} /> },
  ]
  return (
    <>
      <TableBox>
        <DataTable
          label="Matching events"
          columns={columns}
          rows={rows}
          rowKey={(row) => row.uuid}
          selectedKey={open?.uuid ?? null}
          error={error}
          onRetry={onRetry}
          {...(more && { more })}
          empty={<EmptyState title="There are no matching events in the last 24 hours" />}
        />
      </TableBox>
      <EventDetails
        teamId={team.id}
        timezone={team.timezone}
        eventKey={open}
        onClose={() => setOpen(null)}
        onFilter={(filter) =>
          void navigate({ to: '/project/$teamId/activity/explore', params: { teamId: team.id }, search: { ...search, filters: [filter] } })
        }
      />
    </>
  )
}

/** The third and fourth of the columns that the list of events starts with. */
const [, , PLACE = '', LIBRARY = ''] = DEFAULT_COLUMNS
const SELECT = ['distinct_id', 'person_id', PLACE, LIBRARY]

const toShown = ({ uuid, timestamp, event, values }: EventRow): ShownEvent => {
  const [distinctId = '', personId = '', place = '', library = ''] = values.map(toText)
  return { uuid, timestamp, event, distinctId, personId: personId || null, place, library }
}

/** The events of the last 24 hours, the newest first. */
export function MatchingEvents({ which }: { which: Which }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const event = 'event' in which ? which.event : null
  const action = 'action' in which ? which.action : null
  const list = useEvents(
    team.id,
    { event, action, properties: [], range: DEFAULT_RANGE, withoutTests: false, sort: null, ascending: false },
    SELECT,
  )
  const search = 'event' in which ? { event: which.event } : { action: which.action, action_name: which.name }
  return (
    <>
      <p className="text-muted">
        Events of the last 24 hours.{' '}
        <Link to="/project/$teamId/activity/explore" params={{ teamId: team.id }} search={search} className={TEXT_LINK}>
          Explore events
        </Link>
      </p>
      <EventsTable
        rows={list.rows?.map(toShown)}
        error={list.error}
        onRetry={() => void client.resetQueries({ queryKey: ['events', team.id] })}
        more={list.more}
        search={search}
      />
    </>
  )
}
