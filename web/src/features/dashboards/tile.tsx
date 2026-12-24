import { Clock, GripVertical, LoaderCircle, RefreshCw, TriangleAlert } from 'lucide-react'
import { createContext, type ReactNode, type Ref, use, useEffect, useRef, useState } from 'react'

import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { ErrorBoundary } from '@/components/error-boundary'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { formatDateTime, formatRelative } from '@/lib/format'

import type { TileBadge } from './api'
import { Markdown, PictureView } from './markdown'
import { readPicture } from './picture'

/** Colours of the edge of a tile, by PostHog's names. */
export const TILE_COLORS = [
  { value: 'white', label: 'No colour', edge: '', ribbon: '' },
  { value: 'purple', label: 'Purple', edge: 'border-l-accent', ribbon: 'bg-accent' },
  { value: 'green', label: 'Green', edge: 'border-l-success', ribbon: 'bg-success' },
  { value: 'orange', label: 'Orange', edge: 'border-l-warning', ribbon: 'bg-warning' },
  { value: 'red', label: 'Red', edge: 'border-l-danger', ribbon: 'bg-danger' },
  { value: 'black', label: 'Black', edge: 'border-l-text', ribbon: 'bg-text' },
] as const
/** Names that PostHog had before. */
const OTHER_COLORS: Record<string, string> = { blue: 'purple', yellow: 'orange' }

/** Colours of groups, by PostHog's names. */
export const GROUP_COLORS = ['blue', 'purple', 'green', 'yellow', 'orange', 'red'].map((value) => ({
  value,
  label: value.charAt(0).toUpperCase() + value.slice(1),
}))

const colorOf = (color: string | null) => (color ? TILE_COLORS.find(({ value }) => value === (OTHER_COLORS[color] ?? color)) : undefined)

export const edgeOf = (color: string | null): string => colorOf(color)?.edge ?? ''

/** What somebody can put on a tile, by PostHog's names. */
export const BADGES: Record<TileBadge, string> = { winner: 'Winner', 'cheeky-hog': 'Cheeky hog' }

export interface TileFrameProps {
  badge?: TileBadge | null | undefined
  /** No box around the content. */
  transparent?: boolean | undefined
  title?: ReactNode
  /** Small, above the title: what is special about the numbers. */
  heading?: ReactNode
  /** Right behind the title. */
  aside?: ReactNode
  /** Calculates it again. The button is only seen while the mouse is on the head, as the menu has it too. */
  refresh?: { label: string; run: () => void } | undefined
  description?: string | undefined
  color: string | null
  actions?: ReactNode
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

export function TileFrame({ badge, transparent = false, title, heading, aside, refresh, description, color, actions, movable = false, marked = false, frameRef, onContextMenu, children }: TileFrameProps) {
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
  const ribbon = colorOf(color)?.ribbon ?? ''
  const hasHeader = title !== undefined
  return (
    <section
      ref={frameRef}
      onContextMenu={onContextMenu}
      className={cx(
        'relative flex h-full min-w-0 flex-col overflow-hidden rounded-lg border',
        transparent ? 'border-transparent' : 'border-line bg-surface',
        edge !== '' && !hasHeader && `border-l-4 ${edge}`,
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
        <div className={cx('dashboard-tile-head @container relative flex min-h-10 shrink-0 items-start gap-2 border-b border-line py-1 pr-1.5 pl-3', movable && 'dashboard-tile-handle')}>
          {ribbon !== '' && <span aria-hidden data-ribbon className={cx('my-0.5 -ml-1 w-1 shrink-0 self-stretch rounded-full', ribbon)} />}
          <div className="min-w-0 flex-1 py-1">
            {heading && <div className="flex h-4 items-center gap-1 overflow-hidden text-[0.6875rem] font-bold tracking-wide whitespace-nowrap text-muted uppercase">{heading}</div>}
            <div className="flex min-w-0 items-center gap-1">
              <h2 className="min-w-0 truncate font-semibold">{title}</h2>
              {aside}
            </div>
            {description && <p className="w-fit max-w-full truncate text-xs text-muted" title={description}>{description}</p>}
          </div>
          {badge && <TileMark badge={badge} />}
          <span className="flex min-h-8 shrink-0 items-center">
            {refresh && (
              <span data-no-export className="dashboard-tile-refresh @max-[22rem]:hidden">
                <IconButton size="sm" label={refresh.label} icon={<RefreshCw size={14} aria-hidden />} onClick={refresh.run} />
              </span>
            )}
            {actions}
          </span>
        </div>
      )}
      <div ref={body} className={cx('min-h-0 flex-1 overflow-auto', movable && !hasHeader && 'dashboard-tile-handle')}>
        <ErrorBoundary retryOnChange>{children(height)}</ErrorBoundary>
      </div>
    </section>
  )
}

/** So old numbers are pointed out. */
const OLD = 24 * 3_600_000

/** A clock that says when the numbers were calculated, or a warning if that was long ago. */
export function Freshness({ at }: { at: string }) {
  const isOld = Date.now() - Date.parse(at) >= OLD
  const text = `Computed ${formatRelative(at)}`
  const Icon = isOld ? TriangleAlert : Clock
  return (
    <Tooltip content={`${text}: ${formatDateTime(at)}`}>
      <span tabIndex={0} className={cx('inline-flex shrink-0 rounded-sm', isOld && 'text-danger')}>
        <Icon size={12} aria-hidden />
        <span className="sr-only">{text}</span>
      </span>
    </Tooltip>
  )
}

/** Behind the title while something loads. */
export function TileLoading({ text = 'Loading', children }: { text?: string; children?: ReactNode }) {
  return (
    <span className="flex min-w-0 items-center gap-1 text-xs font-medium text-accent" data-no-export>
      <LoaderCircle size={14} className="shrink-0 animate-spin" aria-hidden />
      <span role="status" className="truncate">
        {text}
      </span>
      {children}
    </span>
  )
}

function TileMark({ badge }: { badge: TileBadge }) {
  // One that a newer PostHog has says nothing here.
  return Object.hasOwn(BADGES, badge) ? <Badge tone={badge === 'winner' ? 'success' : 'info'}>{BADGES[badge]}</Badge> : null
}

type TextTileProps = Omit<TileFrameProps, 'title' | 'heading' | 'aside' | 'refresh' | 'description' | 'children'> & { body: string }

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
