import { fieldsOf, type Item, TYPE } from './events'

export interface Page {
  time: number
  windowId: string
  url: string
}

const HREF = /^(https?:|[a-z][\w+.-]*:\/\/)/i

/** Which page was open when. The recorder notes it with each full picture, and when the address changes. */
export function pagesOf(items: readonly Item[]): Page[] {
  const pages: Page[] = []
  for (const { windowId, event } of items) {
    if (event.type !== TYPE.Meta && event.type !== TYPE.Custom) continue
    const data = fieldsOf(event.data)
    const href = event.type === TYPE.Meta ? data.href : fieldsOf(data.payload).href
    if (typeof href !== 'string' || !HREF.test(href)) continue
    const last = pages.findLast((page) => page.windowId === windowId)
    if (last?.url !== href) pages.push({ time: event.timestamp, windowId, url: href })
  }
  return pages
}

/** The one at a time, or the first of the window. */
export function pageAt(pages: readonly Page[], windowId: string | null, time: number): string | null {
  const own = windowId === null ? pages : pages.filter((page) => page.windowId === windowId)
  return (own.findLast((page) => page.time <= time) ?? own[0])?.url ?? null
}

/** Addresses come from other people's pages: only those of the web are links. */
export const isWebAddress = (url: string) => /^https?:\/\//i.test(url)
