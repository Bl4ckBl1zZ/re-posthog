import { Dialog as Base } from '@base-ui/react/dialog'
import { useQuery } from '@tanstack/react-query'
import { CirclePlay, X } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ErrorBoundary } from '@/components/error-boundary'
import { LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'

import { listRecordings } from './api'
import { recordingExistsQuery } from './exists'

/** The player is large, and most pages with a button never open it. */
const RecordingView = lazy(() => import('./recording-view').then((module) => ({ default: module.RecordingView })))

interface RecordingPlayerProps {
  recordingId: string
  /** A time, such as that of an error. It starts a second before, so that the cause can be seen. */
  at?: string
  /** Someone wants the next one, or this one has ended. */
  onNext?: () => void
  /** Without the facts and comments below, and without the tools for developers. */
  compact?: boolean
  onDeleted?: () => void
}

/** Plays one recording in the place that it is put in, which must have a height. */
export function RecordingPlayer(props: RecordingPlayerProps) {
  return (
    <ErrorBoundary>
      <Suspense fallback={<LoadingState label="Loading player…" />}>
        <RecordingView {...props} key={props.recordingId} />
      </Suspense>
    </ErrorBoundary>
  )
}

export interface PlayedRecording {
  sessionId: string
  at?: string | undefined
}

interface RecordingDialogProps {
  /** Null while it is closed. */
  recording: PlayedRecording | null
  onClose: () => void
  /** At the left of the bar, such as "Recording 2 of 5". */
  title?: ReactNode
  onNext?: (() => void) | undefined
}

/** Plays over the page, which stays as it is. */
export function RecordingDialog({ recording, onClose, title, onNext }: RecordingDialogProps) {
  return (
    <Base.Root open={recording !== null} onOpenChange={(open) => !open && onClose()}>
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 z-40 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Base.Popup
          data-dialog
          className="fixed top-1/2 left-1/2 z-40 flex h-[min(56rem,calc(100dvh-2rem))] w-[min(100rem,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none"
        >
          <div className="flex items-center gap-2 border-b border-line py-1 pr-1 pl-3">
            <Base.Title className="min-w-0 flex-1 truncate font-medium">{title ?? 'Recording'}</Base.Title>
            <Base.Close render={<IconButton label="Close" size="sm" icon={<X size={16} aria-hidden />} />} />
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            {recording && (
              <RecordingPlayer
                recordingId={recording.sessionId}
                {...(recording.at !== undefined && { at: recording.at })}
                {...(onNext && { onNext })}
                onDeleted={onClose}
              />
            )}
          </div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}

interface RecordingButtonProps {
  sessionId: string | undefined
  at?: string
  label?: string
}

const NO_SESSION = 'There is no session ID with this event. Server SDKs only have one if you send it along.'
const NO_RECORDING = 'This session was not recorded, or its recording has expired or was deleted.'

/** Opens the recording of a session over the page. It is off, and says why, if there is none. */
export function RecordingButton({ sessionId, at, label = 'View recording' }: RecordingButtonProps) {
  const teamId = useTeamId()
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  const hasSession = sessionId !== undefined && sessionId !== ''
  const exists = useQuery(recordingExistsQuery(teamId, sessionId))
  const reason = !hasSession ? NO_SESSION : exists.data === false ? NO_RECORDING : null
  const button = (
    <Button
      size="sm"
      icon={<CirclePlay size={14} aria-hidden />}
      disabled={reason !== null}
      onClick={() => hasSession && setPlaying({ sessionId, at })}
    >
      {label}
    </Button>
  )
  return (
    <>
      {reason === null ? (
        button
      ) : (
        // A button that is off gets no hover and no focus of its own.
        <Tooltip content={reason}>
          <span tabIndex={0} className="inline-flex rounded-md">
            {button}
            <span className="sr-only">{reason}</span>
          </span>
        </Tooltip>
      )}
      <RecordingDialog recording={playing} onClose={() => setPlaying(null)} />
    </>
  )
}

interface PersonRecordingButtonProps {
  person: { id?: string; distinctId?: string }
  /** The time that the number in the insight counts, as times or in the form of the date picker. */
  from?: string | undefined
  to?: string | undefined
  /** What was counted. */
  event?: string | undefined
  label?: string
}

/**
 * For the people behind a number of an insight: finds the recording in which the person did it, once
 * someone asks for it.
 */
export function PersonRecordingButton({ person, from = 'all', to, event, label = 'View recording' }: PersonRecordingButtonProps) {
  const { team } = useCurrentProject()
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  const find = useMutation({
    mutationFn: () => {
      const who = person.id === undefined ? { distinct_id: person.distinctId } : { person: person.id }
      const filters = { ...who, from, to, ...(event !== undefined && { events: [event] }), min: 0 }
      return listRecordings(team.id, { filters, limit: 1 }, team.timezone, null, new AbortController().signal)
    },
    onSuccess: ({ results: [found] }) => {
      if (found) setPlaying({ sessionId: found.id })
      else toast.error('No recording fits', 'The person was not recorded at that time, or the recording has expired.')
    },
    onError: (error) => toast.error('Could not look for the recording', error.message),
  })
  return (
    <>
      <Button size="sm" icon={<CirclePlay size={14} aria-hidden />} loading={find.isPending} onClick={() => find.mutate()}>
        {label}
      </Button>
      <RecordingDialog recording={playing} onClose={() => setPlaying(null)} />
    </>
  )
}
