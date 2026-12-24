import { Popover as Base } from '@base-ui/react/popover'
import type { ReactElement, ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { POPUP } from './popup'

interface PopoverProps {
  trigger: ReactElement
  /** Name of the popup for screen readers. */
  label: string
  children: ReactNode
  open?: boolean
  onOpenChange?: (open: boolean) => void
  align?: 'start' | 'center' | 'end'
  side?: 'top' | 'bottom' | 'left' | 'right'
}

/** Controls in a small floating panel. For a list of actions use `Menu`. */
export function Popover({ trigger, label, children, open, onOpenChange, align = 'start', side = 'bottom' }: PopoverProps) {
  return (
    <Base.Root {...(open !== undefined && { open })} {...(onOpenChange && { onOpenChange })}>
      <Base.Trigger render={trigger} />
      <Base.Portal>
        <Base.Positioner align={align} side={side} sideOffset={4} collisionPadding={8} className="z-50">
          <Base.Popup
            aria-label={label}
            className={cx(POPUP, 'max-h-(--available-height) max-w-(--available-width) overflow-y-auto')}
          >
            {children}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
