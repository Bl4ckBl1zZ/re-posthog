import type { GroupType, PropertyDefinition } from '@/components/property-filter/api'

import { fail, type MockFeature, page } from './mock'
import { mockState } from './state'

const EVENT: [string, PropertyDefinition['property_type']][] = [
  ['$browser', 'String'],
  ['$current_url', 'String'],
  ['$pathname', 'String'],
  ['$os', 'String'],
  ['amount', 'Numeric'],
  ['is_trial', 'Boolean'],
  ['ordered_at', 'DateTime'],
  ['app_version', 'String'],
]
/** Another project knows other events, so a cache that forgets the project shows. */
const EVENT_OF_7: typeof EVENT = [['only_in_7', 'String']]
const PERSON: typeof EVENT = [
  ['email', 'String'],
  ['plan', 'String'],
  ['seats', 'Numeric'],
  ['signed_up_at', 'DateTime'],
]
const GROUP: typeof EVENT = [
  ['industry', 'String'],
  ['employees', 'Numeric'],
]
const VALUES: Record<string, string[]> = {
  $browser: ['Chrome', 'Firefox', 'Safari', 'Edge'],
  $os: ['Windows', 'macOS', 'Linux', 'iOS', 'Android'],
  plan: ['free', 'team', 'business'],
}
const EVENTS = ['$pageview', '$autocapture', 'product viewed', 'added to cart', 'order placed', '$pageleave']
const ACTIONS = [
  { id: 31, name: 'Checkout started' },
  { id: 32, name: 'Signed up' },
]
const GROUP_TYPES: GroupType[] = [
  { group_type: 'company', group_type_index: 0, name_singular: 'Company', name_plural: 'Companies' },
]

/** Changes of definitions by id. A deleted one is `null`. */
export const definitionChanges = mockState(() => ({ byId: new Map<string, Record<string, unknown> | null>() }))

/** What the pickers and the pages of the definitions ask for. */
export const taxonomy: MockFeature = (world) => {
  const { byId } = definitionChanges(world)
  const define = <T extends { id: string; name: string }>(items: T[], query: URLSearchParams) =>
    items
      .filter(({ id }) => byId.get(id) !== null)
      .map((item) => ({ description: '', tags: [], verified: false, hidden: false, ...item, ...byId.get(item.id) }))
      .filter(({ hidden, verified }) => {
        if (hidden && query.get('exclude_hidden') === 'true') return false
        return verified || query.get('verified') !== 'true'
      })
  const change = ({ params, body }: { params: Record<string, string>; body: Record<string, unknown> }) => {
    const { id = '' } = params
    if (byId.get(id) === null) throw fail(404, 'not_found', 'Not found.')
    byId.set(id, { ...byId.get(id), ...body })
    return { id, ...body }
  }
  const remove = ({ params }: { params: Record<string, string> }) => void byId.set(params.id ?? '', null)
  const values = (query: URLSearchParams) => {
    const search = (query.get('value') ?? '').toLowerCase()
    const known = VALUES[query.get('key') ?? ''] ?? []
    return { results: known.filter((name) => name.toLowerCase().includes(search)).map((name) => ({ name })) }
  }
  const named = <T extends { name: string }>(items: T[], query: URLSearchParams) =>
    page(items.filter(({ name }) => name.toLowerCase().includes((query.get('search') ?? '').toLowerCase())))
  return {
    'GET /api/projects/:team/event_definitions/': ({ query, params }) =>
      named(
        define(
          (params.team === '7' ? ['only in 7'] : EVENTS)
            .filter((name) => query.get('event_type') === null || name.startsWith('$') === (query.get('event_type') === 'event_posthog'))
            .map((name) => ({ id: `event-${name}`, name, created_at: '2026-10-01T08:00:00Z', last_seen_at: '2026-12-22T08:00:00Z' })),
          query,
        ),
        query,
      ),
    'PATCH /api/projects/:team/event_definitions/:id/': change,
    'DELETE /api/projects/:team/event_definitions/:id/': remove,
    'PATCH /api/projects/:team/property_definitions/:id/': change,
    'DELETE /api/projects/:team/property_definitions/:id/': remove,
    'GET /api/projects/:team/actions/': ({ query }) => named(ACTIONS, query),
    'GET /api/projects/:team/groups_types/': () => GROUP_TYPES,
    'GET /api/projects/:team/property_definitions/': ({ query, params }) => {
      const type = query.get('type')
      const search = (query.get('search') ?? '').toLowerCase()
      const known = type === 'person' ? PERSON : type === 'group' ? GROUP : params.team === '7' ? EVENT_OF_7 : EVENT
      return page(
        define(
          known
            .filter(([name]) => name.toLowerCase().includes(search))
            .map(([name, property_type]) => ({ id: `${type}-${name}`, name, property_type })),
          query,
        ),
      )
    },
    'GET /api/projects/:team/events/values/': ({ query }) => values(query),
    'GET /api/projects/:team/persons/values/': ({ query }) => values(query),
    'GET /api/projects/:team/groups/property_values/': ({ query }) => values(query),
  }
}
