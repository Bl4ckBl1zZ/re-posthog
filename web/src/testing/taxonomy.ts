import type { GroupType, PropertyDefinition } from '@/components/property-filter/api'

import { type MockFeature, page } from './mock'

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

/** What the pickers ask for. */
export const taxonomy: MockFeature = () => {
  const values = (query: URLSearchParams) => {
    const search = (query.get('value') ?? '').toLowerCase()
    const known = VALUES[query.get('key') ?? ''] ?? []
    return { results: known.filter((name) => name.toLowerCase().includes(search)).map((name) => ({ name })) }
  }
  const named = <T extends { name: string }>(items: T[], query: URLSearchParams) =>
    page(items.filter(({ name }) => name.toLowerCase().includes((query.get('search') ?? '').toLowerCase())))
  return {
    'GET /api/projects/:team/event_definitions/': ({ query, params }) =>
      named((params.team === '7' ? ['only in 7'] : EVENTS).map((name) => ({ id: `event-${name}`, name })), query),
    'GET /api/projects/:team/actions/': ({ query }) => named(ACTIONS, query),
    'GET /api/projects/:team/groups_types/': () => GROUP_TYPES,
    'GET /api/projects/:team/property_definitions/': ({ query, params }) => {
      const type = query.get('type')
      const search = (query.get('search') ?? '').toLowerCase()
      const known = type === 'person' ? PERSON : type === 'group' ? GROUP : params.team === '7' ? EVENT_OF_7 : EVENT
      return page(
        known
          .filter(([name]) => name.toLowerCase().includes(search))
          .map(([name, property_type]) => ({ id: `${type}-${name}`, name, property_type })),
      )
    },
    'GET /api/projects/:team/events/values/': ({ query }) => values(query),
    'GET /api/projects/:team/persons/values/': ({ query }) => values(query),
    'GET /api/projects/:team/groups/property_values/': ({ query }) => values(query),
  }
}
