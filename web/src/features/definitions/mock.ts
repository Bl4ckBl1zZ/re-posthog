import { fail, type MockFeature, type MockRequest, page } from '@/testing/mock'
import { mockState } from '@/testing/state'
import { definitionChanges } from '@/testing/taxonomy'

import type { EventDefinition, Reference } from './api'

const AUTHOR = { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Ada', email: 'ada@example.com' }

const reference = (type: Reference['type'], id: string, name: string, more: Partial<Reference> = {}): Reference => ({
  type,
  id,
  name,
  short_id: null,
  team_id: type === 'action' || type === 'cohort' ? null : 1,
  created_by: AUTHOR,
  created_at: '2026-11-20T09:00:00Z',
  ...more,
})

/** What uses an event, by the name of the event. */
export const eventUses = mockState(() => ({
  byName: new Map<string, Reference[]>([
    [
      'order placed',
      [
        reference('insight', '1', 'Orders per day', { short_id: 'abc12345' }),
        reference('destination', 'dest-1', 'Tell the shop', { created_at: '2026-12-01T09:00:00Z' }),
        reference('action', '31', 'Checkout started'),
      ],
    ],
  ]),
}))

/** One definition, many at once, and new ones. The lists are in `testing/taxonomy.ts`. */
export const mock: MockFeature = (world) => {
  const { byId } = definitionChanges(world)
  const made = new Map<string, EventDefinition>()
  const base = { description: '', tags: [] as string[], verified: false, hidden: false }
  const oneOf = (extra: (name: string) => object) =>
    ({ params }: MockRequest) => {
      const { id = '' } = params
      if (byId.get(id) === null || !id.includes('-')) throw fail(404, 'not_found', 'Not found.')
      const change = byId.get(id) as { owner?: number | null } | undefined
      // It takes an id, and gives back who that is.
      const owner = change?.owner ? { owner: AUTHOR } : {}
      return { ...(made.get(id) ?? { ...base, id, name: id.slice(id.indexOf('-') + 1), ...extra(id) }), ...change, ...owner }
    }
  const many = ({ body }: MockRequest) => {
    const { ids, tags_action: action, tags = [], ...rest } = body as { ids: string[]; tags_action?: string; tags?: string[] }
    for (const id of ids) {
      const before = (byId.get(id)?.tags ?? []) as string[]
      const next =
        action === 'add' ? [...new Set([...before, ...tags])] : action === 'remove' ? before.filter((tag) => !tags.includes(tag)) : action === 'set' ? tags : before
      byId.set(id, { ...byId.get(id), ...rest, tags: next })
    }
    return { updated: ids.length }
  }
  const tagsOf = (isEvent: boolean) => () => {
    const found = [...byId].filter(([id]) => id.startsWith('event-') || !isEvent).flatMap(([, change]) => (change?.tags ?? []) as string[])
    return { results: [...new Set([...found, 'growth', 'money'])].toSorted() }
  }
  return {
    'POST /api/projects/:team/event_definitions/': ({ body }) => {
      const { name, description = '', tags = [] } = body as { name: string; description?: string; tags?: string[] }
      if (name === '$pageview') throw fail(400, 'unique', 'This project already has an event with this name.', 'name')
      const event = { ...base, id: `event-${name}`, name, description, tags, created_at: null, last_seen_at: null }
      made.set(event.id, event)
      return Response.json(event, { status: 201 })
    },
    'GET /api/projects/:team/event_definitions/:id/': oneOf(() => ({ created_at: '2026-10-01T08:00:00Z', last_seen_at: '2026-12-22T08:00:00Z', query_usage_30_day: 1204 })),
    'GET /api/projects/:team/property_definitions/:id/': oneOf((id) => ({ property_type: id === 'event-amount' ? 'Numeric' : 'String' })),
    'POST /api/projects/:team/event_definitions/bulk_update/': many,
    'POST /api/projects/:team/property_definitions/bulk_update/': many,
    'GET /api/projects/:team/event_definitions/tags/': tagsOf(true),
    'GET /api/projects/:team/property_definitions/tags/': tagsOf(false),
    'GET /api/projects/:team/event_definitions/:id/references/': ({ params }) => ({
      results: eventUses(world).byName.get((params.id ?? '').replace(/^event-/, '')) ?? [],
    }),
    'GET /api/projects/:team/events/': ({ query }) =>
      page(query.get('event') === 'order placed' ? [{ event: 'order placed', properties: { amount: 42, is_trial: false } }] : []),
  }
}
