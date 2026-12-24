import { useEffect } from 'react'

import { useTeamId } from '@/app/session'
import { writeStored } from '@/lib/stored'

/**
 * Notes all that a list shows, for the `BackLink` with this key on the pages of its rows. `useListMemory` also brings its
 * part back when the list is opened anew, where a search or a time of last week would only hide things.
 */
export function useWayBack(key: string, search: object): void {
  const teamId = useTeamId()
  const text = JSON.stringify(search)
  useEffect(() => writeStored(`list:${teamId}:${key}`, JSON.parse(text) as object), [teamId, key, text])
}
