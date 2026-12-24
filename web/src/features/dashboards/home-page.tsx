import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { House } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { ErrorState, LoadingState, Skeleton } from '@/components/states'
import { type BreakdownColor, DashboardColors } from '@/features/insights/breakdown-colors'
import { WithTheme } from '@/features/insights/themes'

import { dashboardQuery, type Home, homeQuery, type InsightSummary, type Tile, tileSpec } from './api'
import { useHomeDashboard } from './dashboard-panel'
import { PickDashboardDialog } from './dialogs'
import { GroupedGrid } from './grouped-grid'
import { bandsOf, showsTabs } from './groups'
import { insightName, kindOf } from './names'
import { InsightTile, useRefreshAll } from './insight-tile'
import { placeTiles } from './layout'
import { NewDashboardDialog } from './new-dashboard'
import { PlainTile } from './plain-tile'
import { RefreshControl, useAutoRefresh } from './refresh-control'

export function HomePage() {
  const { team, project } = useCurrentProject()
  const home = useQuery(homeQuery(team.id))
  return (
    <>
      <SceneHeader name="Home" description={project.name} canEdit={false} icon={<House size={18} aria-hidden />} />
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
  const [picking, setPicking] = useState(false)
  const { set } = useHomeDashboard()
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
              Choose a dashboard to see its charts here. Only you see your choice.
            </p>
            {home.dashboards.length > 0 && <Button onClick={() => setPicking(true)}>Choose a dashboard</Button>}
            <Button onClick={() => setCreating(true)}>New dashboard</Button>
          </div>
        </Panel>
      ) : (
        <PrimaryDashboard key={home.primary_dashboard} teamId={teamId} id={home.primary_dashboard} onChange={() => setPicking(true)} />
      )}
      <NewDashboardDialog open={creating} onClose={() => setCreating(false)} />
      {picking && (
        <PickDashboardDialog
          open
          onClose={() => setPicking(false)}
          without={home.primary_dashboard}
          title="Choose a dashboard for your homepage"
          action="Show here"
          pending={set.isPending}
          error={set.error}
          onPick={({ id }) => set.mutate({ id }, { onSuccess: () => setPicking(false) })}
        />
      )}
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

/** The dashboard of this page. It is only shown here: tiles are moved and filters are saved on its own page. */
function PrimaryDashboard({ teamId, id, onChange }: { teamId: number; id: number; onChange: () => void }) {
  const { home, set } = useHomeDashboard()
  const dashboard = useQuery(dashboardQuery(teamId, id))
  const { data } = dashboard
  const specs = data?.tiles.flatMap((tile) => tileSpec(tile, data.filters, data.variables) ?? []) ?? []
  const { minutes, choose } = useAutoRefresh(undefined, () => undefined)
  const refresh = useRefreshAll(teamId, specs, minutes === 0 ? undefined : minutes)
  if (dashboard.error) return <ErrorState error={dashboard.error} onRetry={() => void dashboard.refetch()} />
  if (!data) return <Skeleton className="h-80 w-full" />
  const { tiles, filters, variables, customization } = data
  const name = data.name || 'Untitled'
  const byId = new Map(tiles.map((tile) => [tile.id, tile]))
  const draw = (tile: Tile | undefined) => {
    if (!tile) return null
    const spec = tileSpec(tile, filters, variables)
    return tile.insight && spec ? <InsightTile tile={{ ...tile, insight: tile.insight }} spec={spec} dashboard={{ id, name }} isStoredFor /> : <PlainTile tile={tile} teamId={teamId} />
  }
  return (
    <section aria-label={name}>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <h2 className="min-w-0 flex-1 text-lg font-semibold wrap-anywhere">
          <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: id }} className="hover:underline">
            {name}
          </Link>
        </h2>
        <RefreshControl refresh={refresh} minutes={minutes} onMinutes={choose} />
        <Menu align="end" trigger={<Button icon={<House size={14} aria-hidden />}>Change dashboard</Button>}>
          <MenuItem onSelect={onChange}>Choose another one</MenuItem>
          {home?.own_dashboard != null && home.project_dashboard != null && home.own_dashboard !== home.project_dashboard && (
            <MenuItem onSelect={() => set.mutate({ id: home.project_dashboard ?? null })}>Show that of the project</MenuItem>
          )}
          <MenuItem onSelect={() => set.mutate({ id: null })}>Show none</MenuItem>
        </Menu>
      </div>
      <WithTheme id={data.data_color_theme_id} decides>
        <DashboardColors value={data.breakdown_colors ?? NO_COLORS}>
          <GroupedGrid bands={bandsOf(placeTiles(tiles), tiles, showsTabs(customization))} customization={customization}>
            {(tile) => draw(byId.get(tile))}
          </GroupedGrid>
        </DashboardColors>
      </WithTheme>
    </section>
  )
}

const NO_COLORS: BreakdownColor[] = []
