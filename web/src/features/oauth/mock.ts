import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Authorization, ConnectedApp } from './api'

/** Tests can change what an app asks for: `oauth(world).authorization`. */
export const oauth = mockState((): { authorization: Authorization; apps: ConnectedApp[] } => ({
  authorization: {
    app: { name: 'Claude', uri: null, host: 'claude.ai' },
    redirect_uri: 'https://claude.ai/api/mcp/auth_callback',
    redirect_host: 'claude.ai',
    redirect_target: 'website',
    scopes: ['dashboard:read', 'insight:read', 'project:read', 'user:read', 'dashboard:write', 'insight:write'],
    basic_scopes: ['project:read', 'user:read'],
    organizations: [{ id: 'org-1', name: 'Acme' }],
    projects: [
      { id: 1, organization_id: 'org-1', name: 'Shop', environments: [{ id: 1, name: 'Production' }] },
      { id: 3, organization_id: 'org-1', name: 'Blog', environments: [{ id: 3, name: 'Production' }] },
    ],
    current_team: 1,
    problem: null,
  },
  apps: [
    {
      id: '0193a5a0-0000-7000-8000-000000000001',
      name: 'Claude',
      client_id: 'https://claude.ai/oauth/client.json',
      uri: null,
      redirect_uri: 'https://claude.ai/api/mcp/auth_callback',
      scopes: ['dashboard:write', 'insight:read'],
      scoped_teams: [1],
      scoped_organizations: null,
      default_team: 1,
      created_at: '2026-12-20T10:00:00Z',
      last_used_at: '2026-12-22T10:00:00Z',
    },
  ],
}))

export const mock: MockFeature = (world) => {
  const state = oauth(world)
  return {
    'GET /api/oauth/authorize/': ({ query }) => {
      if (query.get('client_id') !== 'app_1') throw fail(400, 'invalid_input', 'This app is not known here.', 'client_id')
      return state.authorization
    },
    'POST /api/oauth/authorize/': ({ body }) => {
      const { state: given = '' } = body.request as { state?: string }
      const answer = body.allow === true ? 'code=secret' : 'error=access_denied'
      return { url: `${state.authorization.redirect_uri}?${answer}&state=${encodeURIComponent(given)}` }
    },
    'GET /api/oauth/apps/': () => state.apps,
    'DELETE /api/oauth/apps/:id/': ({ params }) => {
      state.apps = state.apps.filter(({ id }) => id !== params.id)
    },
  }
}
