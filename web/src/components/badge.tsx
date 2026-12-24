import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { type Tone, TONES } from './banner'

/** A short state or count. The text must make sense without the colour. */
export function Badge({ tone, children }: { tone?: Tone; children: ReactNode }) {
  return (
    <span
      className={cx(
        'inline-flex h-5 items-center rounded-sm px-1 text-[0.6875rem] font-medium whitespace-nowrap',
        tone ? TONES[tone] : 'bg-sunken text-muted',
      )}
    >
      {children}
    </span>
  )
}
