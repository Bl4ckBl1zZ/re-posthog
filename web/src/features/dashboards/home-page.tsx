import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Bug, ChartLine, CirclePlay, Clock, Funnel, Heart, House, Lightbulb, type LucideIcon, Pin, Repeat } from 'lucide-react'
import { useState } from 'react'

import { recentQuery } from '@/app/api'
import { Palette } from '@/app/command-palette'
import { iconOf } from '@/app/kinds'
import { useCurrentProject, useMe } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Button } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { ErrorState, LoadingState, Skeleton } from '@/components/states'
import { type BreakdownColor, DashboardColors } from '@/features/insights/breakdown-colors'
import { WithTheme } from '@/features/insights/themes'
import { cx } from '@/lib/cx'

import { dashboardQuery, type Home, homeQuery, type InsightSummary, type Tile, tileSpec } from './api'
import { useHomeDashboard } from './dashboard-panel'
import { PickDashboardDialog } from './dialogs'
import { GroupedGrid } from './grouped-grid'
import { bandsOf, showsTabs } from './groups'
import { insightName } from './names'
import { InsightTile, useRefreshAll } from './insight-tile'
import { placeTiles } from './layout'
import { NewDashboardDialog } from './new-dashboard'
import { PlainTile } from './plain-tile'
import { RefreshControl, useAutoRefresh } from './refresh-control'

export function HomePage() {
  const { team } = useCurrentProject()
  const home = useQuery(homeQuery(team.id))
  return (
    <>
      <title>Home · Analytics</title>
      <h1 className="sr-only">Home</h1>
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

/** As many as fit beside the suggestions. */
const PINNED = 5
const RECENTS = 7
const FAVOURITES = 5

/** The greeting with the search, ways to begin, and what is used most. Below it a dashboard, if one is chosen. */
function Content({ teamId, home }: { teamId: number; home: Home }) {
  const me = useMe()
  const [creating, setCreating] = useState(false)
  const [picking, setPicking] = useState(false)
  const [isTyping, setTyping] = useState(false)
  const { set } = useHomeDashboard()
  const recent = useQuery(recentQuery(teamId))
  const [firstName = 'there'] = me.name.trim().split(/\s+/).filter(Boolean)
  const pinned = home.dashboards.filter((one) => one.pinned)
  const dashboards = (pinned.length > 0 ? pinned : home.dashboards).slice(0, PINNED)
  const toRow = (insight: InsightSummary): Row => ({ key: insight.short_id, icon: iconOf('insight'), name: insightName(insight), href: `/project/${teamId}/insights/${insight.short_id}` })
  const things = (recent.data ?? []).map(({ type, ref, name, href }): Row => ({ key: `${type} ${ref}`, icon: iconOf(type), name: name || 'Untitled', href: `/project/${teamId}/${href}` }))
  const recents = (things.length > 0 ? things : home.recent_insights.map(toRow)).slice(0, RECENTS)
  const isAlone = home.primary_dashboard === null
  return (
    <div className="flex flex-col gap-10">
      <div className={cx('mx-auto flex w-full max-w-240 flex-col items-center gap-6 pt-6', isAlone && 'md:min-h-[calc(100dvh-8rem)] md:justify-center md:pt-0')}>
        <p className="text-center text-2xl font-semibold tracking-tight wrap-anywhere">Hello {firstName}</p>
        <div className="w-full max-w-180 overflow-hidden rounded-lg border border-control bg-raised focus-within:border-accent">
          <Palette isQuiet placeholder="What are you looking for?" onType={(typed) => setTyping(typed.trim() !== '')} />
        </div>
        {!isTyping && (
          <div className="grid w-full gap-6 md:grid-cols-[2fr_1fr]">
            <section aria-label="Find out" className="min-w-0">
              <Label icon={Lightbulb}>Find out</Label>
              <ul className="flex flex-col gap-px">
                {SUGGESTIONS.map(({ title, text, icon: Icon, path }) => (
                  <li key={title}>
                    <AppLink href={`/project/${teamId}/${path}`} className="flex items-start gap-2.5 rounded-md px-2 py-1.5 hover:bg-sunken">
                      <Icon size={16} aria-hidden className="mt-0.5 shrink-0 text-accent" />
                      <span className="flex min-w-0 flex-col">
                        <span className="font-medium">{title}</span>
                        <span className="text-xs text-muted">{text}</span>
                      </span>
                    </AppLink>
                  </li>
                ))}
              </ul>
            </section>
            <div className="flex min-w-0 flex-col gap-3">
              <Rail
                title={pinned.length > 0 || dashboards.length === 0 ? 'Pinned dashboards' : 'Dashboards'}
                icon={Pin}
                empty="No pinned dashboards. Pin one in the panel of its page."
                rows={dashboards.map(({ id, name }) => ({ key: String(id), icon: iconOf('dashboard'), name: name || 'Untitled', href: `/project/${teamId}/dashboard/${id}` }))}
              />
              <Rail title="Recents" icon={Clock} rows={recents} />
              <Rail title="Favourites" icon={Heart} rows={home.favorite_insights.slice(0, FAVOURITES).map(toRow)} />
            </div>
          </div>
        )}
        {isAlone && !isTyping && (
          <div className="flex flex-wrap items-center justify-center gap-2 text-muted">
            <p>A dashboard can stand on this page. Only you see your choice.</p>
            {home.dashboards.length > 0 && (
              <Button size="sm" onClick={() => setPicking(true)}>
                Choose a dashboard
              </Button>
            )}
            <Button size="sm" onClick={() => setCreating(true)}>
              New dashboard
            </Button>
          </div>
        )}
      </div>
      {home.primary_dashboard !== null && <PrimaryDashboard key={home.primary_dashboard} teamId={teamId} id={home.primary_dashboard} onChange={() => setPicking(true)} />}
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

/** Questions that a new insight or a page answers. */
const SUGGESTIONS: { title: string; text: string; icon: LucideIcon; path: string }[] = [
  { title: 'How many people use your app?', text: 'Counts events and people over time', icon: ChartLine, path: 'insights/new?type=TRENDS' },
  { title: 'Where do people drop out?', text: 'Shows how many get from one step to the next', icon: Funnel, path: 'insights/new?type=FUNNELS' },
  { title: 'Do people come back?', text: 'Shows how many return in the days and weeks after', icon: Repeat, path: 'insights/new?type=RETENTION' },
  { title: 'What do people do on a page?', text: 'Plays recordings of their sessions', icon: CirclePlay, path: 'replay' },
  { title: 'Which errors do people run into?', text: 'Groups exceptions, with how many people each one hits', icon: Bug, path: 'error_tracking' },
]

interface Row {
  key: string
  icon: LucideIcon
  name: string
  href: string
}

function Label({ icon: Icon, children }: { icon: LucideIcon; children: string }) {
  return (
    <h2 className="mb-1 flex items-center gap-1 px-2 text-xs font-semibold text-muted">
      <Icon size={12} aria-hidden />
      {children}
    </h2>
  )
}

/** Links below a small title. One without links is not there, unless it says how to get some. */
function Rail({ title, icon, rows, empty }: { title: string; icon: LucideIcon; rows: Row[]; empty?: string }) {
  if (rows.length === 0 && empty === undefined) return null
  return (
    <section aria-label={title}>
      <Label icon={icon}>{title}</Label>
      {rows.length === 0 ? (
        <p className="rounded-md border border-dashed border-line px-3 py-2 text-xs text-muted">{empty}</p>
      ) : (
        <ul className="flex flex-col gap-px">
          {rows.map(({ key, icon: Icon, name, href }) => (
            <li key={key}>
              <AppLink href={href} title={name} className="flex h-7.5 items-center gap-2 rounded-md px-2 hover:bg-sunken">
                <Icon size={14} aria-hidden className="shrink-0 text-muted" />
                <span className="min-w-0 truncate">{name}</span>
              </AppLink>
            </li>
          ))}
        </ul>
      )}
    </section>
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
