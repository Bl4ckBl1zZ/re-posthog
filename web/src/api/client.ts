import createClient from 'openapi-fetch'

import type { paths } from './schema'

/** Typed client for our own server. Regenerate types with `tools/generate-api`. */
export const api = createClient<paths>({
  baseUrl: window.location.origin,
  // Looked up per call, so tests can replace it.
  fetch: (request) => globalThis.fetch(request),
})
