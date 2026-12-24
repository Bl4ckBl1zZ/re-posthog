import { useQuery } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight, Maximize2 } from 'lucide-react'
import { useState } from 'react'

import { IconButton, LinkButton } from '@/components/button'
import { SidePanel } from '@/components/side-panel'
import { ErrorState, LoadingState } from '@/components/states'
import { useShortcut } from '@/lib/shortcuts'

import { traceQuery } from './api'
import type { Show } from './routes'
import type { AiState } from './state'
import { TraceView } from './trace-view'

/** One row of the list that the trace was opened from. */
export interface OpenRow {
  trace: string
  /** Lists of generations open the step. */
  event?: string | undefined
}

/** A trace next to its list, with the way to the ones before and after it. */
export function TraceDrawer({ ai, rows, hasMore, onMore }: { ai: AiState; rows: readonly OpenRow[]; hasMore: boolean; onMore: () => void }) {
  const { search, change, teamId, timezone } = ai
  const { trace: id, event } = search
  const isOpen = id !== undefined
  const [show, setShow] = useState<Show>('spans')
  const trace = useQuery({ ...traceQuery(teamId, id ?? ''), enabled: isOpen })
  // The step can be another one by now than that of the row.
  const exact = rows.findIndex((row) => row.trace === id && row.event === event)
  const at = exact === -1 ? rows.findIndex((row) => row.trace === id) : exact
  const [before, after] = [at > 0 ? rows[at - 1] : undefined, at === -1 ? undefined : rows[at + 1]]
  const open = (row: OpenRow | undefined) => {
    if (row) change({ trace: row.trace, event: row.event })
    // The next page of the list is there before somebody comes to its end.
    if (row && hasMore && rows.indexOf(row) >= rows.length - 2) onMore()
  }
  useShortcut('p', 'Previous trace', () => open(before), { enabled: before !== undefined, group: 'Trace' })
  useShortcut('n', 'Next trace', () => open(after), { enabled: after !== undefined, group: 'Trace' })
  return (
    <SidePanel
      open={isOpen}
      onClose={() => change({ trace: undefined, event: undefined })}
      title={trace.data?.trace.name || id || 'Trace'}
      description={at === -1 ? undefined : `${at + 1} of ${rows.length}${hasMore ? '+' : ''}`}
      size="lg"
      contentKey={id ?? ''}
      actions={
        <div className="flex items-center gap-1">
          <IconButton label="Previous trace (P)" icon={<ChevronLeft size={16} aria-hidden />} disabled={!before} onClick={() => open(before)} />
          <IconButton label="Next trace (N)" icon={<ChevronRight size={16} aria-hidden />} disabled={!after} onClick={() => open(after)} />
          {id !== undefined && (
            <LinkButton
              size="sm"
              to="/project/$teamId/ai/traces/$traceId"
              params={{ teamId, traceId: id }}
              search={{ event, show: show === 'spans' ? undefined : show }}
              icon={<Maximize2 size={14} aria-hidden />}
            >
              Open full page
            </LinkButton>
          )}
        </div>
      }
    >
      {trace.error && <ErrorState error={trace.error} onRetry={() => void trace.refetch()} />}
      {trace.isLoading && <LoadingState />}
      {trace.data && isOpen && (
        <TraceView
          teamId={teamId}
          timezone={timezone}
          detail={trace.data}
          event={event}
          onEvent={(uuid) => change({ event: uuid })}
          show={show}
          onShow={setShow}
        />
      )}
    </SidePanel>
  )
}
