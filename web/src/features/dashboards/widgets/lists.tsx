import { Link, linkOptions } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { Sparkline } from '@/charts'
import { Badge } from '@/components/badge'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { type ListedIssue, listIssues } from '@/features/errors/api'
import { StatusBadge as IssueBadge } from '@/features/errors/parts'
import { type EventRow, fetchNewest, toKey, toText } from '@/features/events/explore'
import { type Experiment, experimentsQuery } from '@/features/experiments/api'
import { conclusionLabel, StatusBadge } from '@/features/experiments/status'
import { type Log, listLogs, viewsQuery } from '@/features/logs/api'
import { formatLogTime } from '@/features/logs/format'
import { LevelBadge } from '@/features/logs/level-badge'
import { listRecordings, playlistQuery } from '@/features/replay/api'
import { RecordingTable } from '@/features/replay/recording-table'
import { readSavedFilter } from '@/features/replay/saved'
import { cx } from '@/lib/cx'
import { formatCompact, formatDate, formatDateTime } from '@/lib/format'

import { checkKnown, leavesOutTests, orGone, WidgetFrame, WidgetProblem, type WidgetProps } from './frame'
import { readEvents, readExperiments, readIssues, readLogs, readRecordings, readSavedView } from './settings'

const MORE = 'rounded-sm text-accent hover:underline'

export function RecordingsWidget(props: WidgetProps) {
  const { teamId, settings, name } = props
  const { team } = useCurrentProject()
  return (
    <WidgetFrame
      {...props}
      more={
        <Link to="/project/$teamId/replay" params={{ teamId }} className={MORE}>
          All recordings
        </Link>
      }
      load={async (client, signal) => {
        const { value, unknown } = readRecordings(settings)
        checkKnown(unknown)
        const { savedFilter, search } = value
        let withoutTests: boolean
        let own = search
        if (savedFilter === undefined) withoutTests = await leavesOutTests(client, teamId, value.withoutTests)
        else {
          const playlist = await client.fetchQuery({ ...playlistQuery(teamId, savedFilter), retry: false }).catch(orGone('The saved filter does not exist'))
          const saved = readSavedFilter(playlist.filters)
          checkKnown(saved.unknown, `The saved filter “${playlist.name || savedFilter}”`)
          // It replaces everything but the order and the number.
          const { order, direction } = search.filters
          withoutTests = saved.value.withoutTests
          own = { ...search, ...saved.value, filters: { ...saved.value.filters, order, direction } }
        }
        return listRecordings(teamId, { ...own, withoutTests }, team.timezone, null, signal)
      }}
    >
      {({ results, next }) => (
        <RecordingTable
          compact
          label={name}
          rows={results}
          error={null}
          onRetry={() => undefined}
          empty={
            next === null ? (
              <EmptyState title="No recordings">None fits the settings of this widget.</EmptyState>
            ) : (
              <EmptyState title="No recordings found yet">Few fit the settings of this widget. Choose a shorter time or fewer filters.</EmptyState>
            )
          }
        />
      )}
    </WidgetFrame>
  )
}

export function IssuesWidget(props: WidgetProps) {
  const { teamId, settings, name } = props
  const status = readIssues(settings).value.query.status
  const columns: Column<ListedIssue>[] = [
    {
      id: 'issue',
      header: 'Issue',
      cell: (issue) => (
        <span className="flex min-w-32 flex-col">
          <span className="font-medium wrap-anywhere">{issue.name || 'Unknown error'}</span>
          <span className="line-clamp-1 text-xs text-muted wrap-anywhere">{issue.description}</span>
          {status === null && (
            <span className="mt-0.5">
              <IssueBadge status={issue.status} />
            </span>
          )}
        </span>
      ),
    },
    {
      id: 'volume',
      header: 'Volume',
      belowOnPhone: true,
      cell: (issue) => <Sparkline title={`${issue.name}, volume`} data={issue.aggregations.volume_buckets.map(({ value }) => value)} />,
    },
    { id: 'occurrences', header: 'Exceptions', align: 'right', cell: ({ aggregations }) => formatCompact(aggregations.occurrences) },
    { id: 'users', header: 'Users', align: 'right', cell: ({ aggregations }) => formatCompact(aggregations.users) },
    { id: 'last_seen', header: 'Last seen', belowOnPhone: true, cell: (issue) => <TimeAgo value={issue.last_seen} /> },
  ]
  return (
    <WidgetFrame
      {...props}
      more={
        <Link to="/project/$teamId/error_tracking" params={{ teamId }} className={MORE}>
          All issues
        </Link>
      }
      load={async (client, signal) => {
        const { value, unknown } = readIssues(settings)
        checkKnown(unknown)
        const filter_test_accounts = await leavesOutTests(client, teamId, value.withoutTests)
        return listIssues(teamId, { ...value.query, filter_test_accounts }, value.limit, 0, signal)
      }}
    >
      {({ results }) => (
        <DataTable
          label={name}
          columns={columns}
          rows={results}
          rowKey={({ id }) => id}
          rowLink={({ id }) => linkOptions({ to: '/project/$teamId/error_tracking/$issueId', params: { teamId, issueId: id } })}
          empty={<EmptyState title="No issues">None fits the settings of this widget.</EmptyState>}
        />
      )}
    </WidgetFrame>
  )
}

const EVENT_COLUMNS = ['person_display_name -- Person', 'coalesce(properties.$current_url, properties.$screen_name) -- URL or screen']

export function EventsWidget(props: WidgetProps) {
  const { teamId, settings, name } = props
  const { team } = useCurrentProject()
  const columns: Column<EventRow>[] = [
    { id: 'event', header: 'Event', cell: ({ event }) => <span className="font-medium wrap-anywhere">{event}</span> },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: ({ values }) => <span className="wrap-anywhere">{toText(values[0])}</span> },
    { id: 'url', header: 'URL or screen', belowOnPhone: true, cell: ({ values }) => <span className="wrap-anywhere text-muted">{toText(values[1])}</span> },
    { id: 'time', header: `Time (${team.timezone})`, cell: ({ timestamp }) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(timestamp, team.timezone)}</span> },
  ]
  return (
    <WidgetFrame
      {...props}
      more={
        <Link to="/project/$teamId/activity/explore" params={{ teamId }} className={MORE}>
          All events
        </Link>
      }
      load={async (client, signal) => {
        const { value, unknown } = readEvents(settings)
        checkKnown(unknown)
        const withoutTests = await leavesOutTests(client, teamId, value.withoutTests)
        return fetchNewest(teamId, { ...value.filters, withoutTests }, EVENT_COLUMNS, value.limit, signal)
      }}
    >
      {({ results }) => (
        <DataTable
          label={name}
          columns={columns}
          rows={results}
          rowKey={({ uuid }) => uuid}
          rowLink={(row) => linkOptions({ to: '/project/$teamId/activity/explore', params: { teamId }, search: { open: toKey(row) } })}
          empty={<EmptyState title="No events">None fits the settings of this widget.</EmptyState>}
        />
      )}
    </WidgetFrame>
  )
}

export function ExperimentsWidget(props: WidgetProps) {
  const { teamId, settings, name } = props
  const { team } = useCurrentProject()
  const columns: Column<Experiment>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: ({ name: title, feature_flag_key: key }) => (
        <span className="flex min-w-0 flex-col">
          <span className="font-medium wrap-anywhere">{title}</span>
          <span className="font-mono text-xs wrap-anywhere text-muted">{key}</span>
        </span>
      ),
    },
    {
      id: 'status',
      header: 'Status',
      cell: (row) => (
        <span className="inline-flex flex-wrap items-center gap-2">
          <StatusBadge experiment={row} />
          {row.conclusion && <span className="text-muted">{conclusionLabel(row.conclusion)}</span>}
        </span>
      ),
    },
    { id: 'start', header: 'Started', belowOnPhone: true, cell: ({ start_date: start }) => (start === null ? '–' : formatDate(start, team.timezone)) },
  ]
  return (
    <WidgetFrame
      {...props}
      more={
        <Link to="/project/$teamId/experiments" params={{ teamId }} className={MORE}>
          All experiments
        </Link>
      }
      load={async (client) => {
        const { value, unknown } = readExperiments(settings)
        checkKnown(unknown)
        return client.fetchQuery({ ...experimentsQuery(teamId, value), retry: false })
      }}
    >
      {({ results }) => (
        <DataTable
          label={name}
          columns={columns}
          rows={results}
          rowKey={({ id }) => id}
          rowLink={({ id }) => linkOptions({ to: '/project/$teamId/experiments/$experimentId', params: { teamId, experimentId: String(id) } })}
          empty={<EmptyState title="No experiments">None fits the settings of this widget.</EmptyState>}
        />
      )}
    </WidgetFrame>
  )
}

export function LogsWidget(props: WidgetProps) {
  const { teamId, settings, name } = props
  const { wrap, isLocal } = readLogs(settings).value
  const zone = isLocal ? Intl.DateTimeFormat().resolvedOptions().timeZone : 'UTC'
  const columns: Column<Log>[] = [
    { id: 'time', header: `Time (${zone})`, cell: (log) => <span className="font-mono text-xs whitespace-nowrap">{formatLogTime(log.timestamp, zone)}</span> },
    { id: 'level', header: 'Level', belowOnPhone: true, cell: (log) => (log.severity_text ? <LevelBadge level={log.severity_text} /> : <Badge>–</Badge>) },
    {
      id: 'body',
      header: 'Message',
      belowOnPhone: true,
      cell: (log) => (
        <span title={log.body} className={cx('font-mono text-xs', wrap ? 'whitespace-pre-wrap wrap-anywhere' : 'block max-w-xl truncate')}>
          {log.body || log.event_name}
        </span>
      ),
    },
  ]
  return (
    <WidgetFrame
      {...props}
      more={
        <Link to="/project/$teamId/logs" params={{ teamId }} className={MORE}>
          All logs
        </Link>
      }
      load={async (client, signal) => {
        const { value, unknown } = readLogs(settings)
        checkKnown(unknown)
        let { filter } = value
        if (value.savedView !== undefined) {
          const { results } = await client.fetchQuery({ ...viewsQuery(teamId), retry: false })
          const view = results.find(({ short_id }) => short_id === value.savedView)
          if (!view) throw new WidgetProblem('The saved view does not exist', 'It was deleted, or it never was in this project.')
          const saved = readSavedView(view.filters)
          checkKnown(saved.unknown, `The saved view “${view.name}”`)
          filter = { ...saved.value, ...(filter.orderBy && { orderBy: filter.orderBy }) }
        }
        return listLogs(teamId, filter, value.limit, signal)
      }}
    >
      {({ results }) => (
        <DataTable
          label={name}
          columns={columns}
          rows={results}
          rowKey={({ uuid }) => uuid}
          empty={<EmptyState title="No logs">None fits the settings of this widget.</EmptyState>}
        />
      )}
    </WidgetFrame>
  )
}
