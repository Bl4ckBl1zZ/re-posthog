import { redirects as events } from '@/features/events/redirects'
import { redirects as settings } from '@/features/settings/redirects'

/**
 * An address of PostHog and the page that has its place here, both below `/project/<id>/`:
 * `['insights/:id/edit', 'insights/:id']`. `*` at the end stands for anything. The first that fits
 * wins, and pages that exist come before all of these.
 */
export type Redirect = readonly [from: string, to: string]

const ALL: readonly Redirect[] = [...events, ...settings]

export function findRedirect(path: string, table = ALL): string | undefined {
  const parts = path.replace(/\/$/, '').split('/')
  for (const [from, to] of table) {
    const names = new Map<string, string>()
    const pattern = from.split('/')
    const open = from.endsWith('*')
    if (open ? parts.length < pattern.length : parts.length !== pattern.length) continue
    const fits = pattern.every((want, index) => {
      const part = parts[index] ?? ''
      if (want.startsWith(':')) return names.set(want, encodeURIComponent(part)) && part !== ''
      return want.endsWith('*') ? part.startsWith(want.slice(0, -1)) : want === part
    })
    if (fits) return to.replace(/:\w+/g, (name) => names.get(name) ?? '')
  }
  return undefined
}
