import type { LiveEvent } from '@/features/events/api'

export const MINUTE = 60_000
/** Minutes that the page looks back. */
export const WINDOW = 30
/** Someone is there if they looked at a page in the last minutes. */
const ONLINE = 5

/** One page or screen that someone looked at. */
export interface LiveView {
  uuid: string
  time: number
  visitor: string
  path: string | null
  referrer: string | null
  device: string | null
  browser: string | null
  country: string | null
}

export type LiveRow = [
  uuid: string,
  time: string,
  visitor: string,
  path: string | null,
  referrer: string | null,
  device: string | null,
  browser: string | null,
  country: string | null,
]

/** In the order of `LiveRow`. */
export const LIVE_COLUMNS = `toString(uuid), timestamp, distinct_id, coalesce(properties.$pathname, properties.$screen_name), properties.$referring_domain, properties.$device_type, properties.$browser, properties.$geoip_country_code`

export const viewOfRow = ([uuid, time, visitor, path, referrer, device, browser, country]: LiveRow): LiveView => ({
  ...{ uuid, visitor, path, referrer, device, browser, country },
  time: Date.parse(time),
})

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null)

export function viewOfEvent({ uuid, event, distinct_id, timestamp, properties }: LiveEvent): LiveView | null {
  if (event !== '$pageview' && event !== '$screen') return null
  return {
    uuid,
    time: Date.parse(timestamp),
    visitor: distinct_id,
    path: text(properties.$pathname) ?? text(properties.$screen_name),
    referrer: text(properties.$referring_domain),
    device: text(properties.$device_type),
    browser: text(properties.$browser),
    country: text(properties.$geoip_country_code),
  }
}

/** The first minute that is still shown. */
const startOf = (now: number) => Math.floor(now / MINUTE) * MINUTE - (WINDOW - 1) * MINUTE

/** Each view once, without those that are too old. What is in `views` first wins. */
export function inWindow(views: readonly LiveView[], now: number): LiveView[] {
  const seen = new Set<string>()
  const start = startOf(now)
  // Clocks of other people can be ahead a little.
  return views.filter(({ uuid, time }) => time >= start && time <= now + MINUTE && !seen.has(uuid) && seen.add(uuid) !== undefined)
}

export interface Counted {
  value: string | null
  count: number
  /** Of all, 0 to 1. */
  share: number
}

export interface LiveSummary {
  online: number
  visitors: number
  views: number
  /** One for each minute, the oldest first. Someone counts as new in the first minute that they are seen in. */
  minutes: { time: number; fresh: number; back: number }[]
  pages: Counted[]
  referrers: Counted[]
  devices: Counted[]
  browsers: Counted[]
  countries: Counted[]
}

function counted(values: Iterable<string | null>, total?: number): Counted[] {
  const counts = new Map<string | null, number>()
  let all = 0
  for (const value of values) {
    counts.set(value, (counts.get(value) ?? 0) + 1)
    all += 1
  }
  return [...counts]
    .map(([value, count]) => ({ value, count, share: count / (total ?? all) }))
    .sort((a, b) => b.count - a.count || String(a.value).localeCompare(String(b.value)))
}

/** The first ones, and all others as one. */
export function withOther(items: readonly Counted[], most: number): Counted[] {
  if (items.length <= most) return [...items]
  const rest = items.slice(most - 1)
  const sum = (pick: (item: Counted) => number) => rest.reduce((total, item) => total + pick(item), 0)
  return [...items.slice(0, most - 1), { value: 'Other', count: sum(({ count }) => count), share: sum(({ share }) => share) }]
}

/** `views` are those of `inWindow`. */
export function summarise(views: readonly LiveView[], now: number, clean: (path: string) => string): LiveSummary {
  const start = startOf(now)
  const inOrder = views.toSorted((a, b) => a.time - b.time)
  // What someone uses and where they are is what they came with last.
  const visitors = new Map(inOrder.map((view) => [view.visitor, view]))
  const people = [...visitors.values()]
  const minutes = Array.from({ length: WINDOW }, (_, index) => ({ time: start + index * MINUTE, fresh: 0, back: 0 }))
  const known = new Set<string>()
  const counts = minutes.map(() => new Set<string>())
  for (const { time, visitor } of inOrder) {
    const at = Math.min(WINDOW - 1, Math.floor((time - start) / MINUTE))
    const minute = minutes[at]
    const here = counts[at]
    if (!minute || !here || here.has(visitor)) continue
    here.add(visitor)
    if (known.has(visitor)) minute.back += 1
    else minute.fresh += 1
    known.add(visitor)
  }
  return {
    online: people.filter(({ time }) => time > now - ONLINE * MINUTE).length,
    visitors: people.length,
    views: views.length,
    minutes,
    pages: counted(views.map(({ path }) => (path === null ? null : clean(path)))),
    referrers: counted(views.map(({ referrer }) => referrer ?? '$direct')),
    devices: counted(people.map(({ device }) => device)),
    browsers: counted(people.map(({ browser }) => browser)),
    countries: counted(people.map(({ country }) => country)),
  }
}
