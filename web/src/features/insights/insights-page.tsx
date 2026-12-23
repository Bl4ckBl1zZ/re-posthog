import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useSearch } from '@tanstack/react-router'
import { ChartLine, Plus, Star } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import { type Insight, updateInsight, useInsights } from './api'
import { describeQuery, type InsightType, KINDS, typeLabel, typeOf } from './query'
import type { ListSearch } from './routes'

const TYPES = [
  { value: 'all', label: 'All kinds' },
  ...KINDS.map(({ type, label }) => ({ value: type, label })),
  { value: 'SQL', label: 'SQL' },
]

/** Columns of the table and what the server calls them. */
const ORDER: Record<string, string> = { name: 'name', creator: 'created_by', changed: 'last_modified_at' }

export function InsightsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const search = useSearch({ from: '/signed-in/project/$teamId/insights' })
  const set = (next: ListSearch) => void navigate({ to: '.', search: (before) => ({ ...before, ...next }), replace: true })
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  useEffect(() => {
    void navigate({ to: '.', search: (before) => ({ ...before, search: settled || undefined }), replace: true })
  }, [navigate, settled])

  const { rows, error, refetch, more } = useInsights(teamId, { ...search, search: settled || undefined })
  const star = useMutation({
    mutationFn: ({ short_id, favorited }: Insight) => updateInsight(teamId, short_id, { favorited: !favorited }),
    onSuccess: () => client.invalidateQueries({ queryKey: ['insights', teamId] }),
    onError: (problem) => toast.error('Could not save', problem.message),
  })
  const order = search.order ?? '-last_modified_at'
  const column = Object.keys(ORDER).find((id) => ORDER[id] === order.replace(/^-/, ''))
  const sort: Sort | undefined = column === undefined ? undefined : { column, descending: order.startsWith('-') }
  const isFiltered = Boolean(settled || search.type || search.favorited || search.mine || search.tag)

  const columns: Column<Insight>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: ({ name }) => name,
      cell: ({ name, query, description }) => (
        <span className="flex min-w-0 flex-col">
          <span className="font-medium wrap-anywhere">{name || describeQuery(query)}</span>
          {description && <span className="line-clamp-1 text-xs text-muted">{description}</span>}
        </span>
      ),
    },
    { id: 'type', header: 'Kind', belowOnPhone: true, cell: ({ query }) => typeLabel(typeOf(query)) },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: ({ tags }) => tags.length > 0 && (
        <span className="flex flex-wrap gap-1">
          {tags.map((tag) => (
            <button key={tag} type="button" aria-label={`Only with the tag ${tag}`} onClick={() => set({ tag })} className="rounded-sm">
              <Badge>{tag}</Badge>
            </button>
          ))}
        </span>
      ),
    },
    {
      id: 'creator',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by }) => created_by?.first_name,
      cell: ({ created_by }) => (created_by ? created_by.first_name || created_by.email : '–'),
    },
    {
      id: 'changed',
      header: 'Changed',
      belowOnPhone: true,
      sortValue: ({ last_modified_at }) => last_modified_at,
      cell: ({ last_modified_at }) => <TimeAgo value={last_modified_at} />,
    },
    {
      id: 'favourite',
      header: 'Favourite',
      hideHeader: true,
      align: 'right',
      cell: (row) => (
        <IconButton
          label={`${row.favorited ? 'Remove from' : 'Add to'} favourites: ${row.name || describeQuery(row.query)}`}
          aria-pressed={row.favorited}
          icon={<Star size={14} aria-hidden fill={row.favorited ? 'currentColor' : 'none'} />}
          onClick={() => star.mutate(row)}
        />
      ),
    },
  ]
  return (
    <>
      <PageHeader
        title="Insights"
        description="Saved charts about what people do."
        actions={
          <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/insights/new" params={{ teamId }}>
            New insight
          </LinkButton>
        }
      />
      <div className="flex flex-wrap items-center gap-2 pb-3">
        <div className="w-full sm:w-64">
          <Input type="search" aria-label="Search insights" placeholder="Search insights" value={text} onValueChange={setText} />
        </div>
        <Select
          inline
          aria-label="Kind of insight"
          options={TYPES}
          value={search.type ?? 'all'}
          onChange={(type) => set({ type: type === 'all' ? undefined : (type as InsightType) })}
        />
        <Button aria-pressed={search.favorited ?? false} variant={search.favorited ? 'secondary' : 'ghost'} onClick={() => set({ favorited: search.favorited ? undefined : true })}>
          Favourites
        </Button>
        <Button aria-pressed={search.mine ?? false} variant={search.mine ? 'secondary' : 'ghost'} onClick={() => set({ mine: search.mine ? undefined : true })}>
          Mine
        </Button>
        {search.tag && <Button onClick={() => set({ tag: undefined })}>{`Tag: ${search.tag} ×`}</Button>}
      </div>
      <Panel flush>
        <DataTable
          label="Insights"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          rowLink={({ short_id }) => ({ to: '/project/$teamId/insights/$shortId', params: { teamId, shortId: short_id } })}
          error={error}
          onRetry={refetch}
          sort={sort}
          onSortChange={(next) => set({ order: `${next.descending ? '-' : ''}${ORDER[next.column] ?? 'last_modified_at'}` })}
          more={more}
          empty={
            isFiltered ? (
              <EmptyState title="No insight fits">Try other words or fewer filters.</EmptyState>
            ) : (
              <EmptyState icon={<ChartLine size={20} aria-hidden />} title="No insights yet">Make a chart of what people do in your product, and save it here.</EmptyState>
            )
          }
        />
      </Panel>
    </>
  )
}
