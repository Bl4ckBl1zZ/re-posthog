import type { QueryNode } from '@/api/query'
import { fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'
import { insights, makeInsight } from '@/features/insights/mock'
import type { ColorTheme } from '@/features/insights/themes'
import { replay } from '@/features/replay/mock'

import type { Dashboard, DashboardChange, DashboardTemplate, Person, QueryVariable, Sharing, Tile, TileChange, TileInsight } from './api'
import { placeTiles } from './layout'
import type { QuickFilter } from './quick-filters'

const robin: Person = { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Robin Example', email: 'robin@example.com' }

const trends = (event: string, display = 'ActionsLineGraph'): QueryNode => ({
  kind: 'InsightVizNode',
  source: {
    kind: 'TrendsQuery',
    interval: 'day',
    series: [{ kind: 'EventsNode', event, name: event, math: 'dau' }],
    trendsFilter: { display },
    // So that the mock knows its own queries.
    tags: { productKey: 'dashboards-mock' },
  },
})
const insight = (id: number, name: string, query: QueryNode): TileInsight => ({
  id,
  short_id: `ins${id}`,
  name,
  description: `About ${name.toLowerCase()}.`,
  query,
})
const sql: QueryNode = {
  kind: 'DataVisualizationNode',
  source: {
    kind: 'HogQLQuery',
    query: 'SELECT plan, count() FROM events WHERE country = {variables.country} GROUP BY plan -- dashboards-mock',
    variables: { v1: { variableId: 'v1', code_name: 'country', value: 'DE' } },
  },
}
const INSIGHTS = [
  insight(11, 'Daily visitors', trends('$pageview')),
  insight(12, 'Orders this week', trends('order placed', 'BoldNumber')),
  insight(13, 'Plans', sql),
  insight(14, 'Sign-ups', trends('signed up')),
]
const at = (id: number, x: number, y: number, w: number, h: number, content: TileInsight | string): Tile => ({
  id,
  layouts: { sm: { x, y, w, h } },
  color: null,
  filters_overrides: {},
  show_description: false,
  text: typeof content === 'string' ? { body: content } : null,
  insight: typeof content === 'string' ? null : content,
})

const dashboard = (id: number, name: string, more: Partial<Dashboard> = {}): Dashboard => ({
  id,
  name,
  description: '',
  pinned: false,
  is_shared: false,
  tags: [],
  created_at: '2026-11-02T10:00:00Z',
  created_by: robin,
  last_accessed_at: '2026-12-20T08:30:00Z',
  last_viewed_at: null,
  filters: {},
  variables: {},
  tiles: [],
  ...more,
})

const off = (): Sharing => ({ enabled: false, access_token: null, password_required: false, share_passwords: [], settings: {} })

interface State {
  deleted: Dashboard[]
  items: Dashboard[]
  templates: DashboardTemplate[]
  variables: QueryVariable[]
  /** The homepage of the project, and that of the one who is signed in. `undefined`: no own choice. */
  home: number | null
  ownHome: number | null | undefined
  themes: ColorTheme[]
  quickFilters: QuickFilter[]
  /** By kind and id, such as `dashboards/1`. */
  sharing: Map<string, Sharing>
  /** Passwords by token. */
  passwords: Map<string, string>
  nextId: number
}

export const dashboards = mockState((): State => {
  const [visitors, orders, plans] = INSIGHTS
  if (!visitors || !orders || !plans) throw new Error('The mock has no insights.')
  return {
    items: [
      dashboard(1, 'Shop overview', {
        description: 'What we look at every morning.',
        pinned: true,
        tags: ['sales'],
        tiles: [
          at(101, 0, 0, 12, 1, '**Shop** numbers, see the [handbook](https://example.com/handbook)'),
          at(102, 0, 1, 8, 5, visitors),
          at(103, 8, 1, 4, 3, orders),
          at(104, 0, 6, 6, 4, plans),
        ],
      }),
      dashboard(2, 'Marketing'),
    ],
    deleted: [],
    templates: [
      {
        id: 't1',
        template_name: 'Activation',
        dashboard_description: 'How many people sign up.',
        variables: [{ id: 'SIGN_UP', name: 'Sign-up', description: 'The event of a new account.', default: { event: '$pageview' } }],
        tiles: [],
        scope: 'global',
      },
    ],
    variables: [
      { id: 'v1', name: 'Country', code_name: 'country', type: 'List', default_value: 'DE', values: ['DE', 'FR'], is_multi: false, values_query: null },
    ],
    home: 1,
    ownHome: undefined,
    themes: [],
    quickFilters: [],
    sharing: new Map(),
    passwords: new Map(),
    nextId: 1000,
  }
})

const DAYS = ['2026-12-17', '2026-12-18', '2026-12-19', '2026-12-20', '2026-12-21', '2026-12-22', '2026-12-23']
const DATA = [120, 138, 131, 96, 88, 142, 61]
const TREND = [{ label: '$pageview', data: DATA, days: DAYS, count: 776, aggregated_value: 776, order: 0 }]
const PLANS = { results: [['free', 812], ['pro', 97]], columns: ['plan', 'count()'], types: [['plan', 'String'], ['count()', 'UInt64']] as [string, string][] }

export const mock: MockFeature = (world) => {
  const state = dashboards(world)
  // The insights of the tiles are in the list of all insights too.
  insights(world).items.push(...INSIGHTS.map(({ id, name, query, short_id, description }) => makeInsight(id, name, query, { short_id, description })))
  answerQueries(world, 'dashboards', {
    InsightVizNode: ({ source }) => {
      const { tags } = source as { tags?: { productKey?: string } }
      return tags?.productKey === 'dashboards-mock' ? { results: TREND } : undefined
    },
    DataVisualizationNode: ({ source }) => (String((source as QueryNode).query).includes('dashboards-mock') ? PLANS : undefined),
  })
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => String(item.id) === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  /** With the insights as they are now. Those that were deleted are on no dashboard. */
  const withInsights = (item: Dashboard): Dashboard => ({
    ...item,
    tiles: item.tiles.flatMap((tile) => {
      const now = tile.insight && insights(world).items.find(({ id }) => id === tile.insight?.id)
      if (!tile.insight) return tile
      if (!now) return tile
      if ((now as { deleted?: boolean }).deleted) return []
      const { name, description, query } = now
      if (!query) return tile
      return { ...tile, insight: { ...tile.insight, name, description, query } }
    }),
  })
  const homeOf = () => ({
    primary_dashboard: state.ownHome === undefined ? state.home : state.ownHome,
    own_dashboard: state.ownHome ?? null,
    project_dashboard: state.home,
    dashboards: state.items.map(summary),
    recent_insights: INSIGHTS.slice(0, 2),
    favorite_insights: INSIGHTS.slice(3),
  })
  const template = (id: string | undefined) => {
    const found = state.templates.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const summary = ({ tiles: _, filters: _f, variables: _v, ...rest }: Dashboard) => rest
  const changeTile = (to: Dashboard, { deleted, insight: added, ...change }: TileChange) => {
    if (change.id === undefined) {
      const known = INSIGHTS.find(({ id }) => id === added) ?? null
      // An insight stands on a dashboard once.
      const there = known && to.tiles.find((tile) => tile.insight?.id === known.id)
      if (there) return void Object.assign(there, change.layouts && { layouts: change.layouts })
      if (!known && !change.text && !change.button_tile && !change.widget) throw fail(400, 'invalid_input', 'The insight does not exist.', 'tiles')
      to.tiles.push({ id: state.nextId++, layouts: {}, color: null, text: null, ...change, insight: known })
    } else if (deleted) to.tiles = to.tiles.filter(({ id }) => id !== change.id)
    else to.tiles = to.tiles.map((tile) => (tile.id === change.id ? { ...tile, ...change, id: tile.id } : tile))
  }
  const sharingOf = ({ kind = '', id = '' }: Record<string, string>) => {
    const key = `${kind}/${id}`
    const sharing = state.sharing.get(key) ?? off()
    state.sharing.set(key, sharing)
    return sharing
  }
  const byToken = (token: string | undefined) => {
    for (const [key, sharing] of state.sharing) if (sharing.enabled && sharing.access_token === token) return key.split('/')
    for (const [id, link] of replay(world).sharing) if (link.enabled && link.access_token === token) return ['recording', id]
    throw fail(404, 'not_found', 'Not found.')
  }
  const isOpen = (token = '', headers: Headers) =>
    !(state.passwords.has(token) || replay(world).locked.has(token)) || headers.get('Authorization') === 'Bearer pass'
  const transfer = (from: Dashboard, to: Dashboard, id: unknown, keep: boolean) => {
    const tile = from.tiles.find((item) => item.id === id)
    if (!tile) throw fail(404, 'not_found', 'Not found.')
    // A tile that moves stays the same one.
    to.tiles.push({ ...tile, id: keep ? state.nextId++ : tile.id, layouts: {} })
    if (!keep) from.tiles = from.tiles.filter((item) => item !== tile)
    return keep ? to : from
  }
  return {
    'GET /api/projects/:team/dashboards/': ({ query }) => {
      if (query.get('deleted') === 'true') return page(state.deleted.map(summary))
      const search = (query.get('search') ?? '').toLowerCase()
      const fits = ({ name, tags }: Dashboard) => [name, ...tags].some((text) => text.toLowerCase().includes(search))
      return page(state.items.filter(fits).map(summary))
    },
    'POST /api/projects/:team/dashboards/': ({ body }) => {
      const source = typeof body.use_dashboard === 'number' ? find(String(body.use_dashboard)) : undefined
      const made = dashboard(state.nextId++, (body.name as string | undefined) ?? 'New dashboard', source ? { tiles: [...source.tiles] } : {})
      state.items.push(made)
      return made
    },
    'GET /api/projects/:team/dashboards/:id/': ({ params }) => withInsights(find(params.id)),
    'PATCH /api/projects/:team/dashboards/:id/': ({ params, body }) => {
      const gone = state.deleted.find(({ id }) => String(id) === params.id)
      if (gone && body.deleted === false) {
        state.deleted = state.deleted.filter((other) => other !== gone)
        state.items.push({ ...gone, deleted_at: null })
      }
      const item = find(params.id)
      const { tiles = [], deleted, delete_insights: _, groups, group_display, grid_spacing, layout_compaction, ...rest } = body as DashboardChange
      if (deleted) {
        state.items = state.items.filter((other) => other !== item)
        state.deleted.unshift({ ...item, deleted_at: new Date().toISOString() })
        return { id: item.id, deleted: true }
      }
      Object.assign(item, rest)
      item.customization = { ...item.customization, ...(groups && { groups }), ...(group_display && { group_display }), ...(grid_spacing && { tile_spacing: grid_spacing }), ...(layout_compaction && { layout_compaction }) }
      tiles.forEach((tile) => changeTile(item, tile))
      return withInsights(item)
    },
    'POST /api/projects/:team/dashboards/bulk_delete/': ({ body }) => {
      const ids = body.ids as number[]
      const deleted = ids.filter((id) => state.items.some((item) => item.id === id))
      state.deleted.unshift(...state.items.filter(({ id }) => deleted.includes(id)).map((item) => ({ ...item, deleted_at: new Date().toISOString() })))
      state.items = state.items.filter(({ id }) => !deleted.includes(id))
      const skipped = ids.filter((id) => !deleted.includes(id)).map((id) => ({ id, reason: 'Dashboard not found' }))
      return { deleted, skipped, skipped_insights: [] }
    },
    'PATCH /api/projects/:team/dashboards/:id/move_tile/': ({ params, body }) =>
      transfer(find(params.id), find(String(body.to_dashboard)), (body.tile as { id: number }).id, false),
    'POST /api/projects/:team/dashboards/:id/copy_tile/': ({ params, body }) =>
      transfer(find(String(body.from_dashboard_id)), find(params.id), body.tile_id, true),
    'POST /api/projects/:team/dashboards/:id/duplicate_tile/': ({ params, body }) => {
      const item = find(params.id)
      const tile = item.tiles.find(({ id }) => id === body.tile_id)
      const place = tile && placeTiles(item.tiles).find(({ id }) => id === tile.id)
      if (!tile || !place) throw fail(404, 'not_found', 'Not found.')
      const id = state.nextId++
      const { x, y, w, h } = place
      let copy = tile.insight
      if (copy) {
        copy = { ...copy, id: id + 10_000, short_id: `ins${id + 10_000}`, name: `${copy.name} (copy)` }
        insights(world).items.push(makeInsight(copy.id, copy.name, copy.query, { short_id: copy.short_id, description: copy.description }))
      }
      item.tiles.push({ ...tile, id, insight: copy, layouts: { sm: { x, y: y + h, w, h } } })
      return withInsights(item)
    },
    'POST /api/projects/:team/dashboards/:id/copy_to_project/': ({ params }) => {
      const made = dashboard(state.nextId++, find(params.id).name, { tiles: [...find(params.id).tiles] })
      state.items.push(made)
      return made
    },
    'POST /api/projects/:team/uploaded_media/': ({ body }) => ({
      id: '0195dddd-0000-7000-8000-000000000001',
      name: body.name,
      content_type: 'image/png',
      image_location: '/uploaded_media/0195dddd-0000-7000-8000-000000000001',
    }),
    'GET /api/projects/:team/dashboard_templates/': () => page(state.templates),
    'PATCH /api/projects/:team/dashboard_templates/:id/': ({ params, body }) => Object.assign(template(params.id), body),
    'DELETE /api/projects/:team/dashboard_templates/:id/': ({ params }) => {
      state.templates = state.templates.filter((item) => item !== template(params.id))
      return undefined
    },
    'POST /api/projects/:team/dashboard_templates/:id/copy/': ({ params }) => ({ ...template(params.id), id: `t${state.nextId++}` }),
    'POST /api/projects/:team/dashboard_templates/': ({ body }) => {
      const made = { scope: 'team', ...body, id: `t${state.nextId++}`, is_own: true, created_by: robin, created_at: new Date().toISOString() } as DashboardTemplate
      state.templates.unshift(made)
      return made
    },
    'GET /api/projects/:team/data_color_themes/': () => ({ ...page(state.themes), default_data_theme: null }),
    'POST /api/projects/:team/data_color_themes/': ({ body }) => {
      const made = { ...body, id: state.nextId++, is_global: false } as ColorTheme
      state.themes.push(made)
      return made
    },
    'GET /api/projects/:team/quick_filters/': () => page(state.quickFilters),
    'POST /api/projects/:team/quick_filters/': ({ body }) => {
      const made = { ...body, id: `0195bbbb-0000-7000-8000-${String(state.nextId++).padStart(12, '0')}` } as QuickFilter
      state.quickFilters.push(made)
      return made
    },
    'PATCH /api/projects/:team/quick_filters/:id/': ({ params, body }) => {
      const found = state.quickFilters.find(({ id }) => id === params.id)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      return Object.assign(found, body)
    },
    'DELETE /api/projects/:team/quick_filters/:id/': ({ params }) => {
      state.quickFilters = state.quickFilters.filter(({ id }) => id !== params.id)
      return undefined
    },
    'GET /api/projects/:team/insight_variables/': () => page(state.variables),
    'GET /api/projects/:team/home/': homeOf,
    'PATCH /api/projects/:team/home/': ({ body }) => {
      if ('primary_dashboard' in body) state.ownHome = body.primary_dashboard as number | null
      if ('project_dashboard' in body) state.home = body.project_dashboard as number | null
      if (body.use_project === true) state.ownHome = undefined
      return homeOf()
    },
    'GET /api/projects/:team/search/': ({ query }) => {
      const text = (query.get('q') ?? '').toLowerCase()
      const hits = [
        ...state.items.map(({ id, name }) => ({ type: 'dashboard', result_id: String(id), extra_fields: { name } })),
        ...INSIGHTS.map(({ short_id, name }) => ({ type: 'insight', result_id: short_id, extra_fields: { name } })),
      ]
      return { results: hits.filter(({ extra_fields: { name } }) => name.toLowerCase().includes(text)), counts: {} }
    },
    'GET /api/projects/:team/:kind/:id/sharing/': ({ params }) => sharingOf(params),
    'PATCH /api/projects/:team/:kind/:id/sharing/': ({ params, body }) => {
      const sharing = Object.assign(sharingOf(params), body)
      sharing.access_token ??= `token${state.nextId++}`
      if (params.kind === 'dashboards') find(params.id).is_shared = sharing.enabled
      return sharing
    },
    'POST /api/projects/:team/:kind/:id/sharing/refresh/': ({ params }) => {
      const sharing = sharingOf(params)
      sharing.access_token = `token${state.nextId++}`
      return sharing
    },
    'POST /api/projects/:team/:kind/:id/sharing/passwords/': ({ params, body }) => {
      const sharing = sharingOf(params)
      const password = (body.raw_password as string) || 'random-password'
      const id = state.nextId++
      sharing.share_passwords.push({ id, note: (body.note as string | undefined) ?? '', created_at: new Date().toISOString(), created_by: robin })
      sharing.password_required = true
      state.passwords.set(sharing.access_token ?? '', password)
      return { id, password }
    },
    'DELETE /api/projects/:team/:kind/:id/sharing/passwords/:password/': ({ params }) => {
      const sharing = sharingOf(params)
      sharing.share_passwords = sharing.share_passwords.filter(({ id }) => String(id) !== params.password)
      if (sharing.share_passwords.length === 0) state.passwords.delete(sharing.access_token ?? '')
      return undefined
    },
    'GET /api/shared/:token/': ({ params, headers }) => {
      const [kind, id] = byToken(params.token)
      const link = kind === 'recording' ? replay(world).sharing.get(id ?? '') : state.sharing.get(`${kind}/${id}`)
      if (link?.password_required && !state.passwords.has(params.token ?? '') && !replay(world).locked.has(params.token ?? '')) {
        return { password_required: true, closed: true }
      }
      if (link?.password_required !== false && !isOpen(params.token, headers)) return { password_required: true, closed: false }
      const settings = link && 'settings' in link ? link.settings : { showInspector: true }
      const common = { password_required: false, settings, timezone: 'Europe/Berlin', week_starts_monday: true, themes: state.themes, default_data_theme: null }
      if (kind === 'recording') return { ...common, recording: true }
      if (kind === 'insights') return { ...common, insight: INSIGHTS.find((item) => item.short_id === id) }
      const { name, description, tiles, breakdown_colors, data_color_theme_id, customization } = find(id)
      return { ...common, dashboard: { id: Number(id), name, description, tiles, breakdown_colors, data_color_theme_id, customization } }
    },
    'POST /api/shared/:token/unlock/': ({ params, body }) => {
      byToken(params.token)
      const password = replay(world).locked.has(params.token ?? '') ? 'open sesame' : state.passwords.get(params.token ?? '')
      if (password !== body.password) {
        throw fail(400, 'invalid_input', 'This password is not right.', 'password')
      }
      return { pass: 'pass' }
    },
    'GET /api/shared/:token/tiles/:tile/': ({ params, headers }) => {
      const [kind, id] = byToken(params.token)
      if (!isOpen(params.token, headers)) throw fail(403, 'permission_denied', 'You do not have permission to do this.')
      const shown = kind === 'insights' ? INSIGHTS.find((item) => item.short_id === id) : find(id).tiles.find((tile) => String(tile.id) === params.tile)?.insight
      if (!shown) throw fail(404, 'not_found', 'Not found.')
      const last_refresh = new Date().toISOString()
      if (shown.query !== sql) return { result: TREND, columns: null, types: [], hasMore: false, last_refresh }
      const { results, ...rest } = PLANS
      return { ...rest, result: results, hasMore: false, last_refresh }
    },
  }
}
