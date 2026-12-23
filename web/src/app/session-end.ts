import { type QueryClient, useQueryClient } from '@tanstack/react-query'
import { useEffect, useSyncExternalStore } from 'react'

import { type Me, meQuery } from '@/features/auth/api'

let current: { promise: Promise<void>; resolve: () => void } | null = null
const listeners = new Set<() => void>()

function set(next: typeof current) {
  current = next
  listeners.forEach((listener) => listener())
}

/** Shows one dialog for all requests that wait for it. The promise ends after signing in. */
export function askToSignIn(): Promise<void> {
  if (current) return current.promise
  let resolve = () => {}
  const promise = new Promise<void>((done) => (resolve = done))
  set({ promise, resolve })
  return promise
}

export function sessionIsBack() {
  current?.resolve()
  set(null)
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

/** Goes on with the page, unless this is somebody else: what is open must not be saved in their name. */
export function goOnAs(client: QueryClient, me: Me) {
  if (me.uuid !== client.getQueryData(meQuery.queryKey)?.uuid) return window.location.assign('/')
  client.setQueryData(meQuery.queryKey, me)
  sessionIsBack()
}

/** True while someone has to sign in again. Also notices when that was done in another tab. */
export function useSessionEnded() {
  const ended = useSyncExternalStore(subscribe, () => current !== null)
  const client = useQueryClient()
  useEffect(() => {
    if (!ended) return
    const look = async () => {
      if (document.visibilityState !== 'visible') return
      // Not with `request`, which would wait for the dialog.
      const answer = await globalThis.fetch(new Request(new URL('/api/users/@me/', window.location.origin)))
      if (answer.ok && current) goOnAs(client, (await answer.json()) as Me)
    }
    const onReturn = () => void look().catch(() => undefined)
    window.addEventListener('focus', onReturn)
    document.addEventListener('visibilitychange', onReturn)
    return () => {
      window.removeEventListener('focus', onReturn)
      document.removeEventListener('visibilitychange', onReturn)
    }
  }, [ended, client])
  return ended
}
