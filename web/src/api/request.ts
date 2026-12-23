/** An error answer of our API. `detail` is written for people. */
export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    readonly detail: string,
    /** The input field that caused the error. */
    readonly attr: string | null = null,
    /** Seconds after which the server wants to be asked again. */
    readonly retryAfter: number | null = null,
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
  headers?: Record<string, string>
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
    Number(response.headers.get('Retry-After')) || null,
  )
}

type SignInAgain = () => Promise<void> | null
let signInAgain: SignInAgain = () => null

/**
 * What to do when the session has ended. The handler returns a promise that ends once someone
 * has signed in again, or null if nobody was signed in.
 */
export function onSessionEnd(handler: SignInAgain) {
  signInAgain = handler
}

/** The promise, or an error as soon as nobody waits for the answer any more. */
function unlessAborted(promise: Promise<void>, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const stop = () => reject(new DOMException('Aborted', 'AbortError'))
    if (signal.aborted) stop()
    signal.addEventListener('abort', stop, { once: true })
    promise.then(resolve, reject)
  })
}

/**
 * Every request of the app goes through here. Throws an {@link ApiError} for each answer that is
 * not 2xx. When the session has ended it waits until the person has signed in again, and then
 * sends the same request once more, so nothing that was typed is lost.
 */
export async function sendRequest(request: Request): Promise<Response> {
  for (;;) {
    let response: Response
    try {
      // Looked up per call, so tests can replace it.
      response = await globalThis.fetch(request.clone())
    } catch (error) {
      if (request.signal.aborted) throw error
      throw new ApiError(0, 'network', 'The server cannot be reached. Check your connection.')
    }
    if (response.ok) return response
    // Signing in answers 401 too, for a second factor that is missing or expired.
    const isLogin = /^\/api\/log(in|out)\//.test(new URL(request.url).pathname)
    const again = response.status === 401 && !isLogin ? signInAgain() : null
    if (!again) throw await toError(response)
    await unlessAborted(again, request.signal)
  }
}

export function send(method: string, path: string, options: RequestOptions = {}): Promise<Response> {
  const headers = { ...options.headers, ...(options.body !== undefined && { 'Content-Type': 'application/json' }) }
  return sendRequest(
    new Request(toUrl(path, options.query), {
      method,
      headers,
      credentials: 'same-origin',
      body: options.body === undefined ? null : JSON.stringify(options.body),
      signal: options.signal ?? null,
    }),
  )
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
