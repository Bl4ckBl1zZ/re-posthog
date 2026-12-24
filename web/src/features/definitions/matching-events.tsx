import { useInfiniteQuery } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import type { MoreRows } from '@/api/pages'
import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useCurrentProject, useTeamId } from '@/app/session'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { TEXT_LINK } from '@/features/auth/layout'
import { EventDetails } from '@/features/events/event-details'
import { PersonName } from '@/features/persons/person-card'
import { eventLabel } from '@/lib/labels'

import { TableBox } from './section'

/** The last 24 hours. */
const SINCE = '-24h'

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
  search?: { event?: string; action?: number; action_name?: string }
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
          void navigate({ to: '/project/$teamId/activity/explore', params: { teamId: team.id }, search: { ...search, date_from: SINCE, filters: [filter] } })
        }
      />
    </>
  )
}

const PAGE = 50
/** What each row shows. A page of its own begins behind the last event of the one before. */
const SELECT = ['uuid', 'timestamp', 'event', 'distinct_id', 'person_id', 'coalesce(properties.$current_url, properties.$screen_name)', 'properties.$lib']

const toShown = (values: unknown[]): ShownEvent => {
  const [uuid = '', timestamp = '', event = '', distinctId = '', personId = '', place = '', library = ''] = values.map((value) =>
    value === null || value === undefined ? '' : String(value),
  )
  return { uuid, timestamp, event, distinctId, personId: personId || null, place, library }
}

/** The events of the last 24 hours, the newest first. */
export function MatchingEvents({ which }: { which: Which }) {
  const teamId = useTeamId()
  const query = {
    kind: 'EventsQuery',
    select: SELECT,
    ...('event' in which ? { event: which.event } : { actionId: which.action }),
    after: SINCE,
    orderBy: ['timestamp DESC'],
    limit: PAGE,
  }
  const list = useInfiniteQuery({
    queryKey: ['events', teamId, 'matching', query],
    queryFn: ({ pageParam, signal }) =>
      request<QueryAnswer<unknown[][]>>('POST', environmentPath(teamId, 'query/'), {
        body: { query: { ...query, ...(pageParam !== null && { before: pageParam }) } },
        signal,
      }),
    initialPageParam: null as string | null,
    getNextPageParam: ({ results, hasMore }) => {
      const last = results.at(-1)
      return hasMore && last ? `${String(last[1])}|${String(last[0])}` : null
    },
    retry: false,
    // Each page goes through a day of events. Not again whenever somebody comes back to the tab.
    refetchOnWindowFocus: false,
    staleTime: 60_000,
  })
  const search = { ...('event' in which ? { event: which.event } : { action: which.action, action_name: which.name }), date_from: SINCE }
  return (
    <>
      <p className="text-muted">
        Events of the last 24 hours.{' '}
        <Link to="/project/$teamId/activity/explore" params={{ teamId }} search={search} className={TEXT_LINK}>
          Explore events
        </Link>
      </p>
      <EventsTable
        rows={list.data?.pages.flatMap(({ results }) => results.map(toShown))}
        error={list.isFetchNextPageError ? null : list.error}
        onRetry={() => void list.refetch()}
        more={{
          hasMore: list.hasNextPage,
          isLoading: list.isFetchingNextPage,
          error: list.isFetchNextPageError ? list.error : null,
          load: () => void list.fetchNextPage(),
        }}
        search={search}
      />
    </>
  )
}
