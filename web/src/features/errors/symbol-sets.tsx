import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query'
import { Download, FileCode, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { download } from '@/lib/download'
import { plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { deleteSymbolSets, SET_ORDERS, type SetOrder, type SetState, symbolSetFile, type SymbolSet, symbolSetsKey, symbolSetsQuery } from './api'
import { SectionHead } from './section-head'

const commands = (host: string, teamId: number) => `export POSTHOG_CLI_HOST=${host}
export POSTHOG_CLI_PROJECT_ID=${teamId}
export POSTHOG_CLI_API_KEY=<personal API key>
posthog-cli sourcemap inject --directory ./dist
posthog-cli sourcemap upload --directory ./dist`

const STATES: { value: SetState; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'valid', label: 'Valid' },
  { value: 'invalid', label: 'Invalid' },
]

export function SymbolSets() {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [text, setText] = useState('')
  const settled = useSettled(text.trim(), 400)
  const [state, setState] = useState<SetState>('all')
  const [order, setOrder] = useState<SetOrder>('-created_at')
  const [selected, setSelected] = useState<Set<string>>(() => new Set())
  const [deleting, setDeleting] = useState<string[] | null>(null)
  const list = useInfiniteQuery(symbolSetsQuery(team.id, settled, state, order))
  const remove = useMutation({
    mutationFn: (ids: string[]) => deleteSymbolSets(team.id, ids),
    onSuccess: async (_, ids) => {
      await client.invalidateQueries({ queryKey: symbolSetsKey(team.id) })
      setSelected(new Set([...selected].filter((id) => !ids.includes(id))))
      setDeleting(null)
      toast.success(`${plural(ids.length, 'file')} deleted`)
    },
  })
  const fetchFile = useMutation({
    mutationFn: ({ id }: SymbolSet) => symbolSetFile(team.id, id),
    onSuccess: ({ url }) => download(url),
    onError: (error) => toast.error('Could not download the file', error.message),
  })
  const columns: Column<SymbolSet>[] = [
    { id: 'ref', header: 'Reference', cell: (set) => <span className="font-mono text-xs wrap-anywhere">{set.ref}</span> },
    {
      id: 'release',
      header: 'Release',
      belowOnPhone: true,
      cell: ({ release_project, release_version }) =>
        [release_project, release_version].filter(Boolean).join(' ') || <span className="text-muted">–</span>,
    },
    {
      id: 'status',
      header: 'Status',
      belowOnPhone: true,
      cell: (set) =>
        set.has_uploaded_file ? (
          <Badge tone="success">Valid</Badge>
        ) : (
          <div>
            <Badge tone="warning">Missing</Badge>
            {set.failure_reason && <p className="mt-0.5 text-xs text-muted">{set.failure_reason}</p>}
          </div>
        ),
    },
    // The server sorts. These values only say that a column can be sorted.
    { id: 'last_used', header: 'Last used', belowOnPhone: true, cell: (set) => <TimeAgo value={set.last_used} />, sortValue: (set) => set.last_used },
    { id: 'created_at', header: 'Created', belowOnPhone: true, cell: (set) => <TimeAgo value={set.created_at} />, sortValue: (set) => set.created_at },
  ]
  const sort: Sort = { column: order.replace('-', ''), descending: order.startsWith('-') }
  // What another search has hidden stays selected, but is not deleted by surprise.
  const rows = list.data?.pages.flatMap(({ results }) => results)
  const chosen = (rows ?? []).filter(({ id }) => selected.has(id)).map(({ id }) => id)
  const isFiltered = settled !== '' || state !== 'all'
  return (
    <>
      <SectionHead title="Symbol sets">
        Source maps and other files that turn the stack traces of minified or compiled code into your own files and lines.
      </SectionHead>
      <div className="flex flex-col gap-4">
        <Panel title="Upload" description="Run this after each build. New exceptions use the files; stored ones stay as they are.">
          <CodeBlock code={commands(window.location.origin, team.id)} label="Commands" />
        </Panel>
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-full sm:w-64">
            <Input type="search" aria-label="Search files" placeholder="Search reference, release or commit" value={text} onValueChange={setText} />
          </div>
          <span className="flex-1" />
          {chosen.length > 0 && (
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(chosen)}>
              Delete {chosen.length} selected
            </Button>
          )}
          <Select inline aria-label="Status" options={STATES} value={state} onChange={setState} />
        </div>
        <div className="rounded-lg border border-line bg-surface">
          <DataTable
            label="Files"
            columns={columns}
            rows={rows}
            rowKey={({ id }) => id}
            selection={{ selected, onChange: setSelected }}
            sort={sort}
            onSortChange={({ column, descending }) => {
              const next = SET_ORDERS.find((one) => one === `${descending ? '-' : ''}${column}`)
              if (next) setOrder(next)
            }}
            rowMenu={(set) => [
              {
                label: 'Download',
                icon: <Download size={14} aria-hidden />,
                onSelect: () => fetchFile.mutate(set),
                ...(!set.has_uploaded_file && { disabledReason: 'This file was never uploaded.' }),
              },
              { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => setDeleting([set.id]) },
            ]}
            error={list.isFetchNextPageError ? null : list.error}
            onRetry={() => void list.refetch()}
            more={{
              hasMore: list.hasNextPage,
              isLoading: list.isFetchingNextPage,
              error: list.isFetchNextPageError ? list.error : null,
              load: () => void list.fetchNextPage(),
            }}
            empty={<EmptyState icon={<FileCode size={20} aria-hidden />} title={isFiltered ? 'No files match' : 'No files yet'} />}
          />
        </div>
      </div>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={() => setDeleting(null)}
        title={deleting?.length === 1 ? 'Delete this file?' : `Delete ${deleting?.length ?? 0} files?`}
        confirmLabel={deleting?.length === 1 ? 'Delete file' : 'Delete files'}
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        New exceptions from this code will show minified names until you upload it again.
      </ConfirmDialog>
    </>
  )
}
