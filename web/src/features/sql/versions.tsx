import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'

import { versionsQuery } from './api'
import { DiffView } from './diff-view'

interface VersionsProps {
  teamId: number
  shortId: string
  onClose: () => void
  /** Puts a text into the editor, for the person to look at. */
  onRestore: (sql: string) => void
}

/** The SQL of an insight each time it was saved. */
export function Versions({ teamId, shortId, onClose, onRestore }: VersionsProps) {
  const { data, error, refetch } = useQuery({ ...versionsQuery(teamId, shortId), staleTime: 0 })
  const [open, setOpen] = useState<string | null>(null)
  return (
    <Dialog open onOpenChange={(isOpen) => !isOpen && onClose()} title="Insight history" description="Only changes of the SQL are listed." size="lg">
      {error && !data ? (
        <ErrorState error={error} onRetry={() => void refetch()} />
      ) : !data ? (
        <LoadingState />
      ) : data.length === 0 ? (
        <EmptyState title="No history yet">Every change of the SQL is kept from the next time that this insight is saved.</EmptyState>
      ) : (
        <ol aria-label="Versions" className="rounded-md border border-line">
          {data.map(({ id, sql, created_at, user }, index) => {
            const before = data[index + 1]
            const isOpen = open === id
            const Arrow = isOpen ? ChevronDown : ChevronRight
            return (
              <li key={id} className="border-b border-line last:border-b-0">
                <div className="flex flex-wrap items-center gap-2 px-3 py-2">
                  <button type="button" aria-expanded={isOpen} aria-label={`Changes of version ${data.length - index}`} onClick={() => setOpen(isOpen ? null : id)} className="rounded-sm text-muted hover:text-text">
                    <Arrow size={16} aria-hidden />
                  </button>
                  <TimeAgo value={created_at} />
                  <span className="text-muted">by {user ? user.first_name || user.email : 'somebody who is not here any more'}</span>
                  {index === 0 && <Tag>Current version</Tag>}
                  {index === data.length - 1 && <Tag>Original</Tag>}
                  {index > 0 && (
                    <span className="ml-auto">
                      <Button
                        size="sm"
                        onClick={() => {
                          onRestore(sql)
                          onClose()
                        }}
                      >
                        Restore
                      </Button>
                    </span>
                  )}
                </div>
                {isOpen && (
                  <div className="border-t border-line bg-page py-2">
                    <p className="px-3 pb-2 text-xs text-muted">{before ? 'Changes compared to the previous version' : 'The first version that is kept'}</p>
                    <DiffView before={before?.sql ?? sql} after={sql} />
                  </div>
                )}
              </li>
            )
          })}
        </ol>
      )}
    </Dialog>
  )
}

function Tag({ children }: { children: string }) {
  return <span className="rounded-sm bg-accent-soft px-1.5 text-xs text-accent">{children}</span>
}
