import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { ArchiveRestore, Copy, Ellipsis, Pin, PinOff, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { TextField } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { dashboardsKey, dashboardsQuery, type DashboardChange, type DashboardSummary, deleteDashboards, updateDashboard } from './api'
import { DeletedDialog, DeleteDialog, DuplicateDialog, NewDashboardDialog, useRestore } from './dialogs'

const NONE: ReadonlySet<number> = new Set()

export function DashboardsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { search = '' } = useSearch({ from: '/signed-in/project/$teamId/dashboard' })
  const navigate = useNavigate({ from: '/project/$teamId/dashboard' })
  const dashboards = useQuery(dashboardsQuery(teamId, useSettled(search.trim())))
  const [creating, setCreating] = useState(false)
  const [showsDeleted, setShowsDeleted] = useState(false)
  const restore = useRestore()
  const [duplicating, setDuplicating] = useState<DashboardSummary | null>(null)
  const [deleting, setDeleting] = useState<readonly DashboardSummary[] | null>(null)
  const [picked, setPicked] = useState(NONE)
  const rows = dashboards.data?.results
  // Those that a search has hidden do not count: nobody would see what is deleted.
  const chosen = rows?.filter(({ id }) => picked.has(id)) ?? []
  const toggle = (id: number) => {
    const next = new Set(picked)
    if (!next.delete(id)) next.add(id)
    setPicked(next)
  }
  const change = useMutation({
    mutationFn: ({ id, ...body }: DashboardChange & { id: number }) => updateDashboard(teamId, id, body),
    onSuccess: () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) }),
  })
  const remove = useMutation({
    mutationFn: ({ ids, withInsights }: { ids: number[]; withInsights: boolean }) => deleteDashboards(teamId, ids, withInsights),
    onSuccess: ({ deleted, skipped }) => {
      setDeleting(null)
      setPicked(NONE)
      const gone = skipped.length > 0 ? `. ${plural(skipped.length, 'dashboard')} had already been deleted` : ''
      const text = (deleted.length === 1 ? 'Dashboard deleted' : `${plural(deleted.length, 'dashboard')} deleted`) + gone
      if (deleted.length === 0) toast.success(text)
      else toast.undoable(text, () => restore.mutate(deleted))
    },
    // Also after an error: a part of many can be done.
    onSettled: () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) }),
  })
  const pin = ({ id, pinned }: DashboardSummary) =>
    change.mutate({ id, pinned: !pinned }, { onError: (error) => toast.error('This could not be saved', error.message) })
  const add = (
    <>
      <Button icon={<ArchiveRestore size={14} aria-hidden />} onClick={() => setShowsDeleted(true)}>
        Recently deleted
      </Button>
      <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
        New dashboard
      </Button>
    </>
  )
  return (
    <>
      <PageHeader title="Dashboards" description="Insights next to each other, for a topic or a team." actions={add} />
      <div className="mb-3 max-w-80">
        <TextField
          label="Search dashboards"
          hideLabel
          placeholder="Search by name, description or tag"
          value={search}
          onValueChange={(next) => void navigate({ search: { search: next === '' ? undefined : next }, replace: true })}
        />
      </div>
      {chosen.length > 0 && (
        <div role="group" aria-label="Selected dashboards" className="mb-3 flex flex-wrap items-center gap-2 rounded-lg border border-line bg-surface px-4 py-2">
          <span className="mr-2 font-medium">{plural(chosen.length, 'dashboard')} selected</span>
          {rows && chosen.length < rows.length && <Button onClick={() => setPicked(new Set(rows.map(({ id }) => id)))}>Select all {rows.length}</Button>}
          <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(chosen)}>
            Delete
          </Button>
          <Button variant="ghost" onClick={() => setPicked(NONE)}>
            Clear
          </Button>
        </div>
      )}
      <Panel flush>
        <DataTable
          label="Dashboards"
          rows={rows}
          rowKey={({ id }) => id}
          error={dashboards.error}
          onRetry={() => void dashboards.refetch()}
          empty={
            search === '' ? (
              <EmptyState title="No dashboards yet">A dashboard shows insights next to each other. Start with a template or an empty one.</EmptyState>
            ) : (
              <EmptyState title="No dashboard fits">Try another word.</EmptyState>
            )
          }
          columns={[
            {
              id: 'pick',
              header: 'Select',
              hideHeader: true,
              width: '2rem',
              cell: ({ id, name }) => (
                <input
                  type="checkbox"
                  aria-label={`Select ${name || 'Untitled'}`}
                  checked={picked.has(id)}
                  onChange={() => toggle(id)}
                  className="block size-4 accent-accent"
                />
              ),
            },
            {
              id: 'name',
              header: 'Name',
              sortValue: ({ name }) => name,
              cell: ({ id, name, pinned, is_shared }) => (
                <span className="flex flex-wrap items-center gap-2">
                  <Link
                    to="/project/$teamId/dashboard/$dashboardId"
                    params={{ teamId, dashboardId: id }}
                    className="rounded-sm font-medium wrap-anywhere text-accent hover:underline"
                  >
                    {name || 'Untitled'}
                  </Link>
                  {pinned && <Badge>Pinned</Badge>}
                  {is_shared && <Badge tone="info">Shared</Badge>}
                </span>
              ),
            },
            {
              id: 'tags',
              header: 'Tags',
              belowOnPhone: true,
              cell: ({ tags }) => tags.length > 0 && (
                <span className="flex flex-wrap gap-1">
                  {tags.map((tag) => (
                    <Badge key={tag}>{tag}</Badge>
                  ))}
                </span>
              ),
            },
            {
              id: 'created_by',
              header: 'Created by',
              belowOnPhone: true,
              sortValue: ({ created_by }) => created_by?.first_name || created_by?.email,
              cell: ({ created_by }) => created_by?.first_name || created_by?.email || '',
            },
            {
              id: 'last_accessed_at',
              header: 'Last opened',
              sortValue: ({ last_accessed_at }) => last_accessed_at,
              cell: ({ last_accessed_at }) => <TimeAgo value={last_accessed_at} />,
            },
            {
              id: 'actions',
              header: 'Actions',
              hideHeader: true,
              align: 'right',
              cell: (row) => (
                <Menu
                  align="end"
                  trigger={<IconButton size="sm" label={`Options of ${row.name}`} icon={<Ellipsis size={14} aria-hidden />} />}
                >
                  <MenuItem icon={row.pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />} onSelect={() => pin(row)}>
                    {row.pinned ? 'Unpin' : 'Pin'}
                  </MenuItem>
                  <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => setDuplicating(row)}>
                    Duplicate
                  </MenuItem>
                  <MenuSeparator />
                  <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting([row])}>
                    Delete
                  </MenuItem>
                </Menu>
              ),
            },
          ]}
        />
      </Panel>
      <DeletedDialog open={showsDeleted} onClose={() => setShowsDeleted(false)} />
      <NewDashboardDialog open={creating} onClose={() => setCreating(false)} />
      {duplicating && <DuplicateDialog open dashboard={duplicating} onClose={() => setDuplicating(null)} />}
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
