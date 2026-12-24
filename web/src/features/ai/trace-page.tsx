import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Waypoints } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { SceneHeader } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'

import { traceQuery } from './api'
import { TraceView } from './trace-view'

const route = getRouteApi('/signed-in/project/$teamId/ai/traces/$traceId')

export function TracePage() {
  const { team } = useCurrentProject()
  const { traceId } = route.useParams()
  const { event, show = 'spans' } = route.useSearch()
  const navigate = route.useNavigate()
  const trace = useQuery(traceQuery(team.id, traceId))
  const { data } = trace
  const change = (next: { event?: string; show?: typeof show | undefined }) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  return (
    <>
      <SceneHeader
        name={data?.trace.name || traceId}
        icon={<Waypoints size={18} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/ai" memoryKey="ai">
            AI observability
          </BackLink>
        }
      />
      {trace.error && <ErrorState error={trace.error} onRetry={() => void trace.refetch()} />}
      {trace.isPending && <LoadingState />}
      {data && (
        <TraceView
          teamId={team.id}
          timezone={team.timezone}
          detail={data}
          event={event}
          onEvent={(uuid) => change({ event: uuid })}
          show={show}
          onShow={(next) => change({ show: next === 'spans' ? undefined : next })}
        />
      )}
    </>
  )
}
