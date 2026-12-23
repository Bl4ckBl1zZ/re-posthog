import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Navigate } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'

import { personOfIdQuery } from './api'

const route = getRouteApi('/signed-in/project/$teamId/person/$distinctId')

export function PersonOfIdPage() {
  const teamId = useTeamId()
  const { distinctId } = route.useParams()
  const person = useQuery(personOfIdQuery(teamId, distinctId))
  if (person.data) {
    return <Navigate to="/project/$teamId/persons/$personId" params={{ teamId, personId: person.data.uuid }} replace />
  }
  if (person.error) return <ErrorState isPage error={person.error} onRetry={() => void person.refetch()} />
  if (person.data === undefined) return <LoadingState />
  return (
    <EmptyState
      isPage
      title="There is no person with this ID"
      action={
        <LinkButton to="/project/$teamId/persons" params={{ teamId }}>
          All persons
        </LinkButton>
      }
    >
      <span className="font-mono text-xs wrap-anywhere">{distinctId}</span> may have only sent events without a person, or the
      person was deleted.
    </EmptyState>
  )
}
