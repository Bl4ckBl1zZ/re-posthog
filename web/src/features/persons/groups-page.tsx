import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions, Navigate } from '@tanstack/react-router'
import { Building2, Pencil } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { type GroupType, useGroupTypes } from '@/components/property-filter/api'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import { type Group, renameGroupType, useGroups } from './api'
import { groupName, pluralOf } from './group-names'

const route = getRouteApi('/signed-in/project/$teamId/groups/$index')

/** Opens the first type, or says how to get one. */
export function AllGroupsPage() {
  const teamId = useTeamId()
  const types = useGroupTypes(teamId)
  const [first] = types.data ?? []
  if (first) {
    return <Navigate to="/project/$teamId/groups/$index" params={{ teamId, index: first.group_type_index }} replace />
  }
  if (types.error) return <ErrorState isPage error={types.error} onRetry={() => void types.refetch()} />
  if (!types.data) return <LoadingState />
  return (
    <>
      <PageHeader title="Groups" description="Companies, workspaces or anything else that several persons belong to." />
      <Panel>
        <EmptyState icon={<Building2 size={20} aria-hidden />} title="No groups yet">
          They appear once your app calls{' '}
          <code className="font-mono text-xs">posthog.group(&apos;company&apos;, &apos;acme&apos;)</code>.
        </EmptyState>
      </Panel>
    </>
  )
}

const COLUMNS: Column<Group>[] = [
  { id: 'name', header: 'Name', cell: (group) => <span className="font-medium wrap-anywhere">{groupName(group)}</span> },
  { id: 'key', header: 'Key', belowOnPhone: true, cell: (group) => <span className="font-mono text-xs wrap-anywhere">{group.group_key}</span> },
  { id: 'created', header: 'First seen', belowOnPhone: true, cell: (group) => <TimeAgo value={group.created_at} /> },
]

export function GroupsPage() {
  const teamId = useTeamId()
  const { index } = route.useParams()
  const types = useGroupTypes(teamId)
  const type = types.data?.find((item) => item.group_type_index === index)
  const [renaming, setRenaming] = useState(false)
  const title = type ? pluralOf(type) : 'Groups'
  return (
    <>
      <PageHeader
        title={title}
        description="Properties and people of each group."
        actions={
          type && (
            <Button icon={<Pencil size={14} aria-hidden />} onClick={() => setRenaming(true)}>
              Rename type
            </Button>
          )
        }
      />
      {types.data && types.data.length > 1 && (
        <nav aria-label="Group types" className="mb-4 flex gap-4 overflow-x-auto border-b border-line">
          {types.data.map((item) => (
            <Link
              key={item.group_type_index}
              to="/project/$teamId/groups/$index"
              params={{ teamId, index: item.group_type_index }}
              className="-mb-px flex h-9 shrink-0 items-center border-b-2 border-transparent font-medium text-muted hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text"
            >
              {pluralOf(item)}
            </Link>
          ))}
        </nav>
      )}
      <GroupList key={`list-${index}`} index={index} title={title} />
      {type && <RenameType key={`name-${index}`} type={type} open={renaming} onClose={() => setRenaming(false)} />}
    </>
  )
}

function GroupList({ index, title }: { index: number; title: string }) {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(search.q ?? '')
  const q = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: { q: q || undefined }, replace: true })
  }, [navigate, q])
  const groups = useGroups(teamId, index, q)
  return (
    <>
      <div className="mb-3 w-full sm:w-96">
        <Input type="search" aria-label="Search groups" placeholder="Search by name or key" value={text} onValueChange={setText} />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label={title}
          columns={COLUMNS}
          rows={groups.rows}
          rowKey={(group) => group.group_key}
          rowLink={(group) =>
            linkOptions({
              to: '/project/$teamId/groups/$index/$groupKey',
              params: { teamId, index, groupKey: group.group_key },
            })
          }
          error={groups.error}
          onRetry={groups.refetch}
          more={groups.more}
          empty={<EmptyState title={q ? 'Nothing found' : 'No groups of this type'} />}
        />
      </div>
    </>
  )
}

function RenameType({ type, open, onClose }: { type: GroupType; open: boolean; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const rename = useMutation({
    mutationFn: ({ singular, plural }: { singular: string; plural: string }) =>
      renameGroupType(teamId, type.group_type_index, singular.trim() || null, plural.trim() || null),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['group-types', teamId] })
      toast.success('Renamed')
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Rename ${type.group_type}`}
      description="Only how this app calls it. Your code keeps using the same name."
    >
      <Form<{ singular: string; plural: string }> onSubmit={rename.mutate} error={rename.error}>
        <TextField label="One" name="singular" placeholder="Company" defaultValue={type.name_singular ?? ''} />
        <TextField label="Several" name="plural" placeholder="Companies" defaultValue={type.name_plural ?? ''} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={rename.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
