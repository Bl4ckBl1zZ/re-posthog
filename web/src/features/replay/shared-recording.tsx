import { useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'

import { ApiError } from '@/api/request'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatDateTime } from '@/lib/format'
import { searchNumber } from '@/lib/search'

import { type Block, getSharedSnapshots, sharedBlocksQuery, type SharedRecording as Recording, sharedRecordingQuery } from './api'
import { errorMarkers } from './player/logs'
import { Notices } from './player/notices'
import { Player } from './player/player'
import { SharedSide } from './player/side'
import { usePlayer } from './use-player'

interface Props {
  token: string
  /** From the password of the link. */
  pass: string | null
  timezone: string
  settings: Record<string, unknown>
}

/** What a link to a recording shows to people without an account. */
export function SharedRecording(props: Props) {
  const recording = useQuery(sharedRecordingQuery(props.token, props.pass))
  const blocks = useQuery(sharedBlocksQuery(props.token, props.pass))
  const error = recording.error ?? blocks.error
  if (recording.data && blocks.data) return <Loaded {...props} recording={recording.data} blocks={blocks.data} />
  if (error instanceof ApiError && error.status === 404) {
    return (
      <EmptyState isPage title="This recording is gone">
        It was deleted or has expired.
      </EmptyState>
    )
  }
  if (error) return <ErrorState isPage error={error} onRetry={() => void Promise.all([recording.refetch(), blocks.refetch()])} />
  return <LoadingState label="Loading recording…" />
}

function Loaded({ token, pass, timezone, settings, recording, blocks }: Props & { recording: Recording; blocks: Block[] }) {
  const seconds = searchNumber(new URLSearchParams(window.location.search).get('t')) ?? 0
  const from = Date.parse(recording.start_time) + seconds * 1000
  const { controller, state, screen, start, end } = usePlayer(
    (range, signal) => getSharedSnapshots(token, pass, range, signal),
    recording,
    blocks,
    from,
  )
  const hasSide = settings.showInspector === true
  const markers = useMemo(() => errorMarkers(state.items), [state.items])
  return (
    <>
      <title>{settings.whitelabel === true ? 'Shared recording' : 'Shared recording · Analytics'}</title>
      <header className={settings.noHeader === true ? 'sr-only' : 'pb-4'}>
        <h1 className="text-xl font-semibold">Session recording</h1>
        <p className="text-muted">{formatDateTime(recording.start_time, timezone)}</p>
      </header>
      <Notices state={state} blocks={blocks} />
      <div className={cx('grid items-start gap-4', hasSide && 'xl:grid-cols-[minmax(0,1fr)_24rem]')}>
        <Player controller={controller} state={state} screen={screen} start={start} end={end} markers={markers} />
        {hasSide && <SharedSide state={state} start={start} onSeek={(time) => controller.seek(time)} />}
      </div>
    </>
  )
}
