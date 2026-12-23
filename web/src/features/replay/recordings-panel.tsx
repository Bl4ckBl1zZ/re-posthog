import { useQuery } from '@tanstack/react-query'

import { useCurrentProject } from '@/app/session'
import { LinkButton } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'

import { listRecordings } from './api'
import type { Filters } from './filters'
import { RecordingTable } from './recording-table'

/**
 * Recordings for the pages of other features, such as a person:
 *
 *     <RecordingsPanel filters={{ person: person.uuid }} />
 *
 * To open one session at the time of an error, link to `/project/$teamId/replay/$sessionId` with
 * `search={{ at: error.timestamp }}`.
 */
export function RecordingsPanel({ filters, title = 'Recordings' }: { filters: Filters; title?: string }) {
  const { team } = useCurrentProject()
  const wanted = { from: 'all', ...filters }
  const list = useQuery({
    queryKey: ['recordings', team.id, 'panel', wanted],
    queryFn: ({ signal }) => listRecordings(team.id, wanted, team.timezone, null, signal),
  })
  return (
    <Panel
      flush
      title={title}
      actions={
        <LinkButton size="sm" to="/project/$teamId/replay" params={{ teamId: team.id }} search={wanted}>
          Show all
        </LinkButton>
      }
    >
      <RecordingTable
        label={title}
        rows={list.data?.results.slice(0, 10)}
        error={list.error}
        onRetry={() => void list.refetch()}
        empty={<EmptyState title="No recordings" />}
      />
    </Panel>
  )
}
