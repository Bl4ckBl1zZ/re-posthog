import { CircleAlert } from 'lucide-react'

import { Button } from '@/components/button'
import { EmptyState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { plural } from '@/lib/format'

import type { PastQuery } from './store'

interface HistoryProps {
  entries: readonly PastQuery[]
  onOpen: (sql: string) => void
  onClear: () => void
}

/** What was run before, also in tabs that are closed. */
export function History({ entries, onOpen, onClear }: HistoryProps) {
  if (entries.length === 0) {
    return <EmptyState title="No queries yet">What you run is kept here, in this browser.</EmptyState>
  }
  return (
    <>
      <ul aria-label="Past queries" className="flex flex-col gap-1">
        {entries.map((entry) => (
          <li key={entry.sql} className="rounded-md border border-line p-2">
            <button
              type="button"
              onClick={() => onOpen(entry.sql)}
              className="line-clamp-3 w-full rounded-sm text-left font-mono text-xs whitespace-pre-wrap wrap-anywhere hover:text-accent"
            >
              {entry.sql.trim().slice(0, 500)}
            </button>
            <div className="mt-1 flex items-center gap-1.5 text-xs text-muted">
              <TimeAgo value={entry.at} />
              {entry.outcome === 'done' && entry.rows !== undefined && <span>· {plural(entry.rows, 'row')}</span>}
              {entry.outcome === 'failed' && (
                <span className="flex items-center gap-1 text-danger">
                  <CircleAlert size={12} aria-hidden /> Failed
                </span>
              )}
            </div>
          </li>
        ))}
      </ul>
      <div className="mt-2">
        <Button size="sm" variant="ghost" onClick={onClear}>
          Clear history
        </Button>
      </div>
    </>
  )
}
