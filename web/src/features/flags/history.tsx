import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Panel } from '@/components/page'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'

import { type Activity, type ActivityPage, flagKey, flagsPath } from './api'

const FIELDS: Record<string, string> = {
  key: 'the key',
  name: 'the description',
  filters: 'who gets what',
  active: 'on or off',
  archived: 'the archive',
  deleted: 'deletion',
  ensure_experience_continuity: 'keeping the result at sign-in',
  evaluation_runtime: 'where it is used',
  bucketing_identifier: 'how shares are chosen',
  evaluation_contexts: 'contexts',
  tags: 'tags',
  is_remote_configuration: 'the type',
  has_encrypted_payloads: 'secrecy of the payload',
}

function describe({ activity, detail }: Activity): string {
  if (activity !== 'updated') return { created: 'Created the flag', deleted: 'Deleted the flag', restored: 'Restored the flag' }[activity]
  const fields = (detail.changes ?? []).map(({ field }) => FIELDS[field] ?? field)
  return fields.length === 0 ? 'Saved it without changes' : `Changed ${fields.join(', ')}`
}

const LIMIT = 20

export function FlagHistory({ id }: { id: number }) {
  const teamId = useTeamId()
  const [page, setPage] = useState(1)
  const history = useQuery({
    queryKey: [...flagKey(teamId, id), 'history', page],
    queryFn: ({ signal }) =>
      request<ActivityPage>('GET', flagsPath(teamId, `${id}/activity/`), { query: { limit: LIMIT, page }, signal }),
  })
  return (
    <Panel flush title="History" description="Who changed what. The values themselves are not kept.">
      <DataTable
        label="History"
        rows={history.data?.results}
        rowKey={(entry) => entry.id}
        error={history.error}
        onRetry={() => void history.refetch()}
        columns={[
          { id: 'what', header: 'What', cell: describe },
          // Scheduled changes have nobody.
          { id: 'who', header: 'Who', belowOnPhone: true, cell: ({ user }) => (user ? user.first_name || user.email : 'By schedule') },
          { id: 'when', header: 'When', cell: (entry) => <TimeAgo value={entry.created_at} /> },
        ]}
      />
      {history.data && (page > 1 || history.data.next !== null) && (
        <div className="flex items-center gap-2 border-t border-line px-4 py-2 text-xs text-muted">
          <span className="flex-1">{formatNumber(history.data.total_count)} changes</span>
          <Button size="sm" disabled={page === 1} onClick={() => setPage(page - 1)}>
            Newer
          </Button>
          <Button size="sm" disabled={history.data.next === null} onClick={() => setPage(page + 1)}>
            Older
          </Button>
        </div>
      )}
    </Panel>
  )
}
