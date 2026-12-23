import createClient, { defaultPathSerializer } from 'openapi-fetch'

import { sendRequest } from './request'
import type { paths } from './schema'

/**
 * Typed client for our own server. Regenerate types with `tools/generate-api`. A call fails with an
 * `ApiError` for every answer that is not 2xx, as `request` does. Take the data out with `unwrap`.
 */
export const api = createClient<paths>({
  // The browser tests load the fakes, and with them this file, outside a browser.
  baseUrl: typeof window === 'undefined' ? '' : window.location.origin,
  fetch: sendRequest,
  // `@me` needs no escaping, and is easier to find in logs like this.
  pathSerializer: (path, params) => defaultPathSerializer(path, params).replaceAll('%40', '@'),
})

/** `unwrap(api.GET('/_health'))` is the data itself. An answer without a body gives `undefined`. */
export async function unwrap<Data>(call: Promise<{ data?: Data }>): Promise<Data> {
  return (await call).data as Data
}
