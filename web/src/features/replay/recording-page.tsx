import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { SceneHeader } from '@/components/scene'
import { PersonName } from '@/features/persons/person-card'
import { formatDateTime } from '@/lib/format'

import { recordingQuery } from './api'
import { nameOf } from './recording-row'
import { RecordingView } from './recording-view'

const route = getRouteApi('/signed-in/project/$teamId/replay/$sessionId')

/** One recording on its own page, for links to it. */
export function RecordingPage() {
  const { team } = useCurrentProject()
  const { sessionId } = route.useParams()
  const { t, at } = route.useSearch()
  const navigate = route.useNavigate()
  // The player asks for the same, so this costs nothing.
  const { data } = useQuery(recordingQuery(team.id, sessionId))
  return (
    <>
      <SceneHeader
        name={data ? `Recording of ${nameOf(data)}` : 'Session replay'}
        back={
          <BackLink to="/project/$teamId/replay" memoryKey="replay">
            Session replay
          </BackLink>
        }
        {...(data && {
          suffix: (
            <span className="flex items-center gap-2 text-xs text-muted">
              <PersonName person={{ distinctId: data.distinct_id, ...(data.person_id !== null && { id: data.person_id }) }} />
              {formatDateTime(data.start_time, team.timezone)}
            </span>
          ),
        })}
      />
      <div className="h-[calc(100dvh-8.5rem)] min-h-128 overflow-hidden rounded-lg border border-line bg-surface">
        <RecordingView
          key={sessionId}
          recordingId={sessionId}
          t={t}
          at={at}
          onDeleted={() => void navigate({ to: '/project/$teamId/replay', params: { teamId: team.id } })}
        />
      </div>
    </>
  )
}
