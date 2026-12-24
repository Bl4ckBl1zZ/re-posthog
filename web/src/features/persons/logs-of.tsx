import { lazy, Suspense } from 'react'

import { LoadingState } from '@/components/states'

/** The viewer is large, and most visits of a person never open it. */
const EmbeddedLogs = lazy(() => import('@/features/logs/logs-viewer').then((module) => ({ default: module.EmbeddedLogs })))

/** The log lines of one person, which the server finds by all of their distinct IDs. */
export function LogsOf({ person }: { person: string }) {
  return (
    <div className="flex h-[calc(100dvh-16rem)] min-h-120 flex-col">
      <Suspense fallback={<LoadingState label="Loading logs…" />}>
        <EmbeddedLogs search={{ from: '-7d' }} scope={{ personId: person }} />
      </Suspense>
    </div>
  )
}
