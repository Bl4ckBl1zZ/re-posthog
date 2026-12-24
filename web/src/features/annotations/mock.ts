import { cursorPage, fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Annotation } from './api'

const note = (id: number, content: string, more: Partial<Annotation> = {}): Annotation => ({
  id,
  content,
  date_marker: '2026-12-10T09:30:15Z',
  scope: 'project',
  dashboard_item: null,
  insight_short_id: null,
  insight_name: null,
  dashboard_id: null,
  dashboard_name: null,
  emoji: null,
  hidden_in_user_interface: false,
  created_by: { first_name: 'Robin', email: 'robin@example.com' },
  created_at: '2026-12-10T10:00:00Z',
  ...more,
})

export const annotations = mockState(() => ({
  items: [
    note(1, 'Version 2 released'),
    note(2, 'Winter sale', { scope: 'organization' }),
    note(3, 'New question in the form', { scope: 'dashboard_item', dashboard_item: 99, insight_short_id: 'abc123', insight_name: 'Sign-ups' }),
  ],
  deleted: [] as Annotation[],
}))

export const mock: MockFeature = (world) => {
  const state = annotations(world)
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === Number(id))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  return {
    'GET /api/projects/:team/annotations/': (request) => {
      const search = (request.query.get('search') ?? '').toLowerCase()
      const scope = request.query.get('scope')
      const found = state.items.filter(
        (item) => item.content.toLowerCase().includes(search) && (scope === null || item.scope === scope),
      )
      return cursorPage(request, request.params.team === '1' ? found : [], 100)
    },
    'POST /api/projects/:team/annotations/': ({ body }) => {
      const created = note(state.items.length + state.deleted.length + 1, '', body)
      state.items.unshift(created)
      return Response.json(created, { status: 201 })
    },
    'GET /api/projects/:team/annotations/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/annotations/:id/': ({ params, body }) => {
      const gone = state.deleted.find(({ id }) => id === Number(params.id))
      if (gone && body.deleted === false) {
        state.deleted = state.deleted.filter((item) => item !== gone)
        state.items.push(gone)
        return gone
      }
      return Object.assign(find(params.id), body)
    },
    'DELETE /api/projects/:team/annotations/:id/': ({ params }) => {
      const gone = find(params.id)
      state.items = state.items.filter((item) => item !== gone)
      state.deleted.push(gone)
    },
  }
}
