import { Link, linkOptions } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { formatDuration } from '@/charts'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { formatDateTime, formatNumber } from '@/lib/format'

import { NOT_SET } from './breakdowns'
import { WebFilterBar } from './filter-bar'
import { type SessionRow, useSessions } from './sessions'
import { useWebState } from './use-search'

const DAY = 86_400_000
const dayAt = (time: string, shift: number) => new Date(Date.parse(time) + shift * DAY).toISOString().slice(0, 10)

/** Without the parts that are the same for all. */
const shorten = (url: string | null) => url?.replace(/^https?:\/\//, '') ?? NOT_SET

export function SessionsPage() {
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const { rows, error, refetch, more } = useSessions(team.id, search)
  const columns: Column<SessionRow>[] = [
    { id: 'start', header: 'Started', cell: ({ start }) => <span className="whitespace-nowrap">{formatDateTime(start, team.timezone)}</span> },
    {
      id: 'person',
      header: 'Person',
      cell: ({ person, personName }) => (
        <Link
          to="/project/$teamId/persons/$personId"
          params={{ teamId: team.id, personId: person }}
          className="text-accent wrap-anywhere hover:underline"
        >
          {personName ?? `Anonymous ${person.slice(0, 8)}`}
        </Link>
      ),
    },
    { id: 'entry', header: 'Entry page', belowOnPhone: true, cell: ({ entry }) => <span className="wrap-anywhere">{shorten(entry)}</span> },
    { id: 'exit', header: 'Exit page', belowOnPhone: true, cell: ({ exit }) => <span className="wrap-anywhere">{shorten(exit)}</span> },
    { id: 'channel', header: 'Channel', belowOnPhone: true, cell: ({ channel }) => channel ?? NOT_SET },
    { id: 'pages', header: 'Pages', align: 'right', cell: ({ pages }) => formatNumber(pages) },
    { id: 'duration', header: 'Duration', align: 'right', cell: ({ duration }) => formatDuration(duration) },
    { id: 'bounce', header: 'Bounced', belowOnPhone: true, cell: ({ isBounce }) => (isBounce ? 'Yes' : 'No') },
    { id: 'recording', header: 'Recording', hideHeader: true, align: 'right', cell: ({ id, start }) => <RecordingButton sessionId={id} at={start} /> },
  ]
  return (
    <>
      <WebFilterBar parts={['reload', 'filters', 'presets']} />
      <Panel title="Sessions" description="Visits that began in this time, the newest first. Open one to see its events." flush>
        <DataTable
          label="Sessions"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          error={error}
          onRetry={refetch}
          more={more}
          empty={<EmptyState title="No sessions in this time" />}
          rowLink={({ id, start, end }) =>
            linkOptions({
              to: '/project/$teamId/activity/explore',
              params: { teamId: team.id },
              search: {
                filters: [{ type: 'event', key: '$session_id', operator: 'exact', value: [id] }],
                // Wide enough for any time zone.
                date_from: dayAt(start, -1),
                date_to: dayAt(end, 1),
              },
            })
          }
        />
      </Panel>
    </>
  )
}
