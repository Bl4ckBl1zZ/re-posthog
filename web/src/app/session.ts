import { useSuspenseQuery } from '@tanstack/react-query'
import { useParams, useRouteContext } from '@tanstack/react-router'

import { LEVELS, type Me, meQuery, type Organization, type ProjectSummary, type TeamSummary } from '@/features/auth/api'

/** The person who is signed in. Only for pages behind the sign-in. */
export const useMe = (): Me => useSuspenseQuery(meQuery).data

/** The environment id in the page address. Every request for project data needs it. */
export function useTeamId(): number {
  const { teamId } = useParams({ strict: false })
  if (teamId === undefined) throw new Error('useTeamId is only for pages below /project/$teamId')
  return teamId
}

export interface CurrentProject {
  organization: Organization
  project: ProjectSummary
  team: TeamSummary
  /** May change settings of the organisation and all its projects. */
  isAdmin: boolean
  /** May change this project and its environments. */
  isProjectAdmin: boolean
  isOwner: boolean
  canCreateProjects: boolean
  /** Those who are no administrators invite members only, and see only their own invites. */
  canInvite: boolean
}

/** Organisation, project and environment of the page, with what this person may do. */
export function useCurrentProject(): CurrentProject {
  const teamId = useTeamId()
  const me = useMe()
  // With its type written down, as it depends on the types of all pages.
  const loaded: Organization | null | undefined = useRouteContext({ strict: false }).organization
  const has = (item: Organization | null | undefined) => item?.teams.some(({ id }) => id === teamId)
  // While someone goes to another organisation, this page still shows the old one.
  const organization = has(me.organization) ? me.organization : loaded
  const team = organization?.teams.find(({ id }) => id === teamId)
  const project = organization?.projects.find(({ id }) => id === team?.project_id)
  // The route has loaded this project before any page below it renders.
  if (!organization || !team || !project) throw new Error('This project is not available.')
  const level = organization.membership_level
  return {
    organization,
    project,
    team,
    isAdmin: level >= LEVELS.admin,
    isProjectAdmin: project.effective_membership_level >= LEVELS.admin,
    isOwner: level >= LEVELS.owner,
    canCreateProjects: level >= LEVELS.admin || organization.members_can_create_projects,
    canInvite: level >= LEVELS.admin || organization.members_can_invite,
  }
}
