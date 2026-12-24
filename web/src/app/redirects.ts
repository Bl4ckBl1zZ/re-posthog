/**
 * An address of PostHog and the page that has its place here, both below `/project/<id>/`:
 * `['insights/:id/edit', 'insights/:id']`. `*` at the end stands for anything. One that is
 * written out wins, then the first that fits. Pages that exist come before all of these.
 */
export type Redirect = readonly [from: string, to: string]

/** The `redirects.ts` of every feature folder that has one. */
const found = import.meta.glob<{ redirects: readonly Redirect[] }>('../features/*/redirects.ts', { eager: true })
const isOpen = ([from]: Redirect) => from.endsWith('*')
const ALL = Object.values(found)
  .flatMap(({ redirects }) => redirects)
  .sort((a, b) => Number(isOpen(a)) - Number(isOpen(b)))

/**
 * The new address with the search of the old one. What the new address says itself wins:
 * `dashboard/1?tile=new` and `?tile=3&a=1` make `dashboard/1?tile=new&a=1`.
 * What stands behind `#` is kept too, unless the new address has its own.
 */
export function withOldSearch(target: string, old: string, oldHash = ''): string {
  const [, path = '', search = '', hash = ''] = /^([^?#]*)\??([^#]*)(.*)$/s.exec(target) ?? []
  const own = new URLSearchParams(search)
  // The rest stays as it was written, as pages read numbers and texts apart by it.
  const kept = old
    .replace(/^\?/, '')
    .split('&')
    .filter((part) => part !== '' && ![...new URLSearchParams(part).keys()].some((key) => own.has(key)))
  const all = [search, ...kept].filter((part) => part !== '').join('&')
  return `${path}${all === '' ? '' : `?${all}`}${hash || (oldHash && `#${oldHash}`)}`
}

export function findRedirect(path: string, table: readonly Redirect[] = ALL): string | undefined {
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
