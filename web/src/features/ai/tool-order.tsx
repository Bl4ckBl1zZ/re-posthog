import { ArrowRight } from 'lucide-react'
import { useState } from 'react'

import { Dialog } from '@/components/dialog'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { formatNumber } from '@/lib/format'

import { type ToolStep, useAiList } from './api'
import type { AiState } from './state'

function End({ tool, edge, chosen }: { tool: string | null | undefined; edge: string; chosen: string | undefined }) {
  if (tool == null) return <span className="text-muted">{edge}</span>
  return <span className={tool === chosen ? 'font-mono text-xs font-semibold wrap-anywhere' : 'font-mono text-xs wrap-anywhere'}>{tool}</span>
}

/** Which tool came right after which, in all traces of the list or around one tool. */
export function ToolOrder({ ai, tool, onClose }: { ai: AiState; tool: string | undefined; onClose: () => void }) {
  const [sort, setSort] = useState<Sort>({ column: 'count', descending: true })
  const list = useAiList(ai.teamId, 'tools/order', {
    ...ai.filters,
    ...(tool !== undefined && { tool }),
    sort: sort.column,
    ...(!sort.descending && { ascending: true as const }),
  })
  const number = (id: 'count' | 'traces', header: string): Column<ToolStep> => ({
    id,
    header,
    align: 'right',
    cell: (row) => formatNumber(row[id]),
    sortValue: (row) => row[id],
  })
  const columns: Column<ToolStep>[] = [
    {
      id: 'step',
      header: 'Step',
      cell: (row) => (
        <span className="flex flex-wrap items-center gap-x-2">
          <End tool={row.before} edge="Start of the trace" chosen={tool} />
          <ArrowRight size={14} className="shrink-0 text-muted" role="img" aria-label="then" />
          <End tool={row.after} edge="End of the trace" chosen={tool} />
        </span>
      ),
    },
    number('count', 'Times'),
    number('traces', 'Traces'),
  ]
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => !open && onClose()}
      title={tool === undefined ? 'Order of tools' : `Before and after ${tool}`}
      description="Which tool models asked for right after which, with the filters of the page. Calls without a trace are not counted."
    >
      <div className="rounded-md border border-line">
        <DataTable
          label="Order of tools"
          columns={columns}
          rows={list.rows}
          rowKey={(row) => JSON.stringify([row.before, row.after])}
          error={list.error}
          onRetry={() => void list.refetch()}
          more={list.more}
          sort={sort}
          onSortChange={(next) => setSort({ column: next.column, descending: next.column === sort.column ? next.descending : true })}
          empty={<EmptyState title="No tool was called in this time">The order is known only for calls with a trace.</EmptyState>}
        />
      </div>
    </Dialog>
  )
}
