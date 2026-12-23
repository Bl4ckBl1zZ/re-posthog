import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useQueryClient } from '@tanstack/react-query'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'

import { dashboardQuery, type Home, homeQuery, type InsightSummary, setHomeDashboard, type Tile, tileSpec } from './api'
import { NewDashboardDialog } from './dialogs'
import { GroupedGrid } from './grouped-grid'
import { bandsOf, showsTabs } from './groups'
import { insightName, kindOf } from './names'
import { InsightTile } from './insight-tile'
import { placeTiles } from './layout'
import { PlainTile } from './plain-tile'

export function HomePage() {
  const { team, project } = useCurrentProject()
  const home = useQuery(homeQuery(team.id))
  return (
    <>
      <PageHeader title="Home" description={project.name} />
      {home.data ? (
        <Content teamId={team.id} home={home.data} />
      ) : home.error ? (
        <ErrorState error={home.error} onRetry={() => void home.refetch()} />
      ) : (
        <LoadingState />
      )}
    </>
  )
}

function Content({ teamId, home }: { teamId: number; home: Home }) {
  const [creating, setCreating] = useState(false)
  return (
    <div className="flex flex-col gap-6">
      <div className="grid gap-4 lg:grid-cols-3">
        <Panel title="Dashboards" flush>
          <List empty="No dashboards yet.">
            {home.dashboards.map(({ id, name, pinned }) => (
              <li key={id}>
                <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: id }} className={ROW}>
                  <span className="min-w-0 flex-1 truncate">{name || 'Untitled'}</span>
                  {pinned && <Badge>Pinned</Badge>}
                </Link>
              </li>
            ))}
          </List>
        </Panel>
        <Panel title="Used last" flush>
          <Insights teamId={teamId} insights={home.recent_insights} empty="Insights you open appear here." />
        </Panel>
        <Panel title="Favourites" flush>
          <Insights teamId={teamId} insights={home.favorite_insights} empty="Mark an insight as a favourite to find it here." />
        </Panel>
      </div>
      {home.primary_dashboard === null ? (
        <Panel title="Your numbers on this page">
          <div className="flex flex-wrap items-center gap-3">
            <p className="flex-1 basis-72 text-muted">
              Open a dashboard and choose “Show on the home page” in its menu. Everybody in the project sees it here.
            </p>
            <Button onClick={() => setCreating(true)}>New dashboard</Button>
          </div>
        </Panel>
      ) : (
        <PrimaryDashboard teamId={teamId} id={home.primary_dashboard} />
      )}
      <NewDashboardDialog open={creating} onClose={() => setCreating(false)} />
    </div>
  )
}

const ROW = 'flex min-h-9 items-center gap-2 px-4 py-1.5 hover:bg-sunken'

function List({ children, empty }: { children: ReactNode[]; empty: string }) {
  if (children.length === 0) return <p className="px-4 py-3 text-muted">{empty}</p>
  return <ul className="py-1">{children}</ul>
}

function Insights({ teamId, insights, empty }: { teamId: number; insights: InsightSummary[]; empty: string }) {
  return (
    <List empty={empty}>
      {insights.map((insight) => (
        <li key={insight.id}>
          <Link to="/project/$teamId/insights/$shortId" params={{ teamId, shortId: insight.short_id }} className={ROW}>
            <span className="min-w-0 flex-1 truncate">{insightName(insight)}</span>
            <Badge>{kindOf(insight.query)}</Badge>
          </Link>
        </li>
      ))}
    </List>
  )
}

function PrimaryDashboard({ teamId, id }: { teamId: number; id: number }) {
  const client = useQueryClient()
  const dashboard = useQuery(dashboardQuery(teamId, id))
  const remove = useMutation({
    mutationFn: () => setHomeDashboard(teamId, null),
    onSuccess: (home) => client.setQueryData(homeQuery(teamId).queryKey, home),
    onError: (error) => toast.error('This could not be saved', error.message),
  })
  if (dashboard.error) return <ErrorState error={dashboard.error} onRetry={() => void dashboard.refetch()} />
  if (!dashboard.data) return <Skeleton className="h-80 w-full" />
  const { name, tiles, filters, variables, customization } = dashboard.data
  const byId = new Map(tiles.map((tile) => [tile.id, tile]))
  const draw = (tile: Tile | undefined) => {
    if (!tile) return null
    const spec = tileSpec(tile, filters, variables)
    return tile.insight && spec ? (
      <InsightTile tile={{ ...tile, insight: tile.insight }} spec={spec} dashboardId={id} isStoredFor />
    ) : (
      <PlainTile tile={tile} teamId={teamId} />
    )
  }
  return (
    <section aria-label={name}>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <h2 className="min-w-0 flex-1 text-lg font-semibold wrap-anywhere">{name || 'Untitled'}</h2>
        <Button size="sm" variant="ghost" loading={remove.isPending} onClick={() => remove.mutate()}>
          Remove from this page
        </Button>
        <LinkButton size="sm" to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: id }}>
          Open dashboard
        </LinkButton>
      </div>
      <GroupedGrid bands={bandsOf(placeTiles(tiles), tiles, showsTabs(customization))} customization={customization}>
        {(tile) => draw(byId.get(tile))}
      </GroupedGrid>
    </section>
  )
}
