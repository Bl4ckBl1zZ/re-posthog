import { linkOptions } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { formatDuration } from '@/charts'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { formatDateTime, formatNumber } from '@/lib/format'

import { NOT_SET } from './breakdowns'
import { WebFilterBar } from './filter-bar'
import { type SessionRow, useSessions } from './sessions'
import { useWebState } from './use-search'

/** Without the parts that are the same for all. */
const shorten = (url: string | null) => url?.replace(/^https?:\/\//, '') ?? NOT_SET

export function SessionsPage() {
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const { rows, error, refetch, more } = useSessions(team.id, search)
  const columns: Column<SessionRow>[] = [
    { id: 'start', header: 'Started', cell: ({ start }) => <span className="whitespace-nowrap">{formatDateTime(start, team.timezone)}</span> },
    { id: 'person', header: 'Person', belowOnPhone: true, cell: ({ person, distinctId }) => <PersonName person={{ id: person, distinctId }} /> },
    { id: 'entry', header: 'Entry page', belowOnPhone: true, cell: ({ entry }) => <span className="wrap-anywhere">{shorten(entry)}</span> },
    { id: 'exit', header: 'Exit page', belowOnPhone: true, cell: ({ exit }) => <span className="wrap-anywhere">{shorten(exit)}</span> },
    { id: 'channel', header: 'Channel', belowOnPhone: true, cell: ({ channel }) => channel ?? NOT_SET },
    { id: 'pages', header: 'Pages', belowOnPhone: true, align: 'right', cell: ({ pages }) => formatNumber(pages) },
    { id: 'duration', header: 'Duration', belowOnPhone: true, align: 'right', cell: ({ duration }) => formatDuration(duration) },
    { id: 'bounce', header: 'Bounced', belowOnPhone: true, cell: ({ isBounce }) => (isBounce ? 'Yes' : 'No') },
    { id: 'recording', header: 'Recording', hideHeader: true, align: 'right', cell: ({ id, start }) => <RecordingButton sessionId={id} at={start} /> },
  ]
  return (
    <>
      <WebFilterBar parts={['reload', 'filters', 'presets']} />
      <Panel title="Sessions" description="Visits that began in this time, the newest first. Open one to see what happened in it." flush>
        <DataTable
          label="Sessions"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          error={error}
          onRetry={refetch}
          more={more}
          empty={<EmptyState title="No sessions in this time" />}
          rowLink={({ id }) => linkOptions({ to: '/project/$teamId/activity/sessions/$sessionId', params: { teamId: team.id, sessionId: id } })}
        />
      </Panel>
    </>
  )
}
