import { useQuery } from '@tanstack/react-query'
import { Navigate, useNavigate, useParams, useRouterState, useSearch } from '@tanstack/react-router'
import { useEffect } from 'react'

import type { QueryNode } from '@/api/query'
import { ApiError } from '@/api/request'
import { useTeamId } from '@/app/session'
import { useRecent } from '@/app/star'
import { LinkButton } from '@/components/button'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { ManageAlerts } from '@/features/alerts/manage-alerts'
import { ManageSubscriptions } from '@/features/alerts/manage-subscriptions'
import { SharingDialog } from '@/features/dashboards/sharing-dialog'

import { insightQuery, markViewed } from './api'
import { InsightScene } from './insight-scene'
import { describeQuery, sourceOf } from './query'
import { useUsualEvent } from './usual-event'

const isSql = (query: QueryNode | null | undefined) => (query ? sourceOf(query).kind === 'HogQLQuery' : false)

/** The editor for an insight that does not exist yet. */
export function NewInsightPage() {
  const teamId = useTeamId()
  const { type, q, display, dashboard, name } = useSearch({ from: '/signed-in/project/$teamId/insights/new' })
  const event = useUsualEvent(teamId)
  if (type === 'SQL' || isSql(q)) {
    const text = q && sourceOf(q).query
    return <Navigate to="/project/$teamId/sql" params={{ teamId }} search={{ q: typeof text === 'string' ? text : undefined, dashboard, name }} replace />
  }
  // Only what starts from nothing needs to know it.
  if (event === undefined && q === undefined) return <LoadingState />
  return <InsightScene key={`${type ?? ''} ${display ?? ''}`} insight={null} isEditing start={{ type, display, event: event ?? null }} q={q} forDashboard={dashboard} name={name} />
}

/** A saved insight. `/edit` and the windows for alerts, subscriptions and sharing are addresses below it. */
export function InsightPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const { shortId } = useParams({ from: '/signed-in/project/$teamId/insights/$shortId' })
  const { q, dashboard } = useSearch({ from: '/signed-in/project/$teamId/insights/$shortId' })
  const place = useRouterState({ select: ({ location }) => location.pathname.split('/').filter(Boolean).at(-1) })
  const { data, error, refetch } = useQuery(insightQuery(teamId, shortId))
  const id = data?.id
  useEffect(() => {
    // Only for the list of what someone looked at last, so nobody needs to know when it fails.
    if (id !== undefined) markViewed(teamId, id).catch(() => undefined)
  }, [teamId, id])
  const title = data ? data.name || describeQuery(data.query) : ''
  useRecent('insight', shortId, title)
  if (error && !data) {
    if (error instanceof ApiError && error.status === 404) {
      return (
        <EmptyState
          isPage
          title="This insight does not exist"
          action={
            <LinkButton to="/project/$teamId/insights" params={{ teamId }}>
              All insights
            </LinkButton>
          }
        >
          It may have been deleted, or it belongs to another project.
        </EmptyState>
      )
    }
    return <ErrorState isPage error={error} onRetry={() => void refetch()} />
  }
  if (!data) return <LoadingState />
  if (place === 'edit' && isSql(data.query)) {
    return <Navigate to="/project/$teamId/sql" params={{ teamId }} search={{ insight: shortId, dashboard: dashboard?.id }} replace />
  }
  const close = () => void navigate({ to: '/project/$teamId/insights/$shortId', params: { teamId, shortId }, search: true, ignoreBlocker: true })
  return (
    <>
      <InsightScene key={shortId} insight={data} isEditing={place === 'edit'} q={q} dashboard={dashboard} />
      {place === 'alerts' && <ManageAlerts insightId={data.id} onClose={close} />}
      {place === 'subscriptions' && <ManageSubscriptions kind="insight" id={data.id} name={title} onClose={close} />}
      <SharingDialog open={place === 'sharing'} onClose={close} of={{ kind: 'insights', id: data.short_id }} name={title} />
    </>
  )
}
