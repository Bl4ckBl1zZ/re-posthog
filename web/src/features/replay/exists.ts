import { queryOptions } from '@tanstack/react-query'

import { recordingsExist } from './api'

const MOST = 100
/** Long enough for all rows of a table to ask, too short to be seen. */
const WAIT = 20

interface Batch {
  teamId: number
  ids: Set<string>
  answer: Promise<Record<string, boolean>>
}
let open: Batch | null = null

/** A table has a button in each row. They ask together. */
function ask(teamId: number, sessionId: string): Promise<boolean> {
  if (open?.teamId !== teamId || open.ids.size >= MOST) {
    const ids = new Set<string>()
    const answer = new Promise((resolve) => setTimeout(resolve, WAIT)).then(() => {
      if (open?.ids === ids) open = null
      return recordingsExist(teamId, [...ids])
    })
    open = { teamId, ids, answer }
  }
  open.ids.add(sessionId)
  return open.answer.then((found) => found[sessionId] === true)
}

/** Whether there is a recording of a session. */
export const recordingExistsQuery = (teamId: number, sessionId: string | undefined) =>
  queryOptions({
    queryKey: ['recording-exists', teamId, sessionId],
    queryFn: () => ask(teamId, sessionId ?? ''),
    enabled: sessionId !== undefined && sessionId !== '',
    // Recordings of sessions that are going on arrive a little after their events.
    staleTime: 60_000,
    retry: false,
  })
