import { ChevronRight } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { cx } from '@/lib/cx'

import { type Local, local } from './local'

const states = new Map<string, Local<boolean>>()
/** Open at first. Remembered by the browser. */
function stateOf(name: string) {
  const known = states.get(name) ?? local<boolean>(`${name}.open`, true)
  states.set(name, known)
  return known
}

interface SectionProps {
  title: string
  /** What it is remembered by. */
  name?: string
  /** Its own state, for one that opens from elsewhere or is closed at first. */
  state?: Local<boolean>
  /** Buttons at the right. */
  extra?: ReactNode
  children: ReactNode
}

/** A part of the sidebar that can be closed at its title. */
export function Section({ title, name = title, state, extra, children }: SectionProps) {
  const [remembered] = useState(() => state ?? stateOf(name))
  const open = remembered.use()
  const id = useId()
  return (
    <section aria-label={title}>
      <div className="flex items-center">
        <h2 className="min-w-0 flex-1">
          <button
            type="button"
            aria-expanded={open}
            aria-controls={id}
            onClick={() => remembered.set(!open)}
            className="flex h-6 w-full items-center gap-1 rounded-sm px-2 text-xs text-muted hover:text-text pointer-coarse:h-9"
          >
            {title}
            <ChevronRight size={12} aria-hidden className={cx('transition-transform', open && 'rotate-90')} />
          </button>
        </h2>
        {extra}
      </div>
      <div id={id} hidden={!open}>
        {open && children}
      </div>
    </section>
  )
}
