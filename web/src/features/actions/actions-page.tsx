import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { Copy, Ellipsis, MousePointerClick, Pin, PinOff, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { IconButton, LinkButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import { type Action, actionsQuery, describeStep, duplicateAction, updateAction } from './api'

export function ActionsPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { search = '' } = useSearch({ from: '/signed-in/project/$teamId/actions' })
  const actions = useQuery(actionsQuery(teamId, useSettled(search.trim())))
  const [deleting, setDeleting] = useState<Action | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['actions', teamId] })
  const change = useMutation({
    mutationFn: ({ id, ...body }: { id: number; pinned_at?: string | null; deleted?: boolean }) =>
      updateAction(teamId, id, body),
    onSuccess: async (_, { deleted }) => {
      setDeleting(null)
      await refresh()
      if (deleted) toast.success('Action deleted')
    },
    onError: (error, { deleted }) => {
      if (!deleted) toast.error(error.message)
    },
  })
  const duplicate = useMutation({
    mutationFn: (id: number) => duplicateAction(teamId, id),
    onSuccess: async (copy) => {
      await refresh()
      await navigate({ to: '/project/$teamId/actions/$actionId', params: { teamId, actionId: String(copy.id) } })
    },
    onError: (error) => toast.error(error.message),
  })

  const columns: Column<Action>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (action) => (
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <Link
              to="/project/$teamId/actions/$actionId"
              params={{ teamId, actionId: String(action.id) }}
              className="font-medium wrap-anywhere hover:underline"
            >
              {action.name}
            </Link>
            {action.pinned_at !== null && <Badge>Pinned</Badge>}
          </div>
          {action.description !== '' && <p className="truncate text-xs text-muted">{action.description}</p>}
        </div>
      ),
      sortValue: (action) => action.name,
    },
    {
      id: 'steps',
      header: 'Matches',
      belowOnPhone: true,
      cell: (action) =>
        action.steps.length === 0 ? (
          <span className="text-muted">Every event</span>
        ) : (
          <span className="text-muted wrap-anywhere">{action.steps.map(describeStep).join(' or ')}</span>
        ),
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      cell: (action) => action.created_by?.first_name || action.created_by?.email || '–',
      sortValue: (action) => action.created_by?.first_name ?? action.created_by?.email,
    },
    {
      id: 'updated_at',
      header: 'Changed',
      belowOnPhone: true,
      cell: (action) => <TimeAgo value={action.updated_at} />,
      sortValue: (action) => action.updated_at,
    },
    {
      id: 'more',
      header: 'More',
      hideHeader: true,
      align: 'right',
      width: '6rem',
      cell: (action) => (
        <div className="flex justify-end">
          <IconButton
            label={`${action.pinned_at === null ? 'Pin' : 'Unpin'} ${action.name}`}
            icon={action.pinned_at === null ? <Pin size={14} aria-hidden /> : <PinOff size={14} aria-hidden />}
            onClick={() =>
              change.mutate({ id: action.id, pinned_at: action.pinned_at === null ? new Date().toISOString() : null })
            }
          />
          <Menu
            align="end"
            trigger={<IconButton label={`More for ${action.name}`} icon={<Ellipsis size={16} aria-hidden />} />}
          >
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => duplicate.mutate(action.id)}>
              Duplicate
            </MenuItem>
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(action)}>
              Delete
            </MenuItem>
          </Menu>
        </div>
      ),
    },
  ]
  const newButton = (
    <LinkButton
      variant="primary"
      icon={<Plus size={14} aria-hidden />}
      to="/project/$teamId/actions/new"
      params={{ teamId }}
    >
      New action
    </LinkButton>
  )
  return (
    <>
      <PageHeader
        title="Actions"
        description="One name for events that mean the same, such as a click on any of the buttons that buy."
        actions={newButton}
      />
      <div className="mb-3 sm:max-w-72">
        <TextField
          label="Search actions"
          hideLabel
          type="search"
          placeholder="Search actions"
          value={search}
          onValueChange={(text) =>
            void navigate({
              to: '/project/$teamId/actions',
              params: { teamId },
              search: { search: text === '' ? undefined : text },
              replace: true,
            })
          }
        />
      </div>
      <Panel flush>
        <DataTable
          label="Actions"
          columns={columns}
          rows={actions.data?.results}
          rowKey={(action) => action.id}
          error={actions.error}
          onRetry={() => void actions.refetch()}
          empty={
            search === '' ? (
              <EmptyState icon={<MousePointerClick size={20} aria-hidden />} title="No actions yet">
                Use actions in insights, funnels and cohorts in place of single events.
              </EmptyState>
            ) : (
              <EmptyState title="Nothing found">No action has this in its name or description.</EmptyState>
            )
          }
        />
      </Panel>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title="Delete action"
        confirmLabel="Delete action"
        pending={change.isPending}
        error={change.error}
        onConfirm={() => deleting && change.mutate({ id: deleting.id, deleted: true })}
      >
        Insights and cohorts that use {deleting?.name} stop working. The events stay.
      </ConfirmDialog>
    </>
  )
}
