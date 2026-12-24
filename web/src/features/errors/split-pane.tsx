import { type KeyboardEvent, type PointerEvent, type ReactNode, useRef, useState } from 'react'

const KEY = 'errors.split'
const USUAL = 40
const LEAST = 25
const MOST = 65

function remembered(): number {
  try {
    const share = Number(localStorage.getItem(KEY) ?? USUAL)
    return share >= LEAST && share <= MOST ? share : USUAL
  } catch {
    return USUAL
  }
}

interface SplitPaneProps {
  left: ReactNode
  right: ReactNode
}

/** Two halves beside each other, each with its own scroll bar. The line between them can be moved, and stays where it was put. */
export function SplitPane({ left, right }: SplitPaneProps) {
  const [share, setShare] = useState(remembered)
  const frame = useRef<HTMLDivElement>(null)
  const change = (wanted: number) => {
    const next = Math.round(Math.min(MOST, Math.max(LEAST, wanted)))
    setShare(next)
    try {
      localStorage.setItem(KEY, String(next))
    } catch {
      // It lasts until the page is closed.
    }
  }
  const move = (event: PointerEvent<HTMLDivElement>) => {
    const box = frame.current?.getBoundingClientRect()
    if (!event.currentTarget.hasPointerCapture(event.pointerId) || !box) return
    change(((event.clientX - box.left) / box.width) * 100)
  }
  const press = (event: KeyboardEvent) => {
    const step = event.key === 'ArrowRight' ? 2 : event.key === 'ArrowLeft' ? -2 : 0
    if (step === 0) return
    event.preventDefault()
    change(share + step)
  }
  return (
    <div ref={frame} className="flex h-[calc(100dvh-9.5rem)] min-h-128 rounded-lg border border-line bg-surface">
      <div style={{ width: `${share}%` }} className="flex min-w-80 shrink-0 flex-col overflow-hidden">
        {left}
      </div>
      <div
        role="separator"
        tabIndex={0}
        aria-orientation="vertical"
        aria-label="Width of the list"
        aria-valuenow={share}
        aria-valuemin={LEAST}
        aria-valuemax={MOST}
        onPointerDown={(event) => {
          event.preventDefault()
          event.currentTarget.setPointerCapture(event.pointerId)
        }}
        onPointerMove={move}
        onDoubleClick={() => change(USUAL)}
        onKeyDown={press}
        className="relative w-px shrink-0 cursor-col-resize touch-none bg-line after:absolute after:inset-y-0 after:-left-1 after:w-2 hover:bg-accent focus-visible:bg-accent active:bg-accent"
      />
      <div className="flex min-w-94 flex-1 flex-col overflow-hidden">{right}</div>
    </div>
  )
}
