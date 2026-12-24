import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'

import { useCurrentProject, useTeamId } from '@/app/session'
import { formatDuration } from '@/charts'
import { AppLink } from '@/components/app-link'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { type ListedIssue, listIssues } from '@/features/errors/api'
import { PersonName } from '@/features/persons/person-card'
import { listRecordings, type Recording } from '@/features/replay/api'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { environmentQuery } from '@/features/settings/api'
import { formatNumber } from '@/lib/format'

import { conditionsOf } from './api'
import { errorsLink, recordingsLink } from './row-links'
import { rangeOf } from './search'
import { WebTile } from './tile'
import { useWebState } from './use-search'
import { WhenSeen } from './when-seen'

const VIEW_ALL =
  'inline-flex h-7 shrink-0 items-center rounded-md border border-control bg-surface px-2 text-xs font-medium whitespace-nowrap hover:bg-sunken'

const ACTIVITY = [
  { from: 75, label: 'Very high' },
  { from: 50, label: 'High' },
  { from: 25, label: 'Medium' },
  { from: 0, label: 'Low' },
]
const activityOf = (score: number | undefined) => (score === undefined ? '–' : (ACTIVITY.find(({ from }) => score >= from)?.label ?? 'Low'))

function RecordingRows() {
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const settings = useQuery(environmentQuery(team.id))
  const { from } = search
  const filters = { from: from ?? '-7d', to: search.to, properties: conditionsOf(search), withoutTests: search.external ?? false, min: 0 }
  const list = useQuery({
    queryKey: ['web-recordings', team.id, filters],
    queryFn: ({ signal }) => listRecordings(team.id, { filters, limit: 5 }, team.timezone, null, signal),
    retry: false,
    refetchOnWindowFocus: false,
  })
  const columns: Column<Recording>[] = [
    {
      id: 'person',
      header: 'Person',
      cell: ({ person_id, distinct_id }) => <PersonName person={{ distinctId: distinct_id, ...(person_id && { id: person_id }) }} />,
    },
    {
      id: 'activity',
      header: 'Activity',
      belowOnPhone: true,
      cell: ({ activity_score }) => <span title={activity_score === undefined ? undefined : `${Math.round(activity_score)} of 100`}>{activityOf(activity_score)}</span>,
    },
    { id: 'duration', header: 'Duration', align: 'right', belowOnPhone: true, cell: ({ recording_duration }) => formatDuration(recording_duration) },
    { id: 'play', header: 'Recording', align: 'right', cell: ({ id }) => <RecordingButton sessionId={id} /> },
  ]
  const isOff = settings.data?.session_recording_opt_in === false
  return (
    <DataTable
      label="Recordings"
      columns={columns}
      rows={list.data?.results.slice(0, 5)}
      rowKey={({ id }) => id}
      error={list.error}
      onRetry={() => void list.refetch()}
      empty={
        isOff ? (
          <EmptyState
            title="Recordings are not enabled for this project"
            action={
              <AppLink href={`/project/${team.id}/settings/recordings`} className={VIEW_ALL}>
                Enable recordings
              </AppLink>
            }
          >
            Once they are, new recordings show up here.
          </EmptyState>
        ) : filters.properties.length > 0 ? (
          <EmptyState title="No recordings match the filters">Try other filters, or view all recordings.</EmptyState>
        ) : (
          <EmptyState title="No recordings in this time">Try a longer time range.</EmptyState>
        )
      }
    />
  )
}

/** The newest recordings of the people that the page is about. */
export function RecordingsTile({ className }: { className: string }) {
  const teamId = useTeamId()
  const { search } = useWebState()
  return (
    <WebTile
      title="Session replay"
      className={className}
      buttons={
        <Link {...recordingsLink(teamId, search)} className={VIEW_ALL} aria-label="View all recordings">
          View all
        </Link>
      }
    >
      <WhenSeen>
        <RecordingRows />
      </WhenSeen>
    </WebTile>
  )
}

function ErrorRows() {
  const teamId = useTeamId()
  const { search } = useWebState()
  const range = rangeOf(search)
  const query = {
    date_range: range,
    filters: conditionsOf(search),
    filter_test_accounts: search.external ?? false,
    status: 'active',
    severity: null,
    tag: null,
    assignee: null,
    search: '',
    order_by: 'users',
    ascending: false,
  } as const
  const list = useQuery({
    queryKey: ['web-errors', teamId, query],
    queryFn: ({ signal }) => listIssues(teamId, query, 4, 0, signal),
    retry: false,
    refetchOnWindowFocus: false,
  })
  const columns: Column<ListedIssue>[] = [
    {
      id: 'error',
      header: 'Error',
      cell: ({ id, name, description }) => (
        <span className="flex min-w-0 flex-col">
          <Link
            to="/project/$teamId/error_tracking/$issueId"
            params={{ teamId, issueId: id }}
            search={{ date_from: range.date_from ?? undefined, date_to: range.date_to ?? undefined }}
            className="font-medium wrap-anywhere hover:underline"
          >
            {name || 'Unknown error'}
          </Link>
          <span className="line-clamp-1 text-xs text-muted wrap-anywhere">{description}</span>
        </span>
      ),
    },
    { id: 'users', header: 'Users', align: 'right', cell: ({ aggregations }) => formatNumber(aggregations.users) },
    { id: 'occurrences', header: 'Occurrences', align: 'right', belowOnPhone: true, cell: ({ aggregations }) => formatNumber(aggregations.occurrences) },
    { id: 'last', header: 'Last seen', align: 'right', belowOnPhone: true, cell: ({ last_seen }) => <TimeAgo value={last_seen} /> },
  ]
  return (
    <DataTable
      label="Errors"
      columns={columns}
      rows={list.data?.results}
      rowKey={({ id }) => id}
      error={list.error}
      onRetry={() => void list.refetch()}
      empty={<EmptyState title="No errors found!">Keep up the great work!</EmptyState>}
    />
  )
}

/** The errors that most of these people ran into. */
export function ErrorsTile({ className }: { className: string }) {
  const teamId = useTeamId()
  const { search } = useWebState()
  return (
    <WebTile
      title="Error tracking"
      className={className}
      buttons={
        <Link {...errorsLink(teamId, search)} className={VIEW_ALL} aria-label="View all errors">
          View all
        </Link>
      }
    >
      <WhenSeen>
        <ErrorRows />
      </WhenSeen>
    </WebTile>
  )
}
