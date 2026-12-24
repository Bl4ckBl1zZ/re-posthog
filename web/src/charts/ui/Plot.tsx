import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from 'react'
import { createPortal } from 'react-dom'
import { Swatch, type SwatchSpec } from './Swatch'

export interface Tip {
  title: string
  /** Before the title. */
  icon?: ReactNode
  notes?: string[]
  rows: { key: string; label: string; value: string; swatch?: SwatchSpec; active?: boolean }[]
}

export type Move = 'left' | 'right' | 'up' | 'down' | 'home' | 'end'

const KEYS: Record<string, Move> = {
  ArrowLeft: 'left',
  ArrowRight: 'right',
  ArrowUp: 'up',
  ArrowDown: 'down',
  Home: 'home',
  End: 'end',
}

export interface PlotProps<F> {
  label: string
  width: number
  height: number
  /** What the pointer is on. */
  hit: (x: number, y: number) => F | null
  /** What a key moves to. */
  step: (focus: F | null, move: Move) => F | null
  tip: (focus: F) => Tip
  /** Where the tooltip points. */
  anchor: (focus: F) => { x: number; y: number }
  /** SVG over the drawing for what is in focus. */
  overlay?: (focus: F) => ReactNode
  onPick?: ((focus: F) => void) | undefined
  /** What a drag of the mouse from one place to another means. Without it, dragging does nothing. */
  onDrag?: ((from: number, to: number) => void) | undefined
  /** Between which places it can be dragged. */
  dragArea?: { left: number; right: number; top: number; bottom: number } | undefined
  /** A focus is dropped when this changes, since it may point at data that is gone. */
  source: unknown
  children: ReactNode
}

/** Pointer, keyboard, tooltip and announcements, the same for every chart. */
export function Plot<F>({
  label,
  width,
  height,
  hit,
  step,
  tip,
  anchor,
  overlay,
  onPick,
  onDrag,
  dragArea,
  source,
  children,
}: PlotProps<F>) {
  const root = useRef<HTMLDivElement>(null)
  const pin = useRef<HTMLSpanElement>(null)
  const hint = useId()
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null)
  /** The click that ends a drag is none. */
  const wasDragged = useRef(false)
  const [state, setState] = useState<{ focus: F; source: unknown; keyboard: boolean } | null>(null)
  const current = state && state.source === source ? state : null
  const focus = current ? current.focus : null

  const at = (event: PointerEvent | React.MouseEvent) => {
    const rect = root.current!.getBoundingClientRect()
    return hit(event.clientX - rect.x, event.clientY - rect.y)
  }
  const across = (event: PointerEvent) => {
    const { left, right } = dragArea!
    return Math.min(right, Math.max(left, event.clientX - root.current!.getBoundingClientRect().x))
  }
  const press = (event: PointerEvent<HTMLDivElement>) => {
    wasDragged.current = false
    point(event)
    // A finger scrolls the page.
    if (!onDrag || !dragArea || event.button !== 0 || event.pointerType !== 'mouse') return
    const x = across(event)
    setDrag({ from: x, to: x })
    event.currentTarget.setPointerCapture?.(event.pointerId)
  }
  const release = () => {
    if (!drag) return
    setDrag(null)
    if (!isWide(drag)) return
    wasDragged.current = true
    onDrag?.(Math.min(drag.from, drag.to), Math.max(drag.from, drag.to))
  }
  const point = (event: PointerEvent) => {
    if (drag) setDrag({ ...drag, to: across(event) })
    const next = at(event)
    setState(next === null ? null : { focus: next, source, keyboard: false })
  }
  const key = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      setDrag(null)
      return setState(null)
    }
    if ((event.key === 'Enter' || event.key === ' ') && focus !== null) {
      event.preventDefault()
      return onPick?.(focus)
    }
    const move = KEYS[event.key]
    if (!move || event.altKey || event.ctrlKey || event.metaKey) return
    event.preventDefault()
    const next = step(focus, move)
    if (next !== null) setState({ focus: next, source, keyboard: true })
  }
  useEffect(() => {
    if (current?.keyboard) pin.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [current])

  const content = focus === null ? null : tip(focus)
  const place = focus === null ? null : anchor(focus)
  return (
    <div
      ref={root}
      className="chart-plot"
      style={{ width, height }}
      data-pick={!!onPick}
      data-focus={focus !== null}
      role="application"
      aria-roledescription="chart"
      aria-label={label}
      aria-describedby={hint}
      tabIndex={0}
      onPointerMove={point}
      onPointerDown={press}
      onPointerUp={release}
      onPointerCancel={() => setDrag(null)}
      onPointerLeave={() => setState((now) => (now?.keyboard ? now : null))}
      onBlur={() => setState(null)}
      onKeyDown={key}
      onClick={(event) => {
        if (wasDragged.current) return
        const target = at(event)
        if (target !== null) onPick?.(target)
      }}
    >
      {children}
      {focus !== null && overlay && (
        <svg className="chart-overlay" width={width} height={height} aria-hidden="true" data-no-export>
          {overlay(focus)}
        </svg>
      )}
      {drag && dragArea && isWide(drag) && (
        <span
          aria-hidden="true"
          className="chart-drag"
          data-no-export
          style={{ left: Math.min(drag.from, drag.to), width: Math.abs(drag.to - drag.from), top: dragArea.top, height: dragArea.bottom - dragArea.top }}
        />
      )}
      <span id={hint} className="chart-hidden">
        Use the arrow keys to read values{onPick ? ' and Enter to see who is behind them' : ''}. The table button shows
        all values.
      </span>
      <span className="chart-hidden" role="status">
        {current?.keyboard && content ? spoken(content) : ''}
      </span>
      {place && (
        <span
          ref={pin}
          aria-hidden="true"
          style={{ position: 'absolute', left: place.x, top: place.y, width: 1, height: 1 }}
        />
      )}
      {content && place && <Tooltip tip={content} root={root} x={place.x} y={place.y} pick={!!onPick} />}
    </div>
  )
}

/** Less is a click with an unsteady hand. */
const isWide = ({ from, to }: { from: number; to: number }) => Math.abs(to - from) > 8

function spoken({ title, rows, notes = [] }: Tip): string {
  const active = rows.find((row) => row.active)
  const read = active ? [active] : rows
  return [title, ...read.map((row) => `${row.label} ${row.value}`), ...notes].join(', ')
}

function Tooltip({
  tip,
  root,
  x,
  y,
  pick,
}: {
  tip: Tip
  root: React.RefObject<HTMLDivElement | null>
  x: number
  y: number
  pick: boolean
}) {
  const box = useRef<HTMLDivElement>(null)
  const move = useCallback(() => {
    if (!root.current || !box.current) return
    const rect = root.current.getBoundingClientRect()
    const { offsetWidth, offsetHeight } = box.current
    const right = rect.x + x + 14
    const left = right + offsetWidth > innerWidth - 8 ? rect.x + x - 14 - offsetWidth : right
    const top = Math.min(rect.y + y - offsetHeight / 2, innerHeight - offsetHeight - 8)
    box.current.style.transform = `translate(${Math.round(Math.max(8, left))}px, ${Math.round(Math.max(8, top))}px)`
  }, [root, x, y])
  useLayoutEffect(move)
  useEffect(() => {
    window.addEventListener('scroll', move, { capture: true, passive: true })
    return () => window.removeEventListener('scroll', move, { capture: true })
  }, [move])
  // On body, so that a card with hidden overflow cannot cut it off.
  return createPortal(
    <div ref={box} className="chart-tip" aria-hidden="true">
      <p>
        {tip.icon}
        {tip.title}
      </p>
      {tip.rows.map((row) => (
        <div key={row.key} className="chart-tip-row" data-active={!!row.active && tip.rows.length > 1}>
          {row.swatch && <Swatch {...row.swatch} />}
          <span className="chart-clip">{row.label}</span>
          <strong>{row.value}</strong>
        </div>
      ))}
      {tip.notes?.map((note) => (
        <p key={note}>{note}</p>
      ))}
      {pick && <p>Click for persons</p>}
    </div>,
    document.body,
  )
}

export interface Mark {
  /** Where it is, and the outline while in focus unless `path` is set. */
  x: number
  y: number
  width: number
  height: number
  path?: string
  /** For shapes that do not fill their box. */
  contains?: (x: number, y: number) => boolean
  /** Where the tooltip points. Default: the middle. */
  anchor?: { x: number; y: number }
  tip: () => Tip
  pick?: (() => void) | undefined
}

/** A plot made of separate shapes. Keys go through them in the order given. */
export function MarkPlot({
  marks,
  overlay,
  pickable,
  ...plot
}: Pick<PlotProps<number>, 'label' | 'width' | 'height' | 'children'> & {
  marks: Mark[]
  pickable: boolean
  overlay?: (index: number) => ReactNode
}) {
  const hit = (x: number, y: number) => {
    // From the last, because it is drawn on top.
    for (let index = marks.length - 1; index >= 0; index--) {
      const mark = marks[index]!
      if (x < mark.x || y < mark.y || x > mark.x + mark.width || y > mark.y + mark.height) continue
      if (!mark.contains || mark.contains(x, y)) return index
    }
    return null
  }
  const step = (focus: number | null, move: Move) => {
    if (!marks.length) return null
    if (move === 'home') return 0
    if (move === 'end') return marks.length - 1
    if (focus === null) return 0
    const next = focus + (move === 'left' || move === 'up' ? -1 : 1)
    return Math.min(Math.max(next, 0), marks.length - 1)
  }
  return (
    <Plot<number>
      {...plot}
      source={marks.length}
      hit={hit}
      step={step}
      tip={(index) => marks[index]!.tip()}
      anchor={(index) => {
        const mark = marks[index]!
        return mark.anchor ?? { x: mark.x + mark.width / 2, y: mark.y + mark.height / 2 }
      }}
      overlay={
        overlay ??
        ((index) => {
          const { x, y, width, height, path } = marks[index]!
          const line = { fill: 'none', stroke: 'var(--color-text)', strokeWidth: 1.5 }
          return path ? <path d={path} {...line} /> : <rect {...{ x, y, width, height }} rx={4} {...line} />
        })
      }
      onPick={pickable ? (index) => marks[index]!.pick?.() : undefined}
    />
  )
}
