/** An error answer of our API. `detail` is written for people. */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly detail: string,
    /** The input field that caused the error. */
    readonly attr: string | null = null,
  ) {
    super(detail)
    this.name = 'ApiError'
  }
}

/** A page of a list, as in PostHog. */
export interface Page<T> {
  count: number
  next: string | null
  previous: string | null
  results: T[]
}

type Query = Record<string, string | number | boolean | null | undefined>

export interface RequestOptions {
  body?: unknown
  query?: Query
  signal?: AbortSignal
}

function toUrl(path: string, query: Query = {}): string {
  const url = new URL(path, window.location.origin)
  for (const [key, value] of Object.entries(query)) {
    if (value !== null && value !== undefined && value !== '') url.searchParams.set(key, String(value))
  }
  return url.href
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value !== '' ? value : undefined
}

async function toError(response: Response): Promise<ApiError> {
  const body = (await response.json().catch(() => ({}))) as Record<string, unknown>
  const fallback =
    response.status >= 500 ? 'The server had a problem. Try again in a moment.' : 'The request failed.'
  return new ApiError(
    response.status,
    text(body.code) ?? 'error',
    text(body.detail) ?? fallback,
    text(body.attr) ?? null,
  )
}

/** Sends a request and throws an {@link ApiError} for every answer that is not 2xx. */
export async function send(method: string, path: string, options: RequestOptions = {}): Promise<Response> {
  const headers = new Headers({ Accept: 'application/json' })
  if (options.body !== undefined) headers.set('Content-Type', 'application/json')
  let response: Response
  try {
    response = await globalThis.fetch(
      new Request(toUrl(path, options.query), {
        method,
        headers,
        credentials: 'same-origin',
        body: options.body === undefined ? null : JSON.stringify(options.body),
        signal: options.signal ?? null,
      }),
    )
  } catch (error) {
    if (options.signal?.aborted) throw error
    throw new ApiError(0, 'network', 'The server cannot be reached. Check your connection.')
  }
  if (!response.ok) throw await toError(response)
  return response
}

/**
 * Typed by hand until an endpoint is in the OpenAPI document. Only `api.ts` files call
 * this, so moving a call to the generated client changes one function body.
 */
export async function request<T>(method: string, path: string, options?: RequestOptions): Promise<T> {
  const response = await send(method, path, options)
  if (response.status === 204) return undefined as T
  const body = await response.text()
  return (body === '' ? undefined : JSON.parse(body)) as T
}

/** Settings, token and keys of one environment. */
export const environmentPath = (teamId: number, rest = '') => `/api/environments/${teamId}/${rest}`

/** All data of a project hangs below this path. `teamId` is the id in the page address. */
export const projectPath = (teamId: number, rest = '') => `/api/projects/${teamId}/${rest}`
