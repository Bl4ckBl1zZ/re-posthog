import type { SessionEvent } from '../api'
import type { ConsoleKind, EventKind, NetworkKind } from '../preferences'
import type { Remark } from '../remarks'
import { fieldsOf, type Item, TYPE } from './events'
import type { ConsoleLine, NetworkRequest } from './logs'
import type { Segment } from './segments'

interface Base {
  id: string
  /** Milliseconds. */
  time: number
}

/** One line of what happened, whatever it was. */
export type Entry = Base &
  (
    | { kind: 'event'; event: SessionEvent }
    | { kind: 'console'; line: ConsoleLine }
    | { kind: 'network'; request: NetworkRequest }
    | { kind: 'comment'; remark: Remark }
    | { kind: 'inactivity'; seconds: number }
    /** The tab went to the background, or came back. */
    | { kind: 'tab'; isHidden: boolean }
  )

export function eventKind(event: string): EventKind {
  if (event === '$pageview' || event === '$screen' || event === '$pageleave') return 'pageview'
  if (event === '$autocapture' || event === '$rageclick' || event === '$dead_click') return 'autocapture'
  if (event === '$exception') return 'exceptions'
  return event.startsWith('$') ? 'posthog' : 'custom'
}

/** By the names that browsers give to what has started a request. */
export function networkKind({ kind, url }: Pick<NetworkRequest, 'kind' | 'url'>): NetworkKind {
  if (kind === 'fetch' || kind === 'xmlhttprequest') return 'fetch'
  if (kind === 'navigation' || kind === 'document' || kind === 'iframe') return 'doc'
  if (kind === 'script') return 'js'
  const file = /\.(\w+)(?:[?#]|$)/.exec(url)?.[1]?.toLowerCase()
  if (kind === 'css' || (kind === 'link' && file === 'css')) return file === undefined || file === 'css' ? 'css' : 'img'
  if (kind === 'img' || kind === 'image' || kind === 'input') return 'img'
  if (file === 'js' || file === 'mjs') return 'js'
  return 'other'
}

const TABS: Record<string, boolean> = { 'window hidden': true, 'window visible': false }

/** When the page was in the background. The recorder notes it. */
export function tabEntries(items: readonly Item[]): Entry[] {
  return items.flatMap(({ event }, index): Entry[] => {
    if (event.type !== TYPE.Custom) return []
    const isHidden = TABS[String(fieldsOf(event.data).tag)]
    return isHidden === undefined ? [] : [{ kind: 'tab', id: `tab-${index}`, time: event.timestamp, isHidden }]
  })
}

/** Shorter breaks are not worth a line. */
const LONG = 5000

export const pauseEntries = (segments: readonly Segment[]): Entry[] =>
  segments
    .filter(({ isActive, start, end }) => !isActive && end - start > LONG)
    .map(({ start, end }) => ({ kind: 'inactivity', id: `pause-${start}`, time: start, seconds: (end - start) / 1000 }))

export interface Sources {
  events: readonly SessionEvent[]
  lines: readonly ConsoleLine[]
  requests: readonly NetworkRequest[]
  remarks: readonly Remark[]
  tabs: readonly Entry[]
  pauses: readonly Entry[]
}

export interface Choice {
  events: readonly EventKind[]
  console: readonly ConsoleKind[]
  network: readonly NetworkKind[]
  comments: boolean
}

export function textOf(entry: Entry): string {
  switch (entry.kind) {
    case 'event':
      return `${entry.event.event} ${entry.event.primary ?? ''} ${entry.event.text} ${entry.event.url}`
    case 'console':
      return entry.line.text
    case 'network':
      return `${entry.request.method} ${entry.request.url} ${entry.request.status ?? ''}`
    case 'comment':
      return `${entry.remark.author} ${entry.remark.text}`
    default:
      return ''
  }
}

/** What was chosen, in the order of time. A search leaves out what has no text. */
export function toEntries(sources: Sources, choice: Choice, search: string): Entry[] {
  const all: Entry[] = [
    ...sources.events
      .filter(({ event }) => choice.events.includes(eventKind(event)))
      .map((event): Entry => ({ kind: 'event', id: `event-${event.uuid}`, time: event.time, event })),
    ...sources.lines
      .filter(({ level }) => choice.console.includes(level))
      .map((line): Entry => ({ kind: 'console', id: `console-${line.id}`, time: line.time, line })),
    ...sources.requests
      .filter((request) => choice.network.includes(networkKind(request)))
      .map((request): Entry => ({ kind: 'network', id: `network-${request.id}`, time: request.time, request })),
    ...(choice.comments
      ? sources.remarks.flatMap((remark): Entry[] =>
          remark.time === null ? [] : [{ kind: 'comment', id: `comment-${remark.id}`, time: remark.time, remark }],
        )
      : []),
    ...sources.tabs,
    ...sources.pauses,
  ]
  const text = search.trim().toLowerCase()
  const found = text === '' ? all : all.filter((entry) => textOf(entry).toLowerCase().includes(text))
  return found.sort((a, b) => a.time - b.time)
}
