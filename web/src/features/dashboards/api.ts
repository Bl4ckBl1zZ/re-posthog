import { queryOptions } from '@tanstack/react-query'

import type { QueryAnswer, QueryNode, QuerySpec } from '@/api/query'
import { type Page, projectPath, request, sendRequest } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'
import type { BreakdownColor } from '@/features/insights/breakdown-colors'
import type { ImportLoss } from '@/features/insights/loss'
import type { BreakdownFilter } from '@/components/series/breakdown'

export interface Person {
  id: number
  uuid: string
  first_name: string
  email: string
}

/** Filters of a dashboard, in PostHog's format. Others than these are kept as they are. */
export interface DashboardFilters {
  date_from?: string | null
  date_to?: string | null
  properties?: PropertyFilter[] | null
  breakdown_filter?: BreakdownFilter | null
  /** Only on a tile: it shows its insight as it is. */
  ignoreDashboardFilters?: boolean
  [key: string]: unknown
}

export interface VariableValue {
  variableId?: string
  code_name: string
  value: unknown
  isNull?: boolean
}
/** By the id of the variable. */
export type VariableValues = Record<string, VariableValue>

export interface Box {
  x: number
  y: number
  w: number
  h: number
}
export interface Layouts {
  sm?: Box
  xs?: Box
}

/** The result of an insight, if there is one. */
export interface InsightAnswer {
  result?: unknown
  columns?: string[] | null
  types?: [name: string, type: string][] | null
  hasMore?: boolean
  last_refresh?: string | null
  query_error?: { code: string; detail: string }
}

export interface TileInsight extends InsightAnswer {
  id: number
  short_id: string
  name: string
  description: string
  query: QueryNode
  import_loss?: ImportLoss
}

export interface TileButton {
  /** A web address, or a path of this site. */
  url: string
  text: string
  placement?: 'left' | 'right'
  style?: 'primary' | 'secondary'
}

/** One of PostHog's lists on a dashboard. */
export interface TileWidget {
  widget_type: string
  name: string
  description: string
  /** Not on public pages. */
  config?: Record<string, unknown>
}

export interface Tile {
  id: number
  layouts: Layouts
  color: string | null
  show_description?: boolean
  filters_overrides?: DashboardFilters
  text: { body: string } | null
  insight: TileInsight | null
  button_tile?: TileButton | null
  widget?: TileWidget | null
  /** Tiles with the same key belong together. */
  group_key?: string | null
  /** Of texts and buttons: nothing around them. */
  transparent_background?: boolean
  badge?: TileBadge | null
}

export type TileBadge = 'winner' | 'cheeky-hog'

export interface TileGroup {
  title?: string
  /** Closed for those who open the dashboard. */
  collapsed?: boolean
  color?: string | null
}

export interface Customization {
  group_display?: string
  groups?: Record<string, TileGroup>
}

export interface DashboardSummary {
  id: number
  name: string
  description: string
  pinned: boolean
  is_shared: boolean
  tags: string[]
  created_at: string
  created_by: Person | null
  last_accessed_at: string | null
  deleted_at?: string | null
}

export interface Dashboard extends DashboardSummary {
  filters: DashboardFilters
  variables: VariableValues
  customization?: Customization
  breakdown_colors?: BreakdownColor[]
  data_color_theme_id?: number | null
  quick_filter_ids?: string[]
  tiles: Tile[]
}

/** What `PATCH` takes for a tile. Without an id it is a new one, with one content. */
export interface TileChange {
  id?: number
  layouts?: Layouts
  color?: string | null
  show_description?: boolean
  filters_overrides?: DashboardFilters
  text?: { body: string }
  insight?: number
  button_tile?: TileButton
  widget?: TileWidget
  group_key?: string | null
  transparent_background?: boolean
  badge?: TileBadge | null
  deleted?: true
}

export type DashboardChange = Partial<
  Pick<Dashboard, 'name' | 'description' | 'pinned' | 'tags' | 'filters' | 'variables' | 'breakdown_colors' | 'data_color_theme_id' | 'quick_filter_ids'>
> & {
  tiles?: TileChange[]
  /** Replaces all groups. */
  groups?: Record<string, TileGroup>
  group_display?: 'sections' | 'tabs'
  deleted?: boolean
  delete_insights?: boolean
}

const path = (teamId: number, rest = '') => projectPath(teamId, `dashboards/${rest}`)

export const dashboardsKey = (teamId: number) => ['dashboards', teamId] as const

export const dashboardsQuery = (teamId: number, search = '') =>
  queryOptions({
    queryKey: [...dashboardsKey(teamId), 'list', search],
    queryFn: ({ signal }) =>
      request<Page<DashboardSummary>>('GET', path(teamId), { query: { search, limit: 500 }, signal }),
  })

/** Those of the last 24 hours, the last one first. */
export const deletedDashboardsQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...dashboardsKey(teamId), 'deleted'],
    queryFn: ({ signal }) =>
      request<Page<DashboardSummary>>('GET', path(teamId), { query: { deleted: true, limit: 500 }, signal }),
  })

/** With the last known results, so that the page is not empty while new ones are calculated. */
export const dashboardQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...dashboardsKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Dashboard>('GET', path(teamId, `${id}/`), { signal }),
    // Someone may be moving tiles.
    refetchOnWindowFocus: false,
  })

export type NewDashboard =
  | { name: string; description?: string }
  | { name?: string; use_template: string; template_variables?: Record<string, unknown> }
  | { name?: string; use_dashboard: number; duplicate_tiles: boolean }

export const createDashboard = (teamId: number, body: NewDashboard) =>
  request<Dashboard>('POST', path(teamId), { body })

export const updateDashboard = (teamId: number, id: number, body: DashboardChange) =>
  request<Dashboard>('PATCH', path(teamId, `${id}/`), { body })

interface Deleted {
  deleted: number[]
  skipped: { id: number; reason: string }[]
}
/** The server takes this many at once. */
const MOST_DELETED = 100

export async function deleteDashboards(teamId: number, ids: readonly number[], delete_insights: boolean): Promise<Deleted> {
  const all: Deleted = { deleted: [], skipped: [] }
  for (let start = 0; start < ids.length; start += MOST_DELETED) {
    const body = { ids: ids.slice(start, start + MOST_DELETED), delete_insights }
    const { deleted, skipped } = await request<Deleted>('POST', path(teamId, 'bulk_delete/'), { body })
    all.deleted.push(...deleted)
    all.skipped.push(...skipped)
  }
  return all
}

/** With the insights that were deleted with them. */
export async function restoreDashboards(teamId: number, ids: readonly number[]) {
  for (const id of ids) await updateDashboard(teamId, id, { deleted: false })
}

export const moveTile = (teamId: number, from: number, tile: number, to: number) =>
  request<Dashboard>('PATCH', path(teamId, `${from}/move_tile/`), { body: { tile: { id: tile }, to_dashboard: to } })

export const copyTile = (teamId: number, from: number, tile: number, to: number) =>
  request<Dashboard>('POST', path(teamId, `${to}/copy_tile/`), { body: { from_dashboard_id: from, tile_id: tile } })

export interface TemplateVariable {
  id: string
  name: string
  description?: string
  default?: { event?: string }
}

export interface DashboardTemplate {
  id: string
  template_name: string
  dashboard_description: string
  variables: TemplateVariable[] | null
  tiles: unknown[]
  scope: 'team' | 'global'
}

const templatePath = (teamId: number, rest = '') => projectPath(teamId, `dashboard_templates/${rest}`)
export const templatesQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['dashboard-templates', teamId],
    queryFn: ({ signal }) => request<Page<DashboardTemplate>>('GET', templatePath(teamId), { signal }),
  })

export const saveTemplate = (teamId: number, dashboard: Dashboard, name: string) =>
  request<DashboardTemplate>('POST', templatePath(teamId), {
    body: {
      template_name: name,
      dashboard_description: dashboard.description,
      dashboard_filters: dashboard.filters,
      tags: dashboard.tags,
      variables: [],
      customization: dashboard.customization ?? {},
      tiles: dashboard.tiles.map(({ insight, text, button_tile, widget, layouts, color, group_key = null }) => {
        const common = { layouts, color, group_key }
        if (insight) {
          return { type: 'INSIGHT', name: insight.name, description: insight.description, query: insight.query, ...common }
        }
        if (button_tile) return { type: 'BUTTON', button_tile, ...common }
        if (widget) return { type: 'WIDGET', widget, ...common }
        return { type: 'TEXT', body: text?.body ?? '', ...common }
      }),
    },
  })

export const deleteTemplate = (teamId: number, id: string) => request<void>('DELETE', templatePath(teamId, `${id}/`))

export interface InsightSummary {
  id: number
  short_id: string
  name: string
  description: string
  query: QueryNode
  favorited?: boolean
  last_modified_at?: string | null
  dashboards?: number[]
}

export const insightsQuery = (teamId: number, search: string) =>
  queryOptions({
    queryKey: ['insights', teamId, 'to-add', search],
    queryFn: ({ signal }) =>
      request<Page<InsightSummary>>('GET', projectPath(teamId, 'insights/'), {
        query: { search, saved: true, order: '-last_modified_at', limit: 50 },
        signal,
      }),
  })

export interface QueryVariable {
  id: string
  name: string
  code_name: string
  type: 'String' | 'Number' | 'Boolean' | 'List' | 'Date'
  default_value: unknown
  values: unknown[] | null
  is_multi: boolean
  values_query: string | null
}

export const variablesQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['insight-variables', teamId],
    queryFn: ({ signal }) => request<Page<QueryVariable>>('GET', projectPath(teamId, 'insight_variables/'), { signal }),
  })

export interface Home {
  primary_dashboard: number | null
  dashboards: Pick<DashboardSummary, 'id' | 'name' | 'pinned' | 'last_accessed_at'>[]
  recent_insights: InsightSummary[]
  favorite_insights: InsightSummary[]
}

export const homeQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...dashboardsKey(teamId), 'home'],
    queryFn: ({ signal }) => request<Home>('GET', projectPath(teamId, 'home/'), { signal }),
  })

export const setHomeDashboard = (teamId: number, id: number | null) =>
  request<Home>('PATCH', projectPath(teamId, 'home/'), { body: { primary_dashboard: id } })

export interface SearchHit {
  type: string
  result_id: string
  extra_fields: { name?: string | null; key?: string; type?: number }
}

export const searchQuery = (teamId: number, text: string) =>
  queryOptions({
    queryKey: ['search', teamId, text],
    queryFn: ({ signal }) =>
      request<{ results: SearchHit[] }>('GET', projectPath(teamId, 'search/'), { query: { q: text }, signal }),
    enabled: text !== '',
  })

/** What a link can show. Insights go by their short id. */
export type Shareable = { kind: 'dashboards'; id: number } | { kind: 'insights'; id: string }

export interface SharePassword {
  id: number
  note: string
  created_at: string
  created_by: Person | null
}

export interface Sharing {
  enabled: boolean
  access_token: string | null
  /** Without a password it lets in nobody. */
  password_required: boolean
  share_passwords: SharePassword[]
  settings: Record<string, unknown>
}

const sharingPath = (teamId: number, { kind, id }: Shareable, rest = '') =>
  projectPath(teamId, `${kind}/${encodeURIComponent(id)}/sharing/${rest}`)

export const sharingQuery = (teamId: number, of: Shareable) =>
  queryOptions({
    queryKey: ['sharing', teamId, of.kind, of.id],
    queryFn: ({ signal }) => request<Sharing>('GET', sharingPath(teamId, of), { signal }),
  })

export const updateSharing = (teamId: number, of: Shareable, body: { enabled?: boolean; password_required?: boolean; settings?: object }) =>
  request<Sharing>('PATCH', sharingPath(teamId, of), { body })

export const renewLink = (teamId: number, of: Shareable) => request<Sharing>('POST', sharingPath(teamId, of, 'refresh/'))

/** The password is only in this answer. */
export const addPassword = (teamId: number, of: Shareable, body: { raw_password: string; note: string }) =>
  request<{ id: number; password: string }>('POST', sharingPath(teamId, of, 'passwords/'), { body })

export const removePassword = (teamId: number, of: Shareable, id: number) =>
  request<void>('DELETE', sharingPath(teamId, of, `passwords/${id}/`))

export type SharedObject =
  /** `closed`: it has no password any more, so nobody can open it. */
  | { password_required: true; closed?: boolean }
  | {
      password_required: false
      settings: Record<string, unknown>
      timezone: string
      week_starts_monday: boolean
      dashboard?: { id: number; name: string; description: string; customization?: Customization; breakdown_colors?: BreakdownColor[]; data_color_theme_id?: number | null; tiles: Tile[] }
      /** Own colours, without their names. */
      themes?: { id: number; colors: string[] }[]
      default_data_theme?: number | null
      insight?: TileInsight
      /** The link is to a recording, which has its own endpoints. */
      recording?: true
    }

/** The pass from `unlock` opens a link that has a password. */
async function shared<T>(token: string, rest: string, pass: string | null, init: RequestInit): Promise<T> {
  const url = new URL(`/api/shared/${encodeURIComponent(token)}/${rest}`, window.location.origin)
  const headers = {
    ...(init.body !== undefined && { 'Content-Type': 'application/json' }),
    ...(pass !== null && { Authorization: `Bearer ${pass}` }),
  }
  // Who is signed in here does not matter, so the server is not told.
  const response = await sendRequest(new Request(url, { ...init, headers, credentials: 'omit' }))
  return (await response.json()) as T
}

export const sharedQuery = (token: string, pass: string | null) =>
  queryOptions({
    queryKey: ['shared', token, pass],
    queryFn: ({ signal }) => shared<SharedObject>(token, '', pass, { signal }),
  })

/** The insight of a link to one has the tile `0`. */
export const sharedTileQuery = (token: string, pass: string | null, tile: number) =>
  queryOptions({
    queryKey: ['shared', token, pass, tile],
    queryFn: ({ signal }) => shared<InsightAnswer>(token, `tiles/${tile}/`, pass, { signal }),
    refetchInterval: 5 * 60_000,
    refetchOnWindowFocus: false,
  })

export const unlock = (token: string, password: string) =>
  shared<{ pass: string | null }>(token, 'unlock/', null, { method: 'POST', body: JSON.stringify({ password }) })

/** The answer of the query endpoint in the form that insights have. */
export const toInsightAnswer = ({ results, columns, types, hasMore, last_refresh }: QueryAnswer): InsightAnswer => ({
  result: results,
  columns,
  types,
  hasMore,
  last_refresh,
})

/** The filters of a dashboard with those of one tile on top. The server has the same rule. */
export function tileFilters(dashboard: DashboardFilters, tile: DashboardFilters = {}): DashboardFilters {
  const { ignoreDashboardFilters, ...own } = tile
  const all = { ...(ignoreDashboardFilters ? {} : dashboard), ...own }
  for (const [key, value] of Object.entries(own)) if (value === null) all[key] = dashboard[key]
  return Object.fromEntries(Object.entries(all).filter(([, value]) => value !== null && value !== undefined))
}

export function tileSpec(tile: Tile, filters: DashboardFilters, variables: VariableValues): QuerySpec | null {
  if (!tile.insight) return null
  const over = tileFilters(filters, tile.filters_overrides)
  return {
    query: tile.insight.query,
    filtersOverride: Object.keys(over).length > 0 ? over : undefined,
    variablesOverride: Object.keys(variables).length > 0 ? variables : undefined,
  }
}
