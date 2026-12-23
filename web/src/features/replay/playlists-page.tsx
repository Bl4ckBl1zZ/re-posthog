import { useQuery } from '@tanstack/react-query'
import { Link, linkOptions, useNavigate } from '@tanstack/react-router'
import { ListVideo } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { PageHeader } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'

import { playlistsQuery } from './api'
import { NewPlaylist } from './recording-actions'
import { savedFilterOf } from './saved'

export function PlaylistsPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const playlists = useQuery(playlistsQuery(teamId))
  const [isNew, setIsNew] = useState(false)
  const create = (
    <Button variant="primary" onClick={() => setIsNew(true)}>
      New playlist
    </Button>
  )
  return (
    <>
      <PageHeader
        title="Playlists"
        description="Recordings to keep, and saved filters. What is in a playlist does not expire."
        back={
          <Link to="/project/$teamId/replay" params={{ teamId }} className="hover:text-text hover:underline">
            Session replay
          </Link>
        }
        actions={playlists.data?.length !== 0 && create}
      />
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Playlists"
          rows={playlists.data}
          rowKey={(row) => row.short_id}
          error={playlists.error}
          onRetry={() => void playlists.refetch()}
          defaultSort={{ column: 'created', descending: true }}
          rowLink={(row) =>
            linkOptions({
              to: '/project/$teamId/replay/playlists/$playlistId',
              params: { teamId, playlistId: row.short_id },
            })
          }
          columns={[
            { id: 'name', header: 'Name', sortValue: (row) => row.name, cell: (row) => <span className="font-medium">{row.name || 'Without name'}</span> },
            { id: 'filters', header: 'Kind', belowOnPhone: true, cell: (row) => (savedFilterOf(row) ? <Badge tone="info">Saved filters</Badge> : <Badge>Collection</Badge>) },
            { id: 'count', header: 'Recordings', align: 'right', sortValue: (row) => row.recording_count, cell: (row) => formatNumber(row.recording_count) },
            { id: 'created', header: 'Created', belowOnPhone: true, sortValue: (row) => row.created_at, cell: (row) => <TimeAgo value={row.created_at} /> },
          ]}
          empty={
            <EmptyState icon={<ListVideo size={20} aria-hidden />} title="No playlists yet" action={create}>
              Collect recordings that show the same thing, for your team or for later.
            </EmptyState>
          }
        />
      </div>
      <NewPlaylist
        open={isNew}
        onOpenChange={setIsNew}
        title="New playlist"
        onCreated={({ short_id }) =>
          void navigate({ to: '/project/$teamId/replay/playlists/$playlistId', params: { teamId, playlistId: short_id } })
        }
      />
    </>
  )
}
