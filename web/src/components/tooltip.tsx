import { Tooltip as Base } from '@base-ui/react/tooltip'
import type { ReactElement, ReactNode } from 'react'

interface TooltipProps {
  /** Without it there is no tooltip. */
  content: ReactNode
  /** One element that can have focus. */
  children: ReactElement
  side?: 'top' | 'right' | 'bottom' | 'left'
}

/**
 * Extra help on hover and focus. Touch users never see it, so it must not hold anything
 * that is needed to use the page.
 */
export function Tooltip({ content, children, side = 'top' }: TooltipProps) {
  return (
    <Base.Root disabled={content === undefined}>
      <Base.Trigger render={children} />
      <Base.Portal>
        <Base.Positioner side={side} sideOffset={6} className="z-50">
          <Base.Popup className="max-w-72 rounded-md bg-solid px-2 py-1 text-xs text-on-solid shadow-popup transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0">
            {content}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}

export const TooltipProvider = Base.Provider
