import { queryOptions } from '@tanstack/react-query'

import { request } from '@/api/request'

/** What the app put into the address, passed on as it is. */
export interface AuthorizeRequest {
  client_id: string
  redirect_uri?: string
  response_type?: string
  code_challenge?: string
  code_challenge_method?: string
  scope?: string
  state?: string
  resource?: string
}

export interface Environment {
  id: number
  name: string
}

export interface Project {
  id: number
  organization_id: string
  name: string
  environments: Environment[]
}

export interface Authorization {
  app: {
    name: string
    uri: string | null
    /** The site with the document of the app. Null: it registered itself. */
    host: string | null
  }
  redirect_uri: string
  redirect_host: string
  redirect_target: 'website' | 'computer' | 'app'
  scopes: string[]
  /** Every app gets these. */
  basic_scopes: string[]
  organizations: { id: string; name: string }[]
  projects: Project[]
  current_team: number | null
  /** Why the app cannot be connected. */
  problem: string | null
}

export interface Decision {
  allow: boolean
  scopes?: string[]
  scoped_teams?: number[]
  scoped_organizations?: string[]
  default_team?: number | null
}

export interface ConnectedApp {
  id: string
  name: string
  client_id: string
  uri: string | null
  redirect_uri: string
  scopes: string[]
  /** Null: no limit. */
  scoped_teams: number[] | null
  scoped_organizations: string[] | null
  default_team: number | null
  created_at: string
  last_used_at: string | null
}

const FIELDS = [
  'client_id',
  'redirect_uri',
  'response_type',
  'code_challenge',
  'code_challenge_method',
  'scope',
  'state',
  'resource',
] as const

const PATH = '/oauth/authorize'

/**
 * The request of the app. `search` is what the router made of the address. It reads a value that
 * looks like JSON, and the app would get back another `state` than it sent, so the address
 * itself counts where there is one.
 */
export function readRequest(search: Record<string, unknown>): AuthorizeRequest {
  const isHere = window.location.pathname.replace(/\/$/, '') === PATH
  const address = new URLSearchParams(isHere ? window.location.search : '')
  const found: AuthorizeRequest = { client_id: '' }
  for (const field of FIELDS) {
    const value = search[field]
    const known = value === undefined || typeof value === 'string' ? value : JSON.stringify(value)
    const text = address.get(field) ?? known
    if (text !== undefined) found[field] = text
  }
  return found
}

export const authorizationQuery = (asked: AuthorizeRequest) =>
  queryOptions({
    queryKey: ['oauth-authorization', asked],
    queryFn: ({ signal }) => request<Authorization>('GET', '/api/oauth/authorize/', { query: { ...asked }, signal }),
    // The choices on the page must not change while someone reads it.
    staleTime: Infinity,
    retry: false,
  })

export const decide = (asked: AuthorizeRequest, decision: Decision) =>
  request<{ url: string }>('POST', '/api/oauth/authorize/', { body: { request: asked, ...decision } })

/** An object, so that tests can see where the browser would go. */
export const browser = { leaveTo: (url: string) => window.location.assign(url) }

export const appsQuery = queryOptions({
  queryKey: ['connected-apps'],
  queryFn: ({ signal }) => request<ConnectedApp[]>('GET', '/api/oauth/apps/', { signal }),
})

export const disconnectApp = (id: string) => request<undefined>('DELETE', `/api/oauth/apps/${id}/`)
