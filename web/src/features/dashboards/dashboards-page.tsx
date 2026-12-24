import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ArchiveRestore, ChevronDown, Copy, Eye, FolderInput, FolderOpen, House, LayoutDashboard, LayoutTemplate, Pin, PinOff, Plus, Search, Share2, Tags, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { entriesQuery, foldersQuery } from '@/app/api'
import { MoveDialog } from '@/app/folders'
import { useCurrentProject, useMe, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { BulkBar } from '@/components/bulk-bar'
import { Button, IconButton } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { TextField } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { useProjectTags } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { membersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useSettled } from '@/lib/use-settled'

import { dashboardsKey, dashboardsQuery, type DashboardSummary, deleteDashboards, updateDashboard } from './api'
import { BulkTagsDialog } from './bulk-tags'
import { useOwnHomepage } from './dashboard-panel'
import { DeletedDialog, DeleteDialog, DuplicateDialog, useRestore } from './dialogs'
import { fits, type ListFilter } from './list-filter'
import { NewDashboardDialog } from './new-dashboard'
import { type DashboardsSearch, LIST_COLUMNS } from './routes'
import { sortedBy } from './sorting'
import { TemplatesDialog } from './templates-dialog'

const route = getRouteApi('/signed-in/project/$teamId/dashboard')
const NONE: ReadonlySet<string> = new Set()
const ANY = ''
const THING = 'dashboard'
/** All that lie in a folder. The server gives a part of a list otherwise. */
const NO_FILTER = { type: THING }

const nameOf = ({ name }: Pick<DashboardSummary, 'name'>) => name || 'Untitled'

export function DashboardsPage() {
  const teamId = useTeamId()
  const me = useMe()
  const { organization } = useCurrentProject()
  const client = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { search: text = '', tab, pinned, shared, tags, folder, created_by, sort = 'name', descending = false } = search
  /** A filter is a step in the history. What is typed is not. */
  const set = (next: Partial<DashboardsSearch>, isStep = true) => void navigate({ search: (before) => ({ ...before, ...next }), replace: !isStep })
  useListMemory<DashboardsSearch>({
    key: 'dashboards',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['search', 'tab', 'pinned', 'shared', 'tags', 'folder', 'created_by', 'sort', 'descending'],
  })
  const dashboards = useQuery(dashboardsQuery(teamId, useSettled(text.trim())))
  const entries = useQuery(entriesQuery(teamId, NO_FILTER))
  const folders = useQuery(foldersQuery(teamId))
  const members = useQuery(membersQuery(organization.id))
  const allTags = useProjectTags(teamId)
  const homepage = useOwnHomepage()
  const restore = useRestore()
  const [showsDeleted, setShowsDeleted] = useState(false)
  const [duplicating, setDuplicating] = useState<DashboardSummary | null>(null)
  const [deleting, setDeleting] = useState<readonly DashboardSummary[] | null>(null)
  const [moving, setMoving] = useState<readonly DashboardSummary[] | null>(null)
  const [tagging, setTagging] = useState<readonly DashboardSummary[] | null>(null)
  const [picked, setPicked] = useState(NONE)
  const clear = () => setPicked(NONE)

  const folderOf = new Map(entries.data?.results.map((entry) => [entry.ref, entry.folder]))
  const filter: ListFilter = { mine: tab === 'mine' ? me.id : undefined, pinned, shared, tags, created_by, folder }
  const change = useMutation({
    mutationFn: ({ id, pinned: isPinned }: { id: number; pinned: boolean }) => updateDashboard(teamId, id, { pinned: isPinned }),
    onSuccess: () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) }),
    onError: (error) => toast.error('This could not be saved', error.message),
  })
  const remove = useMutation({
    mutationFn: ({ ids, withInsights }: { ids: number[]; withInsights: boolean }) => deleteDashboards(teamId, ids, withInsights),
    onSuccess: ({ deleted, skipped }) => {
      setDeleting(null)
      clear()
      const gone = skipped.length > 0 ? `. ${plural(skipped.length, 'dashboard')} had already been deleted` : ''
      const done = (deleted.length === 1 ? 'Dashboard deleted' : `${plural(deleted.length, 'dashboard')} deleted`) + gone
      if (deleted.length === 0) toast.success(done)
      else toast.undoable(done, () => restore.mutate(deleted))
    },
    // Also after an error: a part of many can be done.
    onSettled: () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) }),
  })

  const columns: Column<DashboardSummary>[] = [
    {
      id: 'pin',
      header: 'Pin',
      hideHeader: true,
      width: '2rem',
      cell: (row) => (
        <IconButton
          size="sm"
          label={row.pinned ? `Unpin ${nameOf(row)}` : `Pin ${nameOf(row)}`}
          aria-pressed={row.pinned}
          disabled={change.isPending && change.variables.id === row.id}
          icon={<Pin size={14} className={row.pinned ? 'fill-current text-accent' : undefined} aria-hidden />}
          onClick={() => change.mutate({ id: row.id, pinned: !row.pinned })}
        />
      ),
    },
    {
      id: 'name',
      header: 'Name',
      sortValue: ({ name }) => name,
      cell: ({ id, name, description, is_shared }) => (
        <span className="flex min-w-0 flex-col">
          <span className="flex flex-wrap items-center gap-2">
            <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: id }} className="rounded-sm font-medium wrap-anywhere hover:underline">
              {name || 'Untitled'}
            </Link>
            {is_shared && (
              <span role="img" aria-label="Shared with a link" title="Shared with a link" className="text-muted">
                <Share2 size={14} aria-hidden />
              </span>
            )}
            {homepage.dashboard === id && (
              <span role="img" aria-label="Your homepage" title="Your homepage" className="text-muted">
                <House size={14} aria-hidden />
              </span>
            )}
          </span>
          {description && <span className="line-clamp-2 text-xs text-muted">{description}</span>}
        </span>
      ),
    },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: ({ tags: own }) =>
        own.length > 0 && (
          <span className="flex flex-wrap gap-1">
            {own.map((tag) => (
              <button key={tag} type="button" aria-label={`Only with the tag ${tag}`} className="rounded-sm" onClick={() => set({ tags: [...new Set([...(tags ?? []), tag])] })}>
                <Badge>{tag}</Badge>
              </button>
            ))}
          </span>
        ),
    },
    {
      id: 'folder',
      header: 'Folder',
      belowOnPhone: true,
      cell: ({ id }) => {
        const path = folderOf.get(String(id))
        return (
          path !== undefined &&
          path !== '' && (
            <button type="button" className="inline-flex max-w-48 items-center gap-1 rounded-sm text-muted hover:text-text hover:underline" onClick={() => set({ folder: path })}>
              <FolderOpen size={14} className="shrink-0" aria-hidden />
              <span className="truncate" title={path}>
                {path}
              </span>
            </button>
          )
        )
      },
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: by }) => by?.first_name || by?.email,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    { id: 'created_at', header: 'Created', align: 'right', belowOnPhone: true, sortValue: ({ created_at }) => created_at, cell: ({ created_at }) => <TimeAgo value={created_at} /> },
    {
      id: 'last_accessed_at',
      header: 'Last accessed',
      belowOnPhone: true,
      sortValue: ({ last_accessed_at }) => last_accessed_at,
      cell: ({ last_accessed_at }) => <TimeAgo value={last_accessed_at} />,
    },
    {
      id: 'last_viewed_at',
      header: 'You last viewed',
      belowOnPhone: true,
      sortValue: ({ last_viewed_at }) => last_viewed_at,
      cell: ({ last_viewed_at }) => <TimeAgo value={last_viewed_at} />,
    },
  ]
  const order = { column: sort, descending }
  const rows = sortedBy(
    dashboards.data?.results.filter((row) => fits(row, filter, folderOf.get(String(row.id)))),
    columns,
    order,
  )
  // Those that a filter has hidden do not count: nobody would see what is deleted.
  const chosen = rows?.filter(({ id }) => picked.has(String(id))) ?? []
  const isFiltered = text !== '' || pinned || shared || tags !== undefined || folder !== undefined || created_by !== undefined
  const tagOptions = [...new Set([...(allTags.data ?? []), ...(tags ?? [])])].map((tag) => ({ value: tag, label: tag }))
  const tabs = [
    { value: undefined, label: 'All dashboards' },
    { value: 'mine', label: 'My dashboards' },
  ] as const
  const create = () => set({ new: true }, false)
  return (
    <>
      <SceneHeader
        name="Dashboards"
        canEdit={false}
        icon={<LayoutDashboard size={18} aria-hidden />}
        description="Insights next to each other, for a topic or a team."
        actions={
          <>
            <Button icon={<ArchiveRestore size={14} aria-hidden />} onClick={() => setShowsDeleted(true)}>
              Recently deleted
            </Button>
            <span className="inline-flex gap-px">
              <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={create}>
                New dashboard
              </Button>
              <Menu
                align="end"
                trigger={
                  <Button variant="primary" aria-label="More ways to a new dashboard">
                    <ChevronDown size={14} aria-hidden />
                  </Button>
                }
              >
                <MenuItem icon={<LayoutTemplate size={14} aria-hidden />} onSelect={() => set({ templates: true }, false)}>
                  Manage templates
                </MenuItem>
              </Menu>
            </span>
          </>
        }
      />
      <nav aria-label="Whose dashboards" className="mb-4 flex gap-8 border-b border-line">
        {tabs.map(({ value, label }) => (
          <button
            key={label}
            type="button"
            aria-current={tab === value ? 'true' : undefined}
            onClick={() => set({ tab: value })}
            className={cx('-mb-px h-10 border-b-2 font-medium', tab === value ? 'border-accent text-accent' : 'border-transparent text-muted hover:text-text')}
          >
            {label}
          </button>
        ))}
      </nav>
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="relative w-64 max-w-full">
          <TextField
            label="Search dashboards"
            hideLabel
            type="search"
            placeholder="Search for dashboards"
            value={text}
            onValueChange={(next) => set({ search: next === '' ? undefined : next }, false)}
          />
          {text === '' && <Search size={14} aria-hidden className="pointer-events-none absolute top-2.25 right-2.5 text-muted" />}
        </div>
        <div role="group" aria-label="Filter to" className="flex flex-wrap items-center gap-2">
          <span>Filter to:</span>
          <Button aria-pressed={pinned === true} variant={pinned ? 'secondary' : 'ghost'} icon={<Pin size={14} aria-hidden />} onClick={() => set({ pinned: pinned ? undefined : true })}>
            Pinned
          </Button>
          <div className="w-48">
            <MultiCombobox aria-label="Tags" placeholder="Tags" options={tagOptions} values={tags ?? []} onChange={(next) => set({ tags: next.length > 0 ? next : undefined })} />
          </div>
          <Button aria-pressed={shared === true} variant={shared ? 'secondary' : 'ghost'} icon={<Share2 size={14} aria-hidden />} onClick={() => set({ shared: shared ? undefined : true })}>
            Shared
          </Button>
          <Combobox
            inline
            aria-label="Folder"
            options={[{ value: ANY, label: 'Any folder' }, ...(folders.data ?? []).map((path) => ({ value: path, label: path }))]}
            value={folder ?? ANY}
            onChange={(next) => set({ folder: next === ANY ? undefined : next })}
            loading={folders.isPending}
            searchPlaceholder="Search folders…"
          />
          {tab !== 'mine' && (
            <Combobox
              inline
              aria-label="Created by"
              options={[
                { value: ANY, label: 'Created by anyone' },
                ...(members.data ?? []).map(({ user_id, user: { name, email } }) => ({ value: String(user_id), label: name || email, description: email })),
              ]}
              value={created_by === undefined ? ANY : String(created_by)}
              onChange={(next) => set({ created_by: next === ANY ? undefined : Number(next) })}
              loading={members.isPending}
              searchPlaceholder="Search members…"
            />
          )}
        </div>
      </div>
      <BulkBar count={chosen.length} onClear={clear}>
        <Button size="sm" icon={<FolderInput size={14} aria-hidden />} onClick={() => setMoving(chosen)}>
          Move to folder
        </Button>
        <Button size="sm" icon={<Tags size={14} aria-hidden />} onClick={() => setTagging(chosen)}>
          Update tags
        </Button>
        <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(chosen)}>
          Delete selected
        </Button>
      </BulkBar>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Dashboards"
          rows={rows}
          rowKey={({ id }) => id}
          error={dashboards.error}
          onRetry={() => void dashboards.refetch()}
          sort={order}
          onSortChange={(next) => set({ sort: LIST_COLUMNS.find((column) => column === next.column), descending: next.descending || undefined })}
          selection={{ selected: new Set(picked), onChange: setPicked }}
          rowMenu={(row) => [
            { label: 'View', icon: <Eye size={14} aria-hidden />, href: `/project/${teamId}/dashboard/${row.id}` },
            { label: row.pinned ? 'Unpin' : 'Pin', icon: row.pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />, onSelect: () => change.mutate({ id: row.id, pinned: !row.pinned }) },
            { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => setDuplicating(row) },
            { label: 'Move to another folder', icon: <FolderInput size={14} aria-hidden />, onSelect: () => setMoving([row]) },
            {
              label: homepage.dashboard === row.id ? 'Your homepage' : 'Set as my homepage',
              icon: <House size={14} aria-hidden />,
              disabled: homepage.dashboard === row.id,
              onSelect: () => homepage.choose(row.id),
            },
            { label: 'Delete dashboard', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => setDeleting([row]) },
          ]}
          empty={
            isFiltered ? (
              <EmptyState title="No dashboard fits">Try another word or fewer filters.</EmptyState>
            ) : tab === 'mine' ? (
              <EmptyState title="You have made no dashboard yet" action={<Button onClick={create}>New dashboard</Button>} />
            ) : (
              <EmptyState icon={<LayoutDashboard size={20} aria-hidden />} title="No dashboards yet" action={<Button onClick={create}>New dashboard</Button>}>
                A dashboard shows insights next to each other. Start with a template or an empty one.
              </EmptyState>
            )
          }
          columns={columns}
        />
      </div>
      <DeletedDialog open={showsDeleted} onClose={() => setShowsDeleted(false)} />
      <NewDashboardDialog open={search.new === true} onClose={() => set({ new: undefined }, false)} />
      <TemplatesDialog open={search.templates === true} onClose={() => set({ templates: undefined }, false)} />
      {duplicating && <DuplicateDialog open dashboard={duplicating} onClose={() => setDuplicating(null)} />}
      {moving && (
        <MoveDialog
          items={moving.map(({ id }) => ({ type: THING, ref: String(id) }))}
          from={moving.length === 1 ? (folderOf.get(String(moving[0]!.id)) ?? '') : ''}
          onDone={clear}
          onClose={() => setMoving(null)}
        />
      )}
      {tagging && <BulkTagsDialog dashboards={tagging} onDone={clear} onClose={() => setTagging(null)} />}
      <DeleteDialog
        key={deleting ? deleting.map(({ id }) => id).join() : 'none'}
        open={deleting !== null}
        onClose={() => {
          setDeleting(null)
          remove.reset()
        }}
        dashboards={deleting ?? []}
        pending={remove.isPending}
        error={remove.error}
        onConfirm={(withInsights) => deleting && remove.mutate({ ids: deleting.map(({ id }) => id), withInsights })}
      />
    </>
  )
}
