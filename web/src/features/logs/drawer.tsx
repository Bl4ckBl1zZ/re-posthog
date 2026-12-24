import { Dialog as Base } from '@base-ui/react/dialog'
import { X } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'

import { IconButton } from '@/components/button'
import { ErrorBoundary } from '@/components/error-boundary'
import { cx } from '@/lib/cx'
import { useIsPhone } from '@/lib/use-phone'

import { ResizeHandle } from './controls'
import { isNumber, useStored } from './stored'

const MIN = 360

/** The width of the window, as the drawer is a part of it. */
function useWindowWidth() {
  const [width, setWidth] = useState(() => window.innerWidth)
  useEffect(() => {
    const read = () => setWidth(window.innerWidth)
    window.addEventListener('resize', read)
    return () => window.removeEventListener('resize', read)
  }, [])
  return width
}

/**
 * Details at the right that can be made wider. The list next to it still works, and its place stays. The width
 * is remembered below `name`. On phones it fills the screen.
 */
export function Drawer({
  name,
  open,
  onClose,
  title,
  description,
  actions,
  footer,
  share,
  isFull = false,
  children,
}: {
  name: string
  open: boolean
  onClose: () => void
  title: ReactNode
  description?: ReactNode
  actions?: ReactNode
  footer?: ReactNode
  /** Part of the window at the start, such as 0.5. */
  share: number
  isFull?: boolean
  children: ReactNode
}) {
  const isPhone = useIsPhone()
  const popup = useRef<HTMLDivElement>(null)
  const available = useWindowWidth()
  // As a part, so that it also fits another window.
  const [kept, setKept] = useStored(`${name}-width`, share, isNumber)
  const isWhole = isPhone || isFull
  const width = isWhole ? available : Math.min(available, Math.max(MIN, kept * available))
  return (
    <Base.Root open={open} onOpenChange={(next) => !next && onClose()} modal={isPhone} disablePointerDismissal>
      <Base.Portal>
        <Base.Popup
          ref={popup}
          initialFocus={popup}
          style={{ width }}
          className={cx(
            'fixed inset-y-0 right-0 z-30 flex max-w-full border-line bg-raised shadow-popup transition-transform outline-none data-ending-style:translate-x-full data-starting-style:translate-x-full',
            !isWhole && 'border-l',
          )}
        >
          {!isWhole && (
            <ResizeHandle
              label="Width of the details"
              side="right"
              size={width}
              min={MIN}
              max={available}
              onChange={(next) => setKept(Math.min(available, Math.max(MIN, next)) / available)}
            />
          )}
          <div className="flex min-w-0 flex-1 flex-col">
            <div className="flex items-start gap-1 border-b border-line px-4 py-3">
              <div className="min-w-0 flex-1">
                <Base.Title className="text-base font-semibold wrap-anywhere">{title}</Base.Title>
                {description && <Base.Description render={<div />}>{description}</Base.Description>}
              </div>
              {actions}
              <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />
            </div>
            <div className="flex min-h-0 flex-1 flex-col overflow-y-auto p-4">
              <ErrorBoundary>{children}</ErrorBoundary>
            </div>
            {footer && <div className="border-t border-line px-4 py-2">{footer}</div>}
          </div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}
