import { Dialog as Base } from '@base-ui/react/dialog'
import { X } from 'lucide-react'
import { type ReactNode, useRef } from 'react'

import { cx } from '@/lib/cx'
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
  size?: 'md' | 'lg'
}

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
  return (
    <Base.Root open={open} onOpenChange={(next) => !next && onClose()} modal={isPhone} disablePointerDismissal>
      <Base.Portal>
        <Base.Popup
          ref={popup}
          // The panel itself, so that its name is read and the arrow keys scroll it.
          initialFocus={popup}
          className={cx(
            'fixed inset-y-0 right-0 z-30 flex w-full flex-col border-line bg-raised shadow-popup transition-transform outline-none data-ending-style:translate-x-full data-starting-style:translate-x-full sm:border-l',
            size === 'md' ? 'sm:max-w-md' : 'sm:max-w-2xl',
          )}
        >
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
