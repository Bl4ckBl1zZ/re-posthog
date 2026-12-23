import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Link2 } from 'lucide-react'
import { useMemo } from 'react'

import { ApiError } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { PageHeader } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { formatDateTime, plural } from '@/lib/format'

import { type Block, blocksQuery, type Recording, recordingQuery, sessionEventsQuery } from './api'
import { formatClock } from './format'
import { consoleLines } from './player/logs'
import { Player } from './player/player'
import { Side } from './player/side'
import { AddToPlaylist, DeleteRecording } from './recording-actions'
import { usePlayer } from './use-player'

const route = getRouteApi('/signed-in/project/$teamId/replay/$sessionId')

function Back() {
  const { team } = useCurrentProject()
  return (
    <Link to="/project/$teamId/replay" params={{ teamId: team.id }} className="hover:text-text hover:underline">
      Session replay
    </Link>
  )
}

export function RecordingPage() {
  const { team } = useCurrentProject()
  const { sessionId } = route.useParams()
  const recording = useQuery(recordingQuery(team.id, sessionId))
  const blocks = useQuery(blocksQuery(team.id, sessionId))
  const error = recording.error ?? blocks.error
  if (error instanceof ApiError && error.status === 404) {
    return (
      <>
        <title>Session replay · Analytics</title>
        <EmptyState
          isPage
          title="This recording does not exist"
          action={
            <LinkButton to="/project/$teamId/replay" params={{ teamId: team.id }}>
              All recordings
            </LinkButton>
          }
        >
          It was deleted, has expired, or the session was not recorded.
        </EmptyState>
      </>
    )
  }
  if (error && !(recording.data && blocks.data)) {
    const retry = () => void Promise.all([recording.refetch(), blocks.refetch()])
    return <ErrorState isPage error={error} onRetry={retry} />
  }
  if (!recording.data || !blocks.data) return <LoadingState label="Loading recording…" />
  return <Loaded key={sessionId} recording={recording.data} blocks={blocks.data} />
}

function Loaded({ recording, blocks }: { recording: Recording; blocks: Block[] }) {
  const { team } = useCurrentProject()
  const { t, at } = route.useSearch()
  const navigate = route.useNavigate()
  const absolute = at === undefined ? NaN : Date.parse(at)
  const from = Number.isNaN(absolute) ? Date.parse(recording.start_time) + (t ?? 0) * 1000 : absolute
  const { controller, state, screen, start, end } = usePlayer(team.id, recording, blocks, from)
  const events = useQuery(sessionEventsQuery(team.id, recording))
  const markers = useMemo(
    () => [
      ...(events.data ?? []).map(({ time, event }) => ({ time, isError: event === '$exception' })),
      ...consoleLines(state.items)
        .filter(({ level }) => level === 'error')
        .map(({ time }) => ({ time, isError: true })),
    ],
    [events.data, state.items],
  )
  const share = async () => {
    const seconds = Math.floor((state.time - Date.parse(recording.start_time)) / 1000)
    const url = new URL(window.location.pathname, window.location.origin)
    if (seconds > 0) url.searchParams.set('t', String(seconds))
    await copyText(url.href).then(
      () => toast.success('Link copied', seconds > 0 ? `It starts at ${formatClock((state.time - start) / 1000)}.` : undefined),
      (reason: Error) => toast.error('Could not copy the link', reason.message),
    )
  }
  const missing = blocks.filter(({ is_missing }) => is_missing).length
  return (
    <>
      <PageHeader
        title={`Recording of ${recording.distinct_id}`}
        back={<Back />}
        description={`${formatDateTime(recording.start_time, team.timezone)} · ${plural(recording.click_count, 'click')} · ${plural(recording.console_error_count, 'console error')}`}
        actions={
          <>
            <Button icon={<Link2 size={14} aria-hidden />} onClick={() => void share()}>
              Copy link at this time
            </Button>
            <AddToPlaylist sessionId={recording.id} />
            <DeleteRecording
              sessionId={recording.id}
              onDeleted={() => void navigate({ to: '/project/$teamId/replay', params: { teamId: team.id } })}
            />
          </>
        }
      />
      <div className="mb-3 flex flex-col gap-2 empty:hidden">
        {recording.ongoing && <Banner>This session may still go on. Load the page again to see more of it.</Banner>}
        {missing > 0 && <Banner tone="warning">Some parts of this recording are lost and are left out.</Banner>}
        {state.damaged > 0 && (
          <Banner tone="warning">{plural(state.damaged, 'part')} of what was loaded could not be read and is left out.</Banner>
        )}
      </div>
      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1fr)_24rem]">
        <Player controller={controller} state={state} screen={screen} start={start} end={end} markers={markers} />
        <Side
          teamId={team.id}
          timezone={team.timezone}
          recording={recording}
          state={state}
          start={start}
          onSeek={(time) => controller.seek(time)}
        />
      </div>
    </>
  )
}
