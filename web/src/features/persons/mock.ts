import { cursorPage, fail, type MockFeature, type MockRequest } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Group, Person, PersonCohort, Recording } from './api'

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
  recordings: [
    {
      id: 'recording-1',
      start_time: '2026-12-20T10:00:00Z',
      recording_duration: 83,
      active_seconds: 60,
      start_url: 'https://shop.example.com/cart',
      click_count: 12,
      console_error_count: 1,
    },
  ] as Recording[],
  flags: {
    'new-checkout': {
      value: 'test',
      evaluation: { reason: 'condition_match', condition_index: 0, description: 'Matched condition set 1' },
    },
    'old-menu': {
      value: false,
      evaluation: { reason: 'no_condition_match', condition_index: null, description: null },
    },
  },
}))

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
    EventsQuery: (query) =>
      query.personId === undefined && query.fixedProperties === undefined
        ? undefined
        : {
            results: [
              ['event-1', 'order placed', '2026-12-20T10:01:00Z', 'user-1', 'https://shop.example.com/cart', '{"amount":30}'],
            ],
          },
    HogQLQuery: ({ query }) =>
      typeof query === 'string' && query.includes('$group_0')
        ? { results: [[uuid(1), 'ada@example.com', null, 'user-1', '2026-12-20T10:01:00Z', 7]] }
        : undefined,
  })
  return {
    'GET /api/projects/:team/persons/': (request) => {
      const { query, params } = request
      const search = (query.get('search') ?? '').toLowerCase()
      const id = query.get('distinct_id')
      const filters = JSON.parse(query.get('properties') ?? '[]') as { key?: string; value?: unknown }[]
      const found = state.persons.filter(
        ({ name, distinct_ids: ids, properties }) =>
          params.team === '1' &&
          (search === '' || name.includes(search) || ids.includes(search)) &&
          (id === null || ids.includes(id)) &&
          filters.every(({ key = '', value }) => [value].flat().includes(properties[key])),
      )
      return cursorPage(request, found, 25)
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
      const ids = request.body.distinct_ids_to_split as string[]
      found.distinct_ids = found.distinct_ids.filter((id) => !ids.includes(id))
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
    'GET /api/projects/:team/session_recordings/': ({ query }) => ({
      results: query.get('person_id') === uuid(1) ? state.recordings : [],
      next: null,
    }),
    'GET /api/projects/:team/feature_flags/evaluation_reasons/': () => state.flags,
    'GET /api/projects/:team/groups/': (request) => {
      const search = (request.query.get('search') ?? '').toLowerCase()
      const index = Number(request.query.get('group_type_index'))
      return cursorPage(
        request,
        state.groups.filter((item) => item.group_type_index === index && item.group_key.includes(search)),
        25,
      )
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
