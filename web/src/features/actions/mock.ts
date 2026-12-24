import type { Reference } from '@/features/definitions/api'
import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Action } from './api'

const ROBIN = { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Robin Example', email: 'robin@example.com' }
const ALEX = { id: 2, uuid: '0195aaaa-0000-7000-8000-000000000002', first_name: 'Alex Sample', email: 'alex@example.com' }

const action = (id: number, name: string, steps: Action['steps']): Action => ({
  id,
  name,
  description: '',
  tags: [],
  steps,
  created_at: '2026-11-02T09:00:00Z',
  updated_at: '2026-11-02T09:00:00Z',
  created_by: ROBIN,
  deleted: false,
  pinned_at: null,
})

export const actions = mockState(() => ({
  items: [
    action(31, 'Checkout started', [
      { event: '$pageview', url: '/checkout', url_matching: 'contains' },
      { event: '$autocapture', text: 'Buy now', text_matching: 'exact', selector: 'form > button' },
    ]),
    { ...action(32, 'Signed up', [{ event: 'signed up' }]), tags: ['growth'], created_by: ALEX },
  ],
  /** What uses the action 31. */
  references: [
    { type: 'insight', id: '7', name: 'Checkout funnel', short_id: 'chk1', team_id: 1, created_by: ROBIN, created_at: '2026-11-03T09:00:00Z' },
    { type: 'destination', id: '0195dddd-0000-7000-8000-000000000001', name: 'Checkout to Slack', short_id: null, team_id: 1, created_by: null, created_at: '2026-11-04T09:00:00Z' },
  ] as Reference[],
}))

export const mock: MockFeature = (world) => {
  const state = actions(world)
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === Number(id))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const checkName = (name: unknown, id: number | null) => {
    if (name === '') throw fail(400, 'invalid_input', 'Must have 1 to 400 characters.', 'name')
    if (state.items.some((item) => item.name === name && item.id !== id && !item.deleted)) {
      throw fail(400, 'unique', 'This project already has an action with this name.', 'name')
    }
  }
  const add = (values: Partial<Action>) => {
    const item = { ...action(100 + state.items.length, '', []), ...values }
    state.items.push(item)
    return Response.json(item, { status: 201 })
  }
  return {
    'GET /api/projects/:team/actions/': ({ query }) => {
      const search = (query.get('search') ?? '').toLowerCase()
      return page(state.items.filter((item) => !item.deleted && item.name.toLowerCase().includes(search)))
    },
    'POST /api/projects/:team/actions/': ({ body }) => {
      checkName(body.name, null)
      return add(body)
    },
    'POST /api/projects/:team/actions/preview/': () => ({
      count: 1204,
      results: [
        {
          uuid: '0195eeee-0000-7000-8000-000000000001',
          event: '$autocapture',
          distinct_id: 'user-1',
          person_id: '0195cccc-0000-7000-8000-000000000001',
          library: 'web',
          timestamp: '2026-12-01T08:58:00Z',
          url: 'https://shop.example.com/checkout',
          text: 'Buy now',
        },
      ],
    }),
    'GET /api/projects/:team/actions/:id/references/': ({ params }) => ({ results: params.id === '31' ? state.references : [] }),
    'GET /api/projects/:team/actions/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/actions/:id/': ({ params, body }) => {
      const item = find(params.id)
      if ('name' in body) checkName(body.name, item.id)
      return Object.assign(item, body)
    },
  }
}
