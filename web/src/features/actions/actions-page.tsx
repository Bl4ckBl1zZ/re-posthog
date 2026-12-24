import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ChartLine, CirclePlay, Copy, MousePointerClick, Pencil, Pin, PinOff, Plus, Trash2 } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { authorName } from '@/features/definitions/api'
import { AuthorSelect, isBy } from '@/features/definitions/author-select'
import { TagList } from '@/features/definitions/definition-name'
import { TableBox } from '@/features/definitions/section'
import { TagSelect } from '@/features/definitions/tag-select'
import { useSearchText } from '@/lib/search-text'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { type Action, actionsQuery, describeStep } from './api'
import { useDeleteAction } from './delete-action'
import { insightOf, recordingsOf } from './links'
import { usePin } from './use-pin'

const route = getRouteApi('/signed-in/project/$teamId/actions')
const SEARCH = 'action-search'

export function ActionsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { search: text, tags = [], by = [] } = search
  const change = (next: Partial<typeof search>) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const [typed, setTyped] = useSearchText(text, (next) => change({ search: next }))
  useListMemory({
    key: 'actions',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['search', 'tags', 'by'],
  })
  useShortcut('mod+alt+n', 'New action', () => void navigate({ to: '/project/$teamId/actions/new', params: { teamId } }))
  useShortcut('mod+alt+f', 'Search', () => document.getElementById(SEARCH)?.focus())

  const actions = useQuery(actionsQuery(teamId, text ?? ''))
  const all = actions.data?.results
  const rows = all?.filter((action) => isBy(by, action) && (tags.length === 0 || action.tags.some((tag) => tags.includes(tag))))
  const pin = usePin()
  const deletion = useDeleteAction()

  const columns: Column<Action>[] = [
    {
      id: 'pinned',
      header: 'Pinned',
      hideHeader: true,
      width: '2.5rem',
      cell: (action) => (
        <IconButton
          size="sm"
          label={`${action.pinned_at === null ? 'Pin' : 'Unpin'} ${action.name}`}
          aria-pressed={action.pinned_at !== null}
          icon={action.pinned_at === null ? <Pin size={14} aria-hidden /> : <PinOff size={14} className="text-accent" aria-hidden />}
          onClick={() => pin.mutate(action)}
        />
      ),
    },
    {
      id: 'name',
      header: 'Name',
      width: '25%',
      cell: (action) => (
        <div className="min-w-0">
          <Link
            to="/project/$teamId/actions/$actionId"
            params={{ teamId, actionId: String(action.id) }}
            className="rounded-sm font-medium wrap-anywhere hover:underline"
          >
            {action.name || <i>Unnamed</i>}
          </Link>
          {action.description !== '' && <p className="line-clamp-2 text-xs text-muted">{action.description}</p>}
        </div>
      ),
      sortValue: (action) => action.name,
    },
    {
      id: 'type',
      header: 'Type',
      belowOnPhone: true,
      cell: (action) =>
        action.steps.length === 0 ? (
          <i className="text-muted">Empty – set this action up</i>
        ) : (
          action.steps.map((step, index) => (
            <div key={index} className="wrap-anywhere">
              {describeStep(step)}
            </div>
          ))
        ),
    },
    {
      id: 'tags',
      header: 'Tags',
      width: '15.625rem',
      belowOnPhone: true,
      cell: (action) => action.tags.length > 0 && <TagList tags={action.tags} />,
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      cell: (action) => <Author of={action.created_by} />,
      sortValue: (action) => authorName(action.created_by),
    },
    {
      id: 'created_at',
      header: 'Created',
      align: 'right',
      belowOnPhone: true,
      cell: (action) => <TimeAgo value={action.created_at} />,
      sortValue: (action) => action.created_at,
    },
  ]
  const isFiltered = text !== undefined || tags.length > 0 || by.length > 0
  return (
    <>
      <SceneHeader
        name="Actions"
        description="Combine several related events into one, which you can then analyze in insights and dashboards as if it were a single event."
        canEdit={false}
        icon={<MousePointerClick size={20} aria-hidden />}
        actions={
          <LinkButton size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/actions/new" params={{ teamId }}>
            New action
          </LinkButton>
        }
      />
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="w-full sm:w-72">
          <Input id={SEARCH} type="search" aria-label="Search for actions" placeholder="Search for actions" value={typed} onValueChange={setTyped} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span aria-hidden>Filter to:</span>
          <TagSelect
            tags={all && [...new Set(all.flatMap((action) => action.tags))]}
            value={tags}
            onChange={(next) => change({ tags: next.length > 0 ? next : undefined })}
          />
          <AuthorSelect rows={all} value={by} onChange={(next) => change({ by: next.length > 0 ? next : undefined })} />
        </div>
      </div>
      <TableBox>
        <DataTable
          label="Actions"
          columns={columns}
          rows={rows}
          rowKey={(action) => action.id}
          rowMenu={(action) => [
            {
              label: 'Edit',
              icon: <Pencil size={14} aria-hidden />,
              link: { to: '/project/$teamId/actions/$actionId', params: { teamId, actionId: String(action.id) } },
            },
            {
              label: 'Duplicate',
              icon: <Copy size={14} aria-hidden />,
              link: { to: '/project/$teamId/actions/new', params: { teamId }, search: { from: action.id } },
            },
            {
              label: 'View recordings',
              icon: <CirclePlay size={14} aria-hidden />,
              link: { to: '/project/$teamId/replay', params: { teamId }, search: recordingsOf(action) },
            },
            {
              label: 'Try out in Insights',
              icon: <ChartLine size={14} aria-hidden />,
              onSelect: () => window.open(insightOf(teamId, action), '_blank', 'noopener'),
            },
            {
              label: 'Delete action',
              icon: <Trash2 size={14} aria-hidden />,
              danger: true,
              separator: true,
              onSelect: () => deletion.remove(action),
            },
          ]}
          error={actions.error}
          onRetry={() => void actions.refetch()}
          empty={
            <EmptyState
              icon={<MousePointerClick size={20} aria-hidden />}
              title={isFiltered ? 'No results' : 'No actions yet'}
              action={
                <LinkButton to="/project/$teamId/actions/new" params={{ teamId }}>
                  Create a new action
                </LinkButton>
              }
            >
              {isFiltered
                ? 'No action fits this search and these filters.'
                : 'Use actions in insights, funnels and cohorts in place of single events.'}
            </EmptyState>
          }
        />
      </TableBox>
      {deletion.dialog}
    </>
  )
}
