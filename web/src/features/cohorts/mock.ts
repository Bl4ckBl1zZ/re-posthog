import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Cohort, Member } from './api'

const cohort = (id: number, name: string, rest: Partial<Cohort> = {}): Cohort => ({
  id,
  name,
  description: '',
  is_static: false,
  filters: {
    properties: {
      type: 'OR',
      values: [{ type: 'AND', values: [{ type: 'person', key: 'plan', operator: 'exact', value: ['business'] }] }],
    },
  },
  query: null,
  deleted: false,
  created_by: { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Robin Example', email: 'robin@example.com' },
  created_at: '2026-11-02T09:00:00Z',
  is_calculating: false,
  last_calculation: '2026-12-01T09:00:00Z',
  errors_calculating: 0,
  last_error_message: null,
  warning: null,
  count: 2,
  last_import_total_count: null,
  last_import_unmatched_count: null,
  ...rest,
})

const member = (number: number, name: string, plan: string): Member => ({
  id: `0195cccc-0000-7000-8000-00000000000${number}`,
  name,
  distinct_ids: [`user-${number}`],
  properties: { email: name, plan },
  created_at: '2026-10-05T12:00:00Z',
})

export const cohorts = mockState(() => ({
  items: [
    cohort(11, 'Paying customers', { description: 'On a business plan' }),
    cohort(12, 'Trial users', {
      count: 1204,
      filters: {
        properties: {
          type: 'OR',
          values: [
            {
              type: 'AND',
              values: [
                {
                  type: 'behavioral',
                  value: 'performed_event_multiple',
                  key: 'product viewed',
                  event_type: 'events',
                  operator: 'gte',
                  operator_value: 3,
                  time_value: '30',
                  time_interval: 'day',
                },
                { type: 'cohort', key: 'id', value: 11, negation: true },
              ],
            },
            {
              type: 'AND',
              values: [
                {
                  type: 'behavioral',
                  value: 'stopped_performing_event',
                  key: 32,
                  event_type: 'actions',
                  time_value: 30,
                  time_interval: 'day',
                  seq_time_value: 7,
                  seq_time_interval: 'day',
                },
              ],
            },
          ],
        },
      },
    }),
    cohort(13, 'Beta testers', { is_static: true, filters: {} }),
  ],
  members: [member(1, 'ada@example.com', 'business'), member(2, 'grace@example.com', 'team')],
}))

export const mock: MockFeature = (world) => {
  const state = cohorts(world)
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === Number(id))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const none = { results: [], total: 0 }
  const add = (values: Partial<Cohort>) => {
    const item = cohort(100 + state.items.length, '', values)
    state.items.push(item)
    return Response.json(item, { status: 201 })
  }
  const imported = (csv: unknown) => {
    const rows = String(csv).split('\n').filter((row) => row !== '')
    return { last_import_total_count: rows.length, last_import_unmatched_count: 1 }
  }
  return {
    'GET /api/projects/:team/cohorts/': ({ query }) => {
      const search = (query.get('search') ?? '').toLowerCase()
      return page(state.items.filter((item) => !item.deleted && item.name.toLowerCase().includes(search)))
    },
    'POST /api/projects/:team/cohorts/': ({ body: { csv, _create_static_person_ids: _, ...body } }) => {
      if (body.name === '') throw fail(400, 'invalid_input', 'Must have 1 to 400 characters.', 'name')
      return add({ filters: {}, ...body, ...(csv !== undefined && imported(csv)) })
    },
    'GET /api/projects/:team/cohorts/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/cohorts/:id/': ({ params, body: { csv, query, filters_override: _, ...body } }) => {
      const item = find(params.id)
      if (body.deleted === true && item.id === 11) {
        throw fail(400, 'invalid_input', "The cohort is used by cohorts 'Trial users'.", 'deleted')
      }
      if (query && !item.is_static) throw fail(400, 'invalid_input', 'Persons can only be added to a static cohort.', 'query')
      return Object.assign(item, body, csv !== undefined && imported(csv))
    },
    'GET /api/projects/:team/cohorts/:id/persons/': ({ query }) => {
      const asked = query.get('person_ids')?.split(',')
      return page(state.members.filter(({ id }) => asked === undefined || asked.includes(id)))
    },
    'PATCH /api/projects/:team/cohorts/:id/add_persons_to_static_cohort/': ({ params, body }) => {
      for (const id of body.person_ids as string[]) state.members.push({ ...member(9, `person ${id.slice(-1)}`, 'free'), id })
      return find(params.id)
    },
    'GET /api/projects/:team/cohorts/:id/calculation_history/': () =>
      page([
        { id: 2, finished_at: '2026-12-01T09:00:00Z', duration_ms: 1840, count: 2, error_message: null },
        { id: 1, finished_at: '2026-12-01T08:00:00Z', duration_ms: 60_000, count: null, error_message: 'It took too long.' },
      ]),
    'GET /api/projects/:team/cohorts/:id/used_in/': ({ params }) => ({
      feature_flags: none,
      experiments: none,
      insights: none,
      test_account_filters: none,
      cohorts: params.id === '11' ? { results: [{ id: 12, name: 'Trial users', short_id: null }], total: 1 } : none,
    }),
    'POST /api/projects/:team/cohorts/:id/recalculate/': ({ params }) => find(params.id),
    'POST /api/projects/:team/cohorts/:id/duplicate_as_static_cohort/': ({ params }) =>
      add({ name: `${find(params.id).name} (static copy)`, is_static: true, filters: {} }),
    'PATCH /api/projects/:team/cohorts/:id/remove_person_from_static_cohort/': ({ params, body }) => {
      state.members = state.members.filter(({ id }) => id !== body.person_id)
      return find(params.id)
    },
  }
}
