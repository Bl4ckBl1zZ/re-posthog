import { useQuery, useQueryClient } from '@tanstack/react-query'
import { linkOptions, useNavigate, useSearch } from '@tanstack/react-router'
import { Copy, Ellipsis, Pin, PinOff, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import { dashboardsKey, dashboardsQuery, type DashboardChange, type DashboardSummary, updateDashboard } from './api'
import { DuplicateDialog, NewDashboardDialog } from './dialogs'

export function DashboardsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { search = '' } = useSearch({ from: '/signed-in/project/$teamId/dashboard' })
  const navigate = useNavigate({ from: '/project/$teamId/dashboard' })
  const dashboards = useQuery(dashboardsQuery(teamId, useSettled(search.trim())))
  const [creating, setCreating] = useState(false)
  const [duplicating, setDuplicating] = useState<DashboardSummary | null>(null)
  const [deleting, setDeleting] = useState<DashboardSummary | null>(null)
  const change = useMutation({
    mutationFn: ({ id, ...body }: DashboardChange & { id: number }) => updateDashboard(teamId, id, body),
    onSuccess: () => client.invalidateQueries({ queryKey: dashboardsKey(teamId) }),
  })
  const pin = ({ id, pinned }: DashboardSummary) =>
    change.mutate({ id, pinned: !pinned }, { onError: (error) => toast.error('This could not be saved', error.message) })
  const add = (
    <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
      New dashboard
    </Button>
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
      <Panel flush>
        <DataTable
          label="Dashboards"
          rows={dashboards.data?.results}
          rowKey={({ id }) => id}
          error={dashboards.error}
          onRetry={() => void dashboards.refetch()}
          rowLink={({ id }) =>
            linkOptions({
              to: '/project/$teamId/dashboard/$dashboardId',
              params: { teamId, dashboardId: id },
            })
          }
          empty={
            search === '' ? (
              <EmptyState title="No dashboards yet">A dashboard shows insights next to each other. Start with a template or an empty one.</EmptyState>
            ) : (
              <EmptyState title="No dashboard fits">Try another word.</EmptyState>
            )
          }
          columns={[
            {
              id: 'name',
              header: 'Name',
              sortValue: ({ name }) => name,
              cell: ({ name, pinned, is_shared }) => (
                <span className="flex flex-wrap items-center gap-2">
                  {name || 'Untitled'}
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
                  <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(row)}>
                    Delete
                  </MenuItem>
                </Menu>
              ),
            },
          ]}
        />
      </Panel>
      <NewDashboardDialog open={creating} onClose={() => setCreating(false)} />
      {duplicating && <DuplicateDialog open dashboard={duplicating} onClose={() => setDuplicating(null)} />}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title={`Delete ${deleting?.name ?? 'dashboard'}?`}
        confirmLabel="Delete dashboard"
        pending={change.isPending}
        error={change.error}
        onConfirm={() =>
          deleting &&
          change.mutate(
            { id: deleting.id, deleted: true },
            {
              onSuccess: () => {
                setDeleting(null)
                toast.success('Dashboard deleted')
              },
            },
          )
        }
      >
        Links to it stop working. Its insights stay.
      </ConfirmDialog>
    </>
  )
}
