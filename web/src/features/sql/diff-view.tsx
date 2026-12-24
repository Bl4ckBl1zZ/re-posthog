import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { diffLines } from './editor/diff'

const LOOK = { same: '', added: 'bg-success-soft', removed: 'bg-danger-soft' }
const SIGN = { same: ' ', added: '+', removed: '-' }
const WORD = { same: '', added: 'Added: ', removed: 'Removed: ' }

/** What changed between two texts of SQL. */
export function DiffView({ before, after }: { before: string; after: string }) {
  const lines = diffLines(before, after)
  return (
    <div role="group" aria-label="Changes" tabIndex={0} className="overflow-auto font-mono text-xs leading-5">
      <div className="w-max min-w-full">
        {lines.map(({ kind, text }, index) => (
          <div key={index} data-change={kind === 'same' ? undefined : kind} className={cx('flex gap-2 px-3 whitespace-pre', LOOK[kind])}>
            <span aria-hidden className="w-2 shrink-0 text-muted select-none">
              {SIGN[kind]}
            </span>
            <span className="sr-only">{WORD[kind]}</span>
            {text === '' ? ' ' : text}
          </div>
        ))}
      </div>
    </div>
  )
}

/** Over the editor: changes that somebody takes or leaves. */
export function Review({ before, after, children }: { before: string; after: string; children: ReactNode }) {
  return (
    <div className="relative flex h-full min-h-0 flex-col bg-surface py-2 [&>[role=group]]:pb-14">
      <DiffView before={before} after={after} />
      <div className="absolute bottom-3 left-1/2 flex -translate-x-1/2 gap-2 rounded-lg border border-line bg-raised p-1.5 shadow-popup">{children}</div>
    </div>
  )
}
