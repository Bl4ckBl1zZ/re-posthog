import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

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

/** The third and fourth of the columns that the list of events starts with. */
const [, , PLACE = '', LIBRARY = ''] = DEFAULT_COLUMNS
const SELECT = ['distinct_id', 'person_id', PLACE, LIBRARY]

/** The events of the last 24 hours, the newest first. Each opens with all of its properties. */
export function MatchingEvents({ which }: { which: Which }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [open, setOpen] = useState<EventRow | null>(null)
  const event = 'event' in which ? which.event : null
  const action = 'action' in which ? which.action : null
  const list = useEvents(
    team.id,
    { event, action, properties: [], range: DEFAULT_RANGE, withoutTests: false, sort: null, ascending: false },
    SELECT,
  )
  const link = 'event' in which ? { event: which.event } : { action: which.action, action_name: which.name }
  const columns: Column<EventRow>[] = [
    {
      id: 'event',
      header: 'Event',
      cell: (row) => (
        <button type="button" onClick={() => setOpen(row)} className="rounded-sm text-left font-medium wrap-anywhere hover:underline">
          {eventLabel(row.event)}
        </button>
      ),
    },
    {
      id: 'person',
      header: 'Person',
      belowOnPhone: true,
      cell: ({ values }) => {
        const [distinctId, id] = values.map(toText)
        return <PersonName person={{ distinctId: distinctId ?? '', ...(id && { id }) }} />
      },
    },
    { id: 'place', header: 'URL / Screen', belowOnPhone: true, cell: ({ values }) => <span className="wrap-anywhere">{toText(values[2])}</span> },
    { id: 'library', header: 'Library', belowOnPhone: true, cell: ({ values }) => toText(values[3]) },
    { id: 'time', header: 'Time', align: 'right', belowOnPhone: true, cell: (row) => <TimeAgo value={row.timestamp} /> },
  ]
  return (
    <>
      <p className="text-muted">
        Events of the last 24 hours.{' '}
        <Link
          to="/project/$teamId/activity/explore"
          params={{ teamId: team.id }}
          search={link}
          className={TEXT_LINK}
        >
          Explore events
        </Link>
      </p>
      <TableBox>
        <DataTable
          label="Matching events"
          columns={columns}
          rows={list.rows}
          rowKey={(row) => row.uuid}
          selectedKey={open?.uuid ?? null}
          error={list.error}
          onRetry={() => void client.resetQueries({ queryKey: ['events', team.id] })}
          more={list.more}
          empty={<EmptyState title="There are no matching events in the last 24 hours" />}
        />
      </TableBox>
      <EventDetails
        teamId={team.id}
        timezone={team.timezone}
        eventKey={open}
        onClose={() => setOpen(null)}
        onFilter={(filter) =>
          void navigate({ to: '/project/$teamId/activity/explore', params: { teamId: team.id }, search: { ...link, filters: [filter] } })
        }
      />
    </>
  )
}
