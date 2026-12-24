import { plainText } from '@/lib/plain-text'
import { cursorPage, fail, type MockFeature, type MockRequest } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Group, Person, PersonCohort } from './api'

const uuid = (id: number) => `0195dddd-0000-7000-8000-${String(id).padStart(12, '0')}`

export function makePerson(id: number, name: string, more: Partial<Person> = {}): Person {
  return {
    id,
    uuid: uuid(id),
    name,
    distinct_ids: [`user-${id}`],
    properties: { email: name },
    is_identified: true,
    created_at: '2026-12-01T10:00:00Z',
    ...more,
  }
}

export const people = mockState(() => ({
  persons: [
    makePerson(1, 'ada@example.com', {
      distinct_ids: ['user-1', 'anonymous-1', 'anonymous-2'],
      properties: { email: 'ada@example.com', plan: 'team', seats: 5, is_admin: true, $initial_os: 'Linux' },
    }),
    makePerson(2, 'grace@example.com', { properties: { email: 'grace@example.com', plan: 'free' } }),
    ...Array.from({ length: 28 }, (_, index) =>
      makePerson(index + 3, `visitor-${index + 3}`, { is_identified: false, properties: {} }),
    ),
  ],
  groups: [
    { group_type_index: 0, group_key: 'acme', group_properties: { name: 'Acme', employees: 40 }, created_at: '2026-11-01T10:00:00Z' },
    { group_type_index: 0, group_key: 'globex/eu', group_properties: {}, created_at: '2026-11-02T10:00:00Z' },
  ] as Group[],
  cohorts: [{ id: 8, name: 'Paying customers', is_static: false }] as PersonCohort[],
}))

/** Rows without a value come last, as on the server. */
function inOrder<Row>(rows: Row[], order: string | null, read: (row: Row, key: string) => unknown): Row[] {
  if (order === null) return rows
  const [code = '', direction] = order.split(' ')
  const key = code.replace('properties.', '')
  const sign = direction === 'DESC' ? -1 : 1
  return rows.toSorted((a, b) => {
    const [x, y] = [read(a, key), read(b, key)]
    if (x === undefined || y === undefined) return Number(x === undefined) - Number(y === undefined)
    return sign * plainText(x).localeCompare(plainText(y), 'en', { numeric: true })
  })
}

export const mock: MockFeature = (world) => {
  const state = people(world)
  const person = ({ params }: MockRequest) => {
    const found = params.team === '1' && state.persons.find((item) => item.uuid === params.id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const group = ({ query, params }: MockRequest) => {
    const found =
      params.team === '1' &&
      state.groups.find(
        (item) =>
          item.group_key === query.get('group_key') && item.group_type_index === Number(query.get('group_type_index')),
      )
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const without = (properties: Record<string, unknown>, key: unknown) =>
    Object.fromEntries(Object.entries(properties).filter(([name]) => name !== key))
  answerQueries(world, 'persons', {
    HogQLQuery: ({ query, values }) => {
      if (typeof query !== 'string') return undefined
      const { ids = [], keys = [] } = (values ?? {}) as { ids?: string[]; keys?: string[] }
      if (query === 'SELECT count() FROM persons') return { results: [[state.persons.length]] }
      if (query.startsWith('SELECT count() FROM groups')) return { results: [[state.groups.length]] }
      if (query.includes('FROM events WHERE $group_0 = {key}')) {
        return { results: query.startsWith('SELECT $group_0') ? [['acme', 'web', '', '', '', '2026-12-20T10:01:00Z']] : [[uuid(1), 'user-1', '2026-12-20T10:01:00Z']] }
      }
      if (query.includes('FROM events WHERE person_id IN {ids}')) return { results: ids.map((id) => [id, '2026-12-20T10:01:00Z']) }
      if (query.includes('FROM persons WHERE id IN {ids}')) return { results: ids.map((id, index) => [id, index]) }
      return query.includes('FROM groups WHERE index = {index} AND key IN {keys}') ? { results: keys.map((key, index) => [key, index]) } : undefined
    },
  })
  return {
    'GET /api/projects/:team/persons/': (request) => {
      const { query, params } = request
      const search = (query.get('search') ?? '').toLowerCase()
      const id = query.get('distinct_id')
      const filters = JSON.parse(query.get('properties') ?? '[]') as { type?: string; key?: string; value?: unknown }[]
      const found = state.persons.filter(
        ({ name, distinct_ids: ids, properties }) =>
          params.team === '1' &&
          (search === '' || name.includes(search) || ids.includes(search)) &&
          (id === null || ids.includes(id)) &&
          // Who is in a cohort is for its own tests to say.
          filters.every(({ type, key = '', value }) => type === 'cohort' || [value].flat().includes(properties[key])),
      )
      return cursorPage(request, inOrder(found, query.get('order_by'), (person, key) => (key === 'person_display_name' ? person.name : person.properties[key])), 25)
    },
    'POST /api/projects/:team/persons/batch_by_distinct_ids/': ({ body, params }) => {
      const owner = (id: string) => (params.team === '1' ? state.persons.find((item) => item.distinct_ids.includes(id)) : undefined)
      const found = (body.distinct_ids as string[]).flatMap((id) => (owner(id) ? [[id, owner(id)] as const] : []))
      return { results: Object.fromEntries(found), left_out: [] }
    },
    'POST /api/projects/:team/persons/bulk_delete/': ({ body }) => {
      const before = state.persons.length
      state.persons = state.persons.filter((item) => !(body.ids as string[]).includes(item.uuid))
      return Response.json({ persons_deleted: before - state.persons.length }, { status: 202 })
    },
    'GET /api/projects/:team/persons/:id/groups/': (request) =>
      person(request) && {
        results: [{ group_type_index: 0, group_key: 'globex/eu', name: 'Globex', last_seen: '2026-12-20T10:01:00Z' }],
      },
    'GET /api/projects/:team/persons/:id/': person,
    'DELETE /api/projects/:team/persons/:id/': (request) => {
      const gone = person(request)
      state.persons = state.persons.filter((item) => item !== gone)
      return Response.json({}, { status: 202 })
    },
    'POST /api/projects/:team/persons/:id/update_property/': (request) => {
      const found = person(request)
      found.properties = { ...found.properties, [String(request.body.key)]: request.body.value }
      return found
    },
    'POST /api/projects/:team/persons/:id/delete_property/': (request) => {
      const found = person(request)
      found.properties = without(found.properties, request.body.$unset)
      return found
    },
    'POST /api/projects/:team/persons/:id/split/': (request) => {
      const found = person(request)
      const { distinct_ids_to_split: ids, main_distinct_id: main } = request.body as { distinct_ids_to_split?: string[]; main_distinct_id?: string }
      found.distinct_ids = ids ? found.distinct_ids.filter((id) => !ids.includes(id)) : [main ?? found.distinct_ids[0] ?? '']
      return Response.json({ success: true }, { status: 201 })
    },
    'POST /api/projects/:team/persons/:id/merge/': (request) => {
      const found = person(request)
      const ids = request.body.ids as string[]
      const others = state.persons.filter((item) => ids.includes(item.uuid))
      found.distinct_ids = [...found.distinct_ids, ...others.flatMap((item) => item.distinct_ids)]
      state.persons = state.persons.filter((item) => !others.includes(item))
      return found
    },
    'GET /api/projects/:team/persons/:id/cohorts/': (request) => person(request) && { results: state.cohorts },
    'GET /api/projects/:team/groups/': (request) => {
      const search = (request.query.get('search') ?? '').toLowerCase()
      const index = Number(request.query.get('group_type_index'))
      const filters = JSON.parse(request.query.get('properties') ?? '[]') as { key: string; value?: unknown }[]
      const found = state.groups.filter(
        (item) => item.group_type_index === index && item.group_key.includes(search) && filters.every(({ key, value }) => [value].flat().includes(item.group_properties[key])),
      )
      return cursorPage(request, inOrder(found, request.query.get('order_by'), (group, key) => (key === 'key' ? group.group_key : group.group_properties[key])), 25)
    },
    'GET /api/projects/:team/groups/find/': group,
    'POST /api/projects/:team/groups/update_property/': (request) => {
      const found = group(request)
      found.group_properties = { ...found.group_properties, [String(request.body.key)]: request.body.value }
      return found
    },
    'POST /api/projects/:team/groups/delete_property/': (request) => {
      const found = group(request)
      found.group_properties = without(found.group_properties, request.body.$unset)
      return found
    },
    'PATCH /api/projects/:team/groups_types/update_metadata/': () => [],
  }
}
