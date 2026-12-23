import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { FileCode, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { useSettled } from '@/lib/use-settled'

import { deleteSymbolSet, type SymbolSet, symbolSetsQuery } from './api'
import { ErrorPages } from './parts'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/source-maps')

const commands = (host: string, teamId: number) => `export POSTHOG_CLI_HOST=${host}
export POSTHOG_CLI_PROJECT_ID=${teamId}
export POSTHOG_CLI_API_KEY=<personal API key>
posthog-cli sourcemap inject --directory ./dist
posthog-cli sourcemap upload --directory ./dist`

export function SymbolsPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const client = useQueryClient()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim(), 400)
  useEffect(() => {
    void navigate({ search: { search: settled || undefined }, replace: true })
  }, [navigate, settled])
  const list = useInfiniteQuery(symbolSetsQuery(team.id, settled))
  const [deleting, setDeleting] = useState<SymbolSet | null>(null)
  const remove = useMutation({
    mutationFn: ({ id }: SymbolSet) => deleteSymbolSet(team.id, id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['errors', team.id, 'symbol_sets'] })
      setDeleting(null)
    },
  })
  const columns: Column<SymbolSet>[] = [
    {
      id: 'ref',
      header: 'File',
      cell: (set) => <span className="font-mono text-xs wrap-anywhere">{set.ref}</span>,
    },
    {
      id: 'state',
      header: 'State',
      belowOnPhone: true,
      cell: (set) =>
        set.has_uploaded_file ? (
          <Badge tone="success">Ready</Badge>
        ) : (
          <div>
            <Badge tone="warning">Missing</Badge>
            {set.failure_reason && <p className="mt-0.5 text-xs text-muted">{set.failure_reason}</p>}
          </div>
        ),
    },
    {
      id: 'release',
      header: 'Release',
      belowOnPhone: true,
      cell: ({ release_project, release_version }) => [release_project, release_version].filter(Boolean).join(' '),
    },
    { id: 'created', header: 'Added', belowOnPhone: true, cell: (set) => <TimeAgo value={set.created_at} /> },
    { id: 'used', header: 'Last used', belowOnPhone: true, cell: (set) => <TimeAgo value={set.last_used} /> },
    {
      id: 'delete',
      header: 'Delete',
      hideHeader: true,
      align: 'right',
      cell: (set) => (
        <IconButton label={`Delete ${set.ref}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(set)} />
      ),
    },
  ]
  return (
    <>
      <PageHeader
        title="Source maps"
        description="They turn the stack traces of minified code into your own files and lines."
      />
      <ErrorPages />
      <div className="flex flex-col gap-4">
        <Panel
          title="Upload"
          description="Run this after each build. New exceptions use the maps; stored ones stay as they are."
        >
          <CodeBlock code={commands(window.location.origin, team.id)} label="Commands" />
        </Panel>
        <Panel
          flush
          title="Files"
          actions={
            <div className="w-full sm:w-64">
              <Input aria-label="Search files" placeholder="Search files" value={text} onValueChange={setText} />
            </div>
          }
        >
          <DataTable
            label="Files"
            columns={columns}
            rows={list.data?.pages.flatMap(({ results }) => results)}
            rowKey={({ id }) => id}
            error={list.isFetchNextPageError ? null : list.error}
            onRetry={() => void list.refetch()}
            more={{
              hasMore: list.hasNextPage,
              isLoading: list.isFetchingNextPage,
              error: list.isFetchNextPageError ? list.error : null,
              load: () => void list.fetchNextPage(),
            }}
            empty={
              <EmptyState icon={<FileCode size={20} aria-hidden />} title={settled ? 'No files match' : 'No files yet'} />
            }
          />
        </Panel>
      </div>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={() => setDeleting(null)}
        title="Delete this file?"
        confirmLabel="Delete file"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        New exceptions from this code will show minified names until you upload it again.
      </ConfirmDialog>
    </>
  )
}
