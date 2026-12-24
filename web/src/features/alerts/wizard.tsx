import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

/** The buttons of a long dialog, which stay in sight while the rest is scrolled. */
export function Footer({ children }: { children: ReactNode }) {
  return (
    <div className="sticky -bottom-5 z-10 -mx-5 -mb-5 flex flex-wrap items-center gap-2 border-t border-line bg-raised px-5 py-3">{children}</div>
  )
}

interface StepsProps<Step extends string> {
  steps: readonly { value: Step; label: string }[]
  /** Position of the one that is open. */
  current: number
  /** Whether somebody can go there now. */
  canOpen: (index: number) => boolean
  onOpen: (index: number) => void
}

/** The steps of a dialog with their numbers. A click goes to one that can be opened. */
export function Steps<Step extends string>({ steps, current, canOpen, onOpen }: StepsProps<Step>) {
  return (
    <ol aria-label="Steps" className="flex flex-wrap items-center gap-x-1 gap-y-2">
      {steps.map(({ value, label }, index) => (
        <li key={value} className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            aria-current={index === current ? 'step' : undefined}
            disabled={index !== current && !canOpen(index)}
            onClick={() => onOpen(index)}
            className={cx(
              'flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-medium disabled:opacity-50',
              index === current ? 'bg-solid text-on-solid' : index < current ? 'bg-success-soft text-success' : 'text-muted not-disabled:hover:bg-sunken',
            )}
          >
            <span
              className={cx(
                'flex size-5 shrink-0 items-center justify-center rounded-full text-[11px] font-bold',
                index === current ? 'bg-raised text-text' : 'border border-current',
              )}
            >
              {index + 1}
            </span>
            {label}
          </button>
          {index < steps.length - 1 && (
            <span aria-hidden className="text-muted">
              →
            </span>
          )}
        </li>
      ))}
    </ol>
  )
}
