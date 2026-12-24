import { useVirtualizer } from '@tanstack/react-virtual'
import { useMemo, useRef, useState } from 'react'

import { Badge } from '@/components/badge'
import { Input } from '@/components/field'
import { EmptyState } from '@/components/states'
import { cx } from '@/lib/cx'

import { formatClock, shortUrl } from '../format'
import { type NetworkKind } from '../preferences'
import { networkKind } from './entries'
import { RequestDetails } from './inspector'
import type { NetworkRequest } from './logs'
import { BEFORE } from './timeline'

const COLOURS: Record<NetworkKind, string> = {
  fetch: 'bg-accent',
  doc: 'bg-success',
  js: 'bg-warning',
  css: 'bg-danger',
  img: 'bg-muted',
  other: 'bg-solid',
}

const size = (bytes: number | null) =>
  bytes === null ? '' : bytes < 1000 ? `${bytes} B` : bytes < 1_000_000 ? `${Math.round(bytes / 1000)} kB` : `${(bytes / 1_000_000).toFixed(1)} MB`

/** A page and all that it has asked for until the next one. The bars of one page have the same scale. */
export function toPages(requests: readonly NetworkRequest[]) {
  const pages: { start: number; end: number; url: string | null; requests: NetworkRequest[] }[] = []
  for (const request of requests) {
    const isPage = networkKind(request) === 'doc'
    const last = pages.at(-1)
    const end = request.time + (request.duration ?? 0)
    if (!last || (isPage && last.requests.length > 0)) pages.push({ start: request.time, end, url: isPage ? request.url : null, requests: [request] })
    else {
      last.requests.push(request)
      last.end = Math.max(last.end, end)
    }
  }
  return pages
}

interface WaterfallProps {
  requests: readonly NetworkRequest[]
  start: number
  time: number
  isComplete: boolean
  onSeek: (time: number) => void
}

/** When each request began, and how long it took. */
export function Waterfall({ requests, start, time, isComplete, onSeek }: WaterfallProps) {
  const [search, setSearch] = useState('')
  const [open, setOpen] = useState<number | null>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    return toPages(requests).flatMap((page) => {
      const found = page.requests.filter(({ url, method, status }) => `${method} ${url} ${status ?? ''}`.toLowerCase().includes(text))
      return found.map((request, index) => ({ page, request, isFirst: index === 0 }))
    })
  }, [requests, search])
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 29,
    overscan: 10,
    getItemKey: (index) => rows[index]?.request.id ?? index,
  })
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-col gap-1 border-b border-line p-2">
        <Input type="search" aria-label="Search in requests" placeholder="Search…" value={search} onValueChange={setSearch} />
        {!isComplete && <p className="text-xs text-muted">Only of what is loaded so far.</p>}
      </div>
      {rows.length === 0 ? (
        <EmptyState title={requests.length === 0 ? 'No requests were recorded' : 'Nothing found'} />
      ) : (
        <div ref={scroller} role="region" aria-label="Requests" tabIndex={0} className="min-h-0 flex-1 overflow-auto">
          <ol className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((item) => {
              const row = rows[item.index]
              if (!row) return null
              const { page, request, isFirst } = row
              const length = Math.max(1, page.end - page.start)
              const isFailed = request.status !== null && request.status >= 400
              const isOpen = open === request.id
              return (
                <li
                  key={item.key}
                  ref={virtualizer.measureElement}
                  data-index={item.index}
                  className={cx('absolute inset-x-0 top-0 border-b border-line', request.time <= time && time <= request.time + 1000 && 'bg-accent-soft')}
                  style={{ transform: `translateY(${item.start}px)` }}
                >

                    {isFirst && (
                      <button
                        type="button"
                        onClick={() => onSeek(page.start - BEFORE)}
                        className="flex w-full items-center gap-2 bg-sunken px-2 py-1 text-left text-xs text-muted hover:text-text"
                      >
                        <span className="tabular-nums">{formatClock((page.start - start) / 1000)}</span>
                        <span className="min-w-0 truncate">{page.url ? shortUrl(page.url) : 'Before the first page'}</span>
                        <span className="flex-1" />
                        <span className="shrink-0">{Math.round(length)} ms</span>
                      </button>
                    )}
                    <button
                      type="button"
                      aria-expanded={isOpen}
                      onClick={() => setOpen(isOpen ? null : request.id)}
                      className="grid h-7 w-full grid-cols-[minmax(0,2fr)_3rem_4rem_minmax(0,3fr)] items-center gap-2 px-2 text-left text-xs outline-offset-[-2px] hover:bg-sunken/60"
                    >
                      <span className="truncate font-mono" title={request.url}>
                        {request.method !== 'GET' && `${request.method} `}
                        {shortUrl(request.url)}
                      </span>
                      <span>{request.status !== null && <Badge {...(isFailed && { tone: 'danger' as const })}>{request.status}</Badge>}</span>
                      <span className="text-right text-muted tabular-nums">{size(request.bytes)}</span>
                      <span className="relative h-4">
                        <span
                          className={cx('absolute top-1 h-2 min-w-0.5 rounded-xs', COLOURS[networkKind(request)])}
                          style={{
                            left: `${((request.time - page.start) / length) * 100}%`,
                            width: `${((request.duration ?? 0) / length) * 100}%`,
                          }}
                        />
                        <span
                          className="absolute top-0 pl-1 whitespace-nowrap text-muted tabular-nums"
                          style={
                            (request.time - page.start) / length > 0.6
                              ? { right: `${100 - ((request.time - page.start) / length) * 100}%`, paddingRight: '0.25rem' }
                              : { left: `${Math.min(100, ((request.time - page.start + (request.duration ?? 0)) / length) * 100)}%` }
                          }
                        >
                          {request.duration === null ? '' : `${Math.round(request.duration)} ms`}
                        </span>
                      </span>
                    </button>
                    {isOpen && (
                      <div className="px-2 pb-2">
                        <RequestDetails request={request} />
                      </div>
                    )}

                </li>
              )
            })}
          </ol>
        </div>
      )}
    </div>
  )
}
