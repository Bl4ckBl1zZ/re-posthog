import { LEVELS } from '@/features/auth/api'
import { plainText } from '@/lib/plain-text'
import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'
import type { World } from '@/testing/world'

import type { Activity, Comment, Person } from './api'

const ago = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString()

export const KIM: Person = { uuid: 'u2', name: 'Kim Sample', email: 'kim@example.com' }
const ALEX: Person = { uuid: 'u3', name: 'Alex Placeholder', email: 'alex@example.com' }

const me = (world: World): Person => ({ uuid: world.user.uuid, name: world.user.name, email: world.user.email })

export const comment = (fields: Partial<Comment> & Pick<Comment, 'id' | 'content'>): Comment => ({
  scope: 'Dashboard',
  item_id: '1',
  item_time: null,
  source_comment: null,
  is_task: false,
  completed_at: null,
  completed_by: null,
  created_by: KIM,
  created_at: ago(5),
  version: 0,
  mentions: [],
  reactions: [],
  ...fields,
})

const entry = (id: number, fields: Partial<Activity>): Activity => ({
  id,
  organization_id: '0195bbbb-0000-7000-8000-000000000001',
  user: KIM,
  is_system: false,
  team_id: 1,
  scope: 'Dashboard',
  item_id: '1',
  activity: 'updated',
  detail: {},
  created_at: ago(id === 0 ? 1 : (60 - id) * 7 + 1),
  ...fields,
})

/** The first ones have one form each, the rest fills more than one page. */
function firstEntries(): Activity[] {
  return [
    entry(63, {
      scope: 'Team',
      detail: { name: 'Production', changes: [{ field: 'timezone', before: 'UTC', after: 'Europe/Berlin' }] },
      created_at: ago(1),
    }),
    entry(62, {
      scope: 'FeatureFlag',
      item_id: '11',
      detail: {
        name: 'new-checkout',
        changes: [
          { field: 'active', before: false, after: true },
          { field: 'filters', before: { groups: [{ rollout_percentage: 10 }] }, after: { groups: [{ rollout_percentage: 50 }] } },
        ],
      },
      created_at: ago(2),
    }),
    entry(61, { user: null, is_system: true, scope: 'FeatureFlag', item_id: '12', activity: 'updated', detail: { name: 'old-banner', changes: [{ field: 'active' }] }, created_at: ago(3) }),
    ...Array.from({ length: 60 }, (_, index) =>
      index % 2 === 0
        ? entry(60 - index, { user: index % 3 === 0 ? KIM : ALEX, scope: 'Team', detail: { fields: ['timezone', 'app_urls'] } })
        : entry(60 - index, { user: null, scope: 'Project', team_id: null, activity: 'created', detail: { name: 'Web shop' } }),
    ),
  ]
}

/** Tests can look at this and change it. Comments that were deleted stay in `comments`. */
export const discussions = mockState(() => ({
  comments: [] as (Comment & { deleted?: boolean })[],
  activity: firstEntries(),
  nextId: 1,
}))

export function filterActivity(entries: readonly Activity[], query: URLSearchParams): Activity[] {
  const listed = (key: string) => query.get(key)?.split(',')
  const has = (key: string, value: string) => listed(key)?.includes(value) ?? true
  const search = query.get('search')?.toLowerCase()
  const field = query.get('field')
  const system = query.get('is_system')
  return entries.filter((item) => {
    const text = JSON.stringify(item.detail).toLowerCase()
    return (
      item.id < Number(query.get('before') ?? Infinity) &&
      has('scope', item.scope) &&
      has('activity', item.activity) &&
      has('item_id', item.item_id) &&
      has('item_ids', item.item_id) &&
      (system === null || String(item.is_system === true) === system) &&
      has('user', item.user?.uuid ?? '') &&
      has('teams', String(item.team_id)) &&
      (search === undefined || text.includes(search)) &&
      (field === null || text.includes(`"${field.toLowerCase()}"`))
    )
  })
}

export const mock: MockFeature = (world) => {
  const state = discussions(world)
  const find = (id: string | undefined) => {
    const found = state.comments.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const people = (uuids: unknown) => [KIM, ALEX, me(world)].filter(({ uuid }) => Array.isArray(uuids) && uuids.includes(uuid))
  const about = (query: URLSearchParams) =>
    state.comments.filter((item) => !item.deleted && item.scope === query.get('scope') && item.item_id === query.get('item_id'))
  return {
    'GET /api/projects/:team/comments/': ({ query }) => {
      const all = about(query)
      const roots = [...new Set(all.map(({ id, source_comment }) => source_comment ?? id))]
      const shown = roots.slice(-Number(query.get('limit') ?? 50))
      return {
        results: all.filter(({ id, source_comment }) => shown.includes(source_comment ?? id)),
        older: roots.length - shown.length,
      }
    },
    'GET /api/projects/:team/comments/count/': ({ query }) => ({
      count: about(query).filter(({ completed_at }) => completed_at === null).length,
    }),
    'GET /api/projects/:team/comments/items/': ({ query }) => {
      const search = (query.get('search') ?? '').toLowerCase()
      const fits = state.comments.filter(
        (item) => !item.deleted && item.scope === query.get('scope') && item.content.toLowerCase().includes(search),
      )
      const ids = [...new Set(fits.map(({ item_id }) => item_id).reverse())]
      const results = ids.map((item_id) => {
        const own = fits.filter((item) => item.item_id === item_id)
        return { item_id, count: own.length, last_comment_at: own.at(-1)?.created_at ?? ago(0) }
      })
      return { results, has_more: false }
    },
    'POST /api/projects/:team/comments/': ({ body }) => {
      if (plainText(body.content).trim() === '') throw fail(400, 'required', 'Write something.', 'content')
      const item = comment({
        id: `c${state.nextId++}`,
        scope: String(body.scope),
        item_id: String(body.item_id),
        content: String(body.content),
        item_time: (body.item_time as string | undefined) ?? null,
        source_comment: (body.source_comment as string | undefined) ?? null,
        is_task: body.is_task === true,
        mentions: people(body.mentions),
        created_by: me(world),
        created_at: new Date().toISOString(),
      })
      state.comments.push(item)
      return item
    },
    'PATCH /api/projects/:team/comments/:id/': ({ params, body }) => {
      const item = find(params.id)
      if (item.created_by?.uuid !== world.user.uuid) throw fail(403, 'permission_denied', 'You can only change your own comments.')
      if (typeof body.deleted === 'boolean') item.deleted = body.deleted
      if (typeof body.content === 'string') {
        item.content = body.content
        item.version++
      }
      if (body.mentions !== undefined) item.mentions = people(body.mentions)
      return item
    },
    'POST /api/projects/:team/comments/:id/complete/': ({ params }) =>
      Object.assign(find(params.id), { completed_at: new Date().toISOString(), completed_by: me(world) }),
    'POST /api/projects/:team/comments/:id/reopen/': ({ params }) =>
      Object.assign(find(params.id), { completed_at: null, completed_by: null }),
    'POST /api/projects/:team/comments/:id/reactions/': ({ params, body }) => {
      const item = find(params.id)
      const emoji = String(body.emoji)
      const users = item.reactions.find((reaction) => reaction.emoji === emoji)?.users ?? []
      const others = users.filter(({ uuid }) => uuid !== world.user.uuid)
      const next = body.on === true ? [...others, me(world)] : others
      item.reactions = [
        ...item.reactions.filter((reaction) => reaction.emoji !== emoji),
        ...(next.length > 0 ? [{ emoji, users: next }] : []),
      ]
      return item
    },
    'GET /api/organizations/:id/activity_log/': ({ params, query }) => {
      const organization = world.organizations.find(({ id }) => id === params.id)
      if ((organization?.membership_level ?? 0) < LEVELS.admin) throw fail(403, 'permission_denied', 'You do not have permission to do this.')
      return { results: filterActivity(state.activity, query).slice(0, Number(query.get('limit') ?? 100)) }
    },
    'GET /api/projects/:project/activity_log/export/': ({ query }) =>
      new Response(['Time,User,Activity,Name', ...filterActivity(state.activity, query).map((item) => `${item.created_at},${item.user?.name ?? ''},${item.activity},"${typeof item.detail.name === 'string' ? item.detail.name : ''}"`)].join('\n'), {
        headers: { 'Content-Type': 'text/csv' },
      }),
    'GET /api/projects/:project/activity_log/': ({ query }) => ({
      results: filterActivity(state.activity, query).slice(0, Number(query.get('limit') ?? 100)),
    }),
  }
}
