import { Dialog as Base } from '@base-ui/react/dialog'
import { X } from 'lucide-react'
import { type CSSProperties, type PointerEvent, type ReactNode, useRef } from 'react'

import { cx } from '@/lib/cx'
import { useStored } from '@/lib/stored'
import { useIsPhone } from '@/lib/use-phone'

import { IconButton } from './button'
import { ErrorBoundary } from './error-boundary'

interface SidePanelProps {
  open: boolean
  onClose: () => void
  title: string
  description?: ReactNode
  /** Buttons next to the title. */
  actions?: ReactNode
  children: ReactNode
  /** Changes with what is shown, so that nothing of the last one stays. */
  contentKey?: string | number
  /** Its width at the start. The left edge can be dragged, which is remembered for each size. `xl` has room for two columns. */
  size?: 'md' | 'lg' | 'xl'
}

const WIDTHS = { md: 448, lg: 672, xl: 1120 }
const NARROWEST = 320
const isWidth = (value: unknown) => (typeof value === 'number' && value >= NARROWEST ? value : undefined)

/**
 * Details of one row at the right side. The page next to it still works, so another row can be
 * picked. On phones it fills the screen. Keep what is open in the address, so it can be shared.
 */
export function SidePanel({
  open,
  onClose,
  title,
  description,
  actions,
  children,
  contentKey,
  size = 'md',
}: SidePanelProps) {
  const isPhone = useIsPhone()
  const popup = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useStored(`side-panel:${size}`, isWidth, WIDTHS[size])
  // Something of the page stays in sight, also when the window was wider the last time.
  const limit = (next: number) => Math.round(Math.min(window.innerWidth - 80, Math.max(NARROWEST, next)))
  const startResize = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return
    event.preventDefault()
    const handle = event.currentTarget
    const panel = popup.current
    let next = width
    const onMove = ({ clientX }: globalThis.PointerEvent) => {
      next = limit(window.innerWidth - clientX)
      panel?.style.setProperty('--panel-width', `${next}px`)
    }
    const onEnd = () => {
      handle.removeEventListener('pointermove', onMove)
      handle.removeEventListener('pointerup', onEnd)
      handle.removeEventListener('pointercancel', onEnd)
      setWidth(next)
    }
    handle.setPointerCapture(event.pointerId)
    handle.addEventListener('pointermove', onMove)
    handle.addEventListener('pointerup', onEnd)
    handle.addEventListener('pointercancel', onEnd)
  }
  return (
    <Base.Root open={open} onOpenChange={(next) => !next && onClose()} modal={isPhone} disablePointerDismissal>
      <Base.Portal>
        <Base.Popup
          ref={popup}
          // The panel itself, so that its name is read and the arrow keys scroll it.
          initialFocus={popup}
          style={{ '--panel-width': `${width}px` } as CSSProperties}
          className={cx(
            'fixed inset-y-0 right-0 z-30 flex w-full flex-col border-line bg-raised shadow-popup transition-transform outline-none data-ending-style:translate-x-full data-starting-style:translate-x-full sm:border-l',
            'sm:max-w-[min(var(--panel-width),calc(100vw-5rem))]',
          )}
        >
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="Width of the panel"
            aria-valuenow={width}
            aria-valuemin={NARROWEST}
            tabIndex={0}
            onPointerDown={startResize}
            onDoubleClick={() => setWidth(WIDTHS[size])}
            onKeyDown={(event) => {
              const step = event.key === 'ArrowLeft' ? 32 : event.key === 'ArrowRight' ? -32 : 0
              if (step === 0) return
              event.preventDefault()
              setWidth(limit(width + step))
            }}
            className="absolute inset-y-0 -left-1 z-10 hidden w-2 cursor-col-resize touch-none hover:bg-accent/30 focus-visible:bg-accent/30 sm:block"
          />
          <div className="flex items-start gap-3 border-b border-line px-4 py-3">
            <div className="min-w-0 flex-1">
              <Base.Title className="text-base font-semibold wrap-anywhere">{title}</Base.Title>
              {description && <Base.Description className="text-muted">{description}</Base.Description>}
            </div>
            {actions}
            <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />
          </div>
          <div key={contentKey} className="min-h-0 flex-1 overflow-y-auto p-4">
            <ErrorBoundary>{children}</ErrorBoundary>
          </div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}
