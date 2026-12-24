import type { Properties } from './api'

/** What the server uses for a project without a choice of its own. */
const USUAL_NAMES = ['email', 'Email', 'name', 'Name', 'username', 'Username', 'UserName']

/** The first property of `keys` that says who it is. The server finds names in the same way. */
export function nameOf(properties: Properties | undefined, keys?: readonly string[]): string | null {
  for (const key of keys && keys.length > 0 ? keys : USUAL_NAMES) {
    const value = properties?.[key]
    if (typeof value === 'number') return String(value)
    if (typeof value === 'string' && value.trim() !== '') return value
  }
  return null
}

const isEmail = (id: string) => /.+@.+\..+/.test(id)
/** Made by an SDK: like a UUID, and mostly longer. */
const isMade = (id: string) => /^(?:[a-f\d]+-){4}[a-f\d]+$/i.test(id)
const rank = (id: string) => (isEmail(id) ? 2 : isMade(id) ? 0 : 1)

/** The ID that says the most to people: an address, then one of the app, then one that an SDK has made. */
export const bestId = (ids: readonly string[]): string | undefined => ids.toSorted((a, b) => rank(b) - rank(a))[0]
