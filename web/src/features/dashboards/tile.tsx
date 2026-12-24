import { GripVertical } from 'lucide-react'
import { createContext, type ReactNode, type Ref, use, useEffect, useRef, useState } from 'react'

import { Badge } from '@/components/badge'
import { ErrorBoundary } from '@/components/error-boundary'
import { cx } from '@/lib/cx'

import type { TileBadge } from './api'
import { Markdown, PictureView } from './markdown'
import { readPicture } from './picture'

/** Colours of the edge of a tile, by PostHog's names. */
export const TILE_COLORS = [
  { value: 'white', label: 'No colour', edge: '' },
  { value: 'purple', label: 'Purple', edge: 'border-l-accent' },
  { value: 'green', label: 'Green', edge: 'border-l-success' },
  { value: 'orange', label: 'Orange', edge: 'border-l-warning' },
  { value: 'red', label: 'Red', edge: 'border-l-danger' },
  { value: 'black', label: 'Black', edge: 'border-l-text' },
] as const
/** Names that PostHog had before. */
const OTHER_COLORS: Record<string, string> = { blue: 'border-l-accent', yellow: 'border-l-warning' }

/** Colours of groups, by PostHog's names. */
export const GROUP_COLORS = ['blue', 'purple', 'green', 'yellow', 'orange', 'red'].map((value) => ({
  value,
  label: value.charAt(0).toUpperCase() + value.slice(1),
}))

export function edgeOf(color: string | null): string {
  if (!color) return ''
  return TILE_COLORS.find(({ value }) => value === color)?.edge ?? OTHER_COLORS[color] ?? ''
}

/** What somebody can put on a tile, by PostHog's names. */
export const BADGES: Record<TileBadge, string> = { winner: 'Winner', 'cheeky-hog': 'Cheeky hog' }

export interface TileFrameProps {
  badge?: TileBadge | null | undefined
  /** No box around the content. */
  transparent?: boolean | undefined
  title?: ReactNode
  description?: string | undefined
  color: string | null
  actions?: ReactNode
  /** The last line, such as when it was calculated. */
  footer?: ReactNode
  /** Can be dragged by its head, or by its free places if it has none. */
  movable?: boolean
  /** Somebody was sent to this one. */
  marked?: boolean
  /** The whole tile, for a picture of it. */
  frameRef?: Ref<HTMLElement> | undefined
  onContextMenu?: ((event: { clientX: number; clientY: number; preventDefault: () => void }) => void) | undefined
  /** Gets the height that is left for the content. */
  children: (height: number) => ReactNode
}

export function TileFrame({ badge, transparent = false, title, description, color, actions, footer, movable = false, marked = false, frameRef, onContextMenu, children }: TileFrameProps) {
  const body = useRef<HTMLDivElement>(null)
  const [height, setHeight] = useState(0)
  useEffect(() => {
    const element = body.current
    if (!element) return
    const observer = new ResizeObserver(() => setHeight(element.clientHeight))
    observer.observe(element)
    setHeight(element.clientHeight)
    return () => observer.disconnect()
  }, [])
  const edge = edgeOf(color)
  const hasHeader = title !== undefined
  return (
    <section
      ref={frameRef}
      onContextMenu={onContextMenu}
      className={cx(
        'relative flex h-full min-w-0 flex-col overflow-hidden rounded-lg border',
        transparent ? 'border-transparent' : 'border-line bg-surface',
        edge !== '' && `border-l-4 ${edge}`,
        marked && 'outline-2 outline-accent',
      )}
    >
      {/* Without a title the buttons stand over the content, which often is only one line. */}
      {!hasHeader && (actions !== undefined || badge || movable) && (
        <div data-no-export className="dashboard-tile-corner absolute top-1.5 right-1.5 z-1 flex items-center gap-1">
          {movable && (
            <span aria-hidden className="dashboard-tile-handle dashboard-tile-grip flex size-7 items-center justify-center rounded-md bg-surface text-muted">
              <GripVertical size={14} />
            </span>
          )}
          {badge && <TileMark badge={badge} />}
          {actions}
        </div>
      )}
      {hasHeader && (
        <div className={cx('flex min-h-10 shrink-0 items-center gap-2 pr-1.5 pl-3', movable && 'dashboard-tile-handle')}>
          <div className="min-w-0 flex-1 py-1">
            {title !== undefined && <h2 className="w-fit max-w-full truncate font-semibold">{title}</h2>}
            {description && <p className="w-fit max-w-full truncate text-xs text-muted" title={description}>{description}</p>}
          </div>
          {badge && <TileMark badge={badge} />}
          {actions}
        </div>
      )}
      <div ref={body} className={cx('min-h-0 flex-1 overflow-auto', movable && !hasHeader && 'dashboard-tile-handle')}>
        <ErrorBoundary retryOnChange>{children(height)}</ErrorBoundary>
      </div>
      {footer}
    </section>
  )
}

function TileMark({ badge }: { badge: TileBadge }) {
  // One that a newer PostHog has says nothing here.
  return Object.hasOwn(BADGES, badge) ? <Badge tone={badge === 'winner' ? 'success' : 'info'}>{BADGES[badge]}</Badge> : null
}

type TextTileProps = Omit<TileFrameProps, 'title' | 'description' | 'footer' | 'children'> & { body: string }

export function TextTile({ body, actions, movable = false, ...frame }: TextTileProps) {
  const picture = readPicture(body)
  return (
    <TileFrame {...frame} movable={movable} {...(actions !== undefined && { actions })}>
      {() => picture ? <PictureView picture={picture} /> : (
        <div className={cx('py-2 pl-3', actions !== undefined ? 'pr-18' : 'pr-3')}>
          <Markdown text={body} />
        </div>
      )}
    </TileFrame>
  )
}

/** Loads every tile, also those that nobody has scrolled to. For pictures and prints of the whole dashboard. */
export const LoadsAll = createContext(false)

/** True once the element has been near the visible part of the page. */
export function useWasSeen() {
  const ref = useRef<HTMLDivElement>(null)
  const all = use(LoadsAll)
  const [seen, setSeen] = useState(() => typeof IntersectionObserver === 'undefined')
  useEffect(() => {
    if (seen || !ref.current) return
    const observer = new IntersectionObserver((entries) => entries.some((entry) => entry.isIntersecting) && setSeen(true), {
      rootMargin: '200px',
    })
    observer.observe(ref.current)
    return () => observer.disconnect()
  }, [seen])
  return { ref, seen: seen || all }
}
