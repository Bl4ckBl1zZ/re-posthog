import { useQuery } from '@tanstack/react-query'
import { CirclePlay } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { recordingExistsQuery } from '@/features/replay/exists'

/** For the rows of a table: small, off if there is no recording, and all rows ask together. */
export function PlayButton({ sessionId, onPlay }: { sessionId: string | undefined; onPlay: (sessionId: string) => void }) {
  const exists = useQuery(recordingExistsQuery(useTeamId(), sessionId)).data
  const reason =
    sessionId === undefined
      ? 'There is no session ID with this event.'
      : exists === false
        ? 'This session was not recorded, or its recording has expired or was deleted.'
        : undefined
  return (
    <IconButton
      size="sm"
      label="View recording"
      icon={<CirclePlay size={14} aria-hidden />}
      disabledReason={reason}
      onClick={() => sessionId !== undefined && onPlay(sessionId)}
    />
  )
}
