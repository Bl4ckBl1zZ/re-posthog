import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { Archive, ArchiveRestore, Copy, Eye, MessageSquareCode, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useSearchText } from '@/lib/search-text'
import { useShortcut } from '@/lib/shortcuts'

import { type ArchivedPrompt, archivedPromptsQuery, archiveWithUndo, type Prompt, promptsQuery, restorePrompt } from './api'
import { authorName, DuplicatePrompt } from './prompt-parts'
import type { PromptsSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/ai/prompts')

export function PromptsPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const client = useQueryClient()
  const change = (next: PromptsSearch) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  useListMemory<PromptsSearch>({ key: 'ai-prompts', search, navigate: (kept) => void navigate({ search: kept, replace: true }), keep: ['search', 'by'] })
  const [text, setText] = useSearchText(search.search, (next) => change({ search: next }))
  const all = useQuery(promptsQuery(team.id))
  const prompts = useQuery(promptsQuery(team.id, { search: search.search, created_by: search.by }))
  const [copied, setCopied] = useState<string | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: ['ai-prompts', team.id] })
  const archive = useMutation({
    mutationFn: (name: string) => archiveWithUndo(team.id, name),
    onSuccess: async (undo, name) => {
      toast.undo(`${name} archived`, () => undo().finally(refresh))
      await refresh()
    },
    onError: (error) => toast.error('The prompt was not archived', error.message),
  })
  const create = () => void navigate({ to: '/project/$teamId/ai/prompts/new', params: { teamId: team.id } })
  useShortcut('n', 'New prompt', create, { group: 'Prompts' })
  const authors = new Map(all.data?.results.flatMap(({ created_by }) => (created_by ? [[created_by.id, authorName(created_by)] as const] : [])))
  const isFiltered = search.search !== undefined || search.by !== undefined
  const rows = prompts.data?.results

  const columns: Column<Prompt>[] = [
    { id: 'name', header: 'Name', cell: (row) => <span className="font-medium wrap-anywhere">{row.name}</span>, sortValue: (row) => row.name },
    {
      id: 'prompt',
      header: 'Prompt',
      belowOnPhone: true,
      cell: (row) => <span className="line-clamp-2 max-w-96 font-mono text-xs text-muted wrap-anywhere">{row.prompt_preview || '–'}</span>,
    },
    { id: 'by', header: 'Latest author', belowOnPhone: true, cell: (row) => authorName(row.created_by), sortValue: (row) => authorName(row.created_by) },
    { id: 'versions', header: 'Versions', align: 'right', belowOnPhone: true, cell: (row) => row.version_count, sortValue: (row) => row.version_count },
    {
      id: 'labels',
      header: 'Labels',
      belowOnPhone: true,
      cell: (row) => (
        <span className="flex flex-wrap gap-1">
          {row.all_labels.map(({ name, version }) => (
            <Badge key={name}>
              {name}: v{version}
            </Badge>
          ))}
        </span>
      ),
    },
    { id: 'at', header: 'Latest version created', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at },
  ]
  return (
    <>
      <SceneHeader
        name="Prompts"
        icon={<MessageSquareCode size={18} aria-hidden />}
        description="Keep prompts here and let your app fetch them, so that they change without a release."
        actions={
          <LinkButton size="sm" variant="primary" to="/project/$teamId/ai/prompts/new" params={{ teamId: team.id }} icon={<Plus size={14} aria-hidden />}>
            New prompt
          </LinkButton>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-3">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search prompts" placeholder="Search names and texts…" value={text} onValueChange={setText} />
        </div>
        {search.archived !== true && rows && (
          <span role="status" className="text-muted">
            {plural(rows.length, 'prompt')}
          </span>
        )}
        <span className="flex-1" />
        <Switch label="Show archived" checked={search.archived ?? false} onChange={(on) => change({ archived: on || undefined })} />
        <span className="flex items-center gap-2">
          <span className="text-muted">Created by:</span>
          <Select
            inline
            aria-label="Created by"
            value={String(search.by ?? 'any')}
            options={[{ value: 'any', label: 'Any user' }, ...[...authors].map(([id, label]) => ({ value: String(id), label }))]}
            onChange={(value) => change({ by: value === 'any' ? undefined : Number(value) })}
          />
        </span>
      </div>
      {search.archived ? (
        <Archived teamId={team.id} search={search.search ?? ''} />
      ) : (
        <div className="rounded-lg border border-line bg-surface">
          <DataTable
            label="Prompts"
            columns={columns}
            rows={rows}
            rowKey={(row) => row.id}
            error={prompts.error}
            onRetry={() => void prompts.refetch()}
            rowLink={(row) => linkOptions({ to: '/project/$teamId/ai/prompts/$name', params: { teamId: team.id, name: row.name } })}
            rowMenu={(row) => [
              { label: 'View', icon: <Eye size={14} aria-hidden />, link: { to: '/project/$teamId/ai/prompts/$name', params: { teamId: team.id, name: row.name } } },
              { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => setCopied(row.name) },
              { label: 'Archive', icon: <Archive size={14} aria-hidden />, danger: true, separator: true, onSelect: () => archive.mutate(row.name) },
            ]}
            empty={
              isFiltered ? (
                <EmptyState title="No prompts match these filters" action={<Button onClick={() => change({ search: undefined, by: undefined })}>Clear filters</Button>} />
              ) : (
                <EmptyState
                  icon={<MessageSquareCode size={20} aria-hidden />}
                  title="No prompts yet"
                  action={
                    <Button variant="primary" onClick={create}>
                      Create the first one
                    </Button>
                  }
                >
                  Every change becomes a version, and labels such as production say which one your app gets.
                </EmptyState>
              )
            }
          />
        </div>
      )}
      <DuplicatePrompt key={copied} teamId={team.id} name={copied} onClose={() => setCopied(null)} />
    </>
  )
}

/** Without a page of their own: they are only here to be brought back. */
function Archived({ teamId, search }: { teamId: number; search: string }) {
  const client = useQueryClient()
  const archived = useQuery(archivedPromptsQuery(teamId))
  const restore = useMutation({
    mutationFn: (name: string) => restorePrompt(teamId, name),
    onSuccess: async ({ name }) => {
      toast.success(`${name} is back`, 'Its labels are not: set them again.')
      await client.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
    },
    onError: (error) => toast.error('The prompt was not restored', error.message),
  })
  const wanted = search.toLowerCase()
  const columns: Column<ArchivedPrompt>[] = [
    { id: 'name', header: 'Name', cell: (row) => <span className="font-medium wrap-anywhere">{row.name}</span>, sortValue: (row) => row.name },
    { id: 'prompt', header: 'Prompt', belowOnPhone: true, cell: (row) => <span className="line-clamp-2 max-w-96 font-mono text-xs text-muted wrap-anywhere">{row.prompt_preview}</span> },
    { id: 'by', header: 'Latest author', belowOnPhone: true, cell: (row) => authorName(row.created_by) },
    { id: 'versions', header: 'Versions', align: 'right', belowOnPhone: true, cell: (row) => row.version_count, sortValue: (row) => row.version_count },
    { id: 'at', header: 'Archived', belowOnPhone: true, cell: (row) => <TimeAgo value={row.archived_at} />, sortValue: (row) => row.archived_at },
    {
      id: 'restore',
      header: 'Restore',
      hideHeader: true,
      align: 'right',
      cell: (row) => (
        <Button
          size="sm"
          icon={<ArchiveRestore size={14} aria-hidden />}
          aria-label={`Restore ${row.name}`}
          disabledReason={row.can_restore ? undefined : 'There is a prompt with this name again. Archive that one first.'}
          loading={restore.isPending && restore.variables === row.name}
          onClick={() => restore.mutate(row.name)}
        >
          Restore
        </Button>
      ),
    },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label="Archived prompts"
        columns={columns}
        rows={archived.data?.filter(({ name, prompt_preview }) => name.toLowerCase().includes(wanted) || prompt_preview.toLowerCase().includes(wanted))}
        rowKey={(row) => `${row.name} ${row.archived_at}`}
        error={archived.error}
        onRetry={() => void archived.refetch()}
        empty={<EmptyState title={search === '' ? 'Nothing is archived' : 'No archived prompt matches'} />}
      />
    </div>
  )
}
