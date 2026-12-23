import type { World } from './world'

/**
 * A small fake of the server, for Vitest and Playwright. It never gets into the built app.
 * Each feature describes its endpoints in `features/<name>/mock.ts`.
 */
export interface MockRequest {
  /** Values of the `:name` parts of the path. */
  params: Record<string, string>
  query: URLSearchParams
  url: URL
  headers: Headers
  /** The parsed JSON body, or an empty object. */
  body: Record<string, unknown>
}

type Method = 'GET' | 'POST' | 'PATCH' | 'PUT' | 'DELETE'
/** Returns a value to send as JSON, nothing for 204, or a whole `Response`. Throw `fail(...)`. */
export type MockHandlers = Record<`${Method} /${string}`, (request: MockRequest) => unknown>
export type MockFeature = (world: World) => MockHandlers

/** An error in the format of our API. */
export function fail(status: number, code: string, detail: string, attr: string | null = null): Response {
  const type = status === 400 ? 'validation_error' : 'invalid_request'
  return Response.json({ type, code, detail, attr }, { status })
}

export function page<T>(results: T[]) {
  return { count: results.length, next: null, previous: null, results }
}

/** A list that comes in parts of `size`, with the address of the next part, as the server does it. */
export function cursorPage<T>({ url, query }: MockRequest, results: T[], size: number) {
  const start = Number(query.get('cursor') ?? 0)
  const next = new URL(url)
  next.searchParams.set('cursor', String(start + size))
  return {
    count: results.length,
    next: start + size < results.length ? next.href : null,
    previous: null,
    results: results.slice(start, start + size),
  }
}

/** Sends each value as one server-sent event. Ends the stream when the generator ends. */
export function eventStream(messages: AsyncIterable<unknown>): Response {
  const iterator = messages[Symbol.asyncIterator]()
  const encoder = new TextEncoder()
  const body = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const next = await iterator.next()
      if (next.done) controller.close()
      else controller.enqueue(encoder.encode(`data: ${JSON.stringify(next.value)}\n\n`))
    },
    async cancel() {
      await iterator.return?.()
    },
  })
  return new Response(body, { headers: { 'Content-Type': 'text/event-stream' } })
}

interface Route {
  method: string
  pattern: RegExp
  names: string[]
  handle: (request: MockRequest) => unknown
}

function toRoute(key: string, handle: Route['handle']): Route {
  const [method = '', path = ''] = key.split(' ')
  const names: string[] = []
  const pattern = path.replace(/:(\w+)/g, (_, name: string) => {
    names.push(name)
    return '([^/]+)'
  })
  return { method, pattern: new RegExp(`^${pattern.replace(/\/$/, '')}/?$`), names, handle }
}

export type MockServer = (request: Request) => Promise<Response>

/**
 * The first handler that fits wins, and `persons/values/` comes before `persons/:id/`. An unknown path
 * answers 404 and says so in the log.
 */
export function createMockServer(world: World, features: MockFeature[]): MockServer {
  const routes = features.flatMap((feature) =>
    Object.entries(feature(world)).map(([key, handle]) => toRoute(key, handle)),
  ).sort((a, b) => a.names.length - b.names.length)
  return async (request) => {
    const url = new URL(request.url)
    const text = await request.text()
    const body = text === '' ? {} : (JSON.parse(text) as Record<string, unknown>)
    world.requests.push({ method: request.method, path: url.pathname, query: url.search, body })
    const early = await world.intercept?.({ method: request.method, path: url.pathname })
    if (early) return early
    for (const { method, pattern, names, handle } of routes) {
      const match = method === request.method ? pattern.exec(url.pathname) : null
      if (!match) continue
      const params = Object.fromEntries(names.map((name, index) => [name, decodeURIComponent(match[index + 1] ?? '')]))
      const isPublic = /^\/(api\/(login|logout|signup|reset|shared|shared_recordings)|_preflight|_health)\b/.test(url.pathname)
      if (!isPublic && !world.signedIn) {
        return fail(401, 'not_authenticated', 'Authentication credentials were not provided.')
      }
      try {
        const result = await handle({ params, query: url.searchParams, url, headers: request.headers, body })
        if (result instanceof Response) return result
        return result === undefined ? new Response(null, { status: 204 }) : Response.json(result)
      } catch (error) {
        if (error instanceof Response) return error
        throw error
      }
    }
    console.error(`No mock for ${request.method} ${url.pathname}`)
    return fail(404, 'not_found', 'Not found.')
  }
}
