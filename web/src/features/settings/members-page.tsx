import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2, UserMinus } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject, useMe } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { displayName, type Level, LEVELS } from '@/features/auth/api'

import {
  createInvite,
  deleteInvite,
  invitesQuery,
  type Member,
  membersQuery,
  type PendingInvite,
  removeMember,
  updateMember,
} from './api'

const LEVEL_OPTIONS = [
  { value: '1', level: LEVELS.member, label: 'Member', description: 'Uses projects and changes what is in them' },
  { value: '8', level: LEVELS.admin, label: 'Administrator', description: 'Also manages people, projects and settings' },
  { value: '15', level: LEVELS.owner, label: 'Owner', description: 'Also manages owners and deletes the organisation' },
] as const
type LevelValue = (typeof LEVEL_OPTIONS)[number]['value']

const toValue = (level: Level) => String(level) as LevelValue
const toLevel = (value: LevelValue) => Number(value) as Level
const levelLabel = (level: Level) => LEVEL_OPTIONS.find((option) => option.level === level)?.label ?? String(level)

export function MembersPage() {
  const { organization, isAdmin } = useCurrentProject()
  const [inviting, setInviting] = useState(false)
  return (
    <>
      <PageHeader
        title="Members and invites"
        description={`People who can use the projects of ${organization.name}.`}
        actions={
          isAdmin && (
            <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setInviting(true)}>
              Invite someone
            </Button>
          )
        }
      />
      <div className="flex flex-col gap-5">
        <Members />
        {isAdmin && <Invites />}
      </div>
      {inviting && <InviteDialog onClose={() => setInviting(false)} />}
    </>
  )
}

function Members() {
  const me = useMe()
  const { organization, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const query = membersQuery(organization.id)
  const members = useQuery(query)
  const [removing, setRemoving] = useState<Member | null>(null)
  const change = useMutation({
    mutationFn: ({ member, level }: { member: Member; level: Level }) =>
      updateMember(organization.id, member.user.uuid, level),
    onSuccess: async (_, { member, level }) => {
      await queryClient.invalidateQueries({ queryKey: query.queryKey })
      toast.success(`${displayName(member.user)} is now ${levelLabel(level).toLowerCase()}`)
    },
    onError: (error) => toast.error('Could not change the role', error.message),
  })
  const remove = useMutation({
    mutationFn: (member: Member) => removeMember(organization.id, member.user.uuid),
    onSuccess: async (_, member) => {
      if (member.user.uuid === me.uuid) return window.location.assign('/')
      await queryClient.invalidateQueries({ queryKey: query.queryKey })
      setRemoving(null)
      toast.success(`${displayName(member.user)} was removed`)
    },
  })

  /** Nobody changes people above them, and the last owner has to stay. */
  const owners = members.data?.filter((member) => member.level === LEVELS.owner).length ?? 0
  const isLastOwner = (member: Member) => member.level === LEVELS.owner && owners === 1
  const isSelf = (member: Member) => member.user.uuid === me.uuid
  const canManage = (member: Member) => isAdmin && (isOwner || member.level < LEVELS.owner)

  const columns: Column<Member>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: (member) => displayName(member.user),
      cell: (member) => (
        <div>
          <div className="flex items-center gap-1.5 font-medium whitespace-nowrap">
            {displayName(member.user)}
            {isSelf(member) && <Badge>You</Badge>}
          </div>
          <div className="text-xs text-muted">{member.user.email}</div>
        </div>
      ),
    },
    {
      id: 'level',
      header: 'Role',
      sortValue: (member) => member.level,
      cell: (member) =>
        canManage(member) && !isSelf(member) ? (
          <Select
            aria-label={`Role of ${displayName(member.user)}`}
            inline
            options={LEVEL_OPTIONS.filter((option) => isOwner || option.level < LEVELS.owner)}
            value={toValue(member.level)}
            onChange={(value) => change.mutate({ member, level: toLevel(value) })}
          />
        ) : (
          levelLabel(member.level)
        ),
    },
    {
      id: 'second-factor',
      header: 'Second factor',
      sortValue: (member) => Number(member.is_2fa_enabled),
      cell: (member) => (member.is_2fa_enabled ? <Badge tone="success">On</Badge> : <Badge>Off</Badge>),
    },
    {
      id: 'login',
      header: 'Last sign-in',
      sortValue: (member) => member.last_login,
      cell: (member) => <TimeAgo value={member.last_login} />,
    },
    {
      id: 'joined',
      header: 'Joined',
      sortValue: (member) => member.joined_at,
      cell: (member) => <TimeAgo value={member.joined_at} />,
    },
    {
      id: 'remove',
      header: 'Remove',
      hideHeader: true,
      align: 'right',
      cell: (member) =>
        (isSelf(member) || canManage(member)) &&
        !isLastOwner(member) && (
          <IconButton
            label={isSelf(member) ? `Leave ${organization.name}` : `Remove ${displayName(member.user)}`}
            size="sm"
            icon={<UserMinus size={14} aria-hidden />}
            onClick={() => {
              remove.reset()
              setRemoving(member)
            }}
          />
        ),
    },
  ]
  const leaving = removing !== null && isSelf(removing)
  return (
    <Panel title="Members" flush>
      <DataTable
        label="Members"
        columns={columns}
        rows={members.data}
        rowKey={(member) => member.id}
        error={members.error}
        onRetry={() => void members.refetch()}
        defaultSort={{ column: 'name', descending: false }}
      />
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={leaving ? `Leave ${organization.name}?` : `Remove ${removing ? displayName(removing.user) : 'member'}?`}
        confirmLabel={leaving ? 'Leave' : 'Remove'}
        onConfirm={() => removing && remove.mutate(removing)}
        pending={remove.isPending}
        error={remove.error}
      >
        {leaving ? 'You lose' : 'They lose'} access to all projects at once, also with API keys. What{' '}
        {leaving ? 'you' : 'they'} made stays. A new invite brings {leaving ? 'you' : 'them'} back.
      </ConfirmDialog>
    </Panel>
  )
}

function Invites() {
  const { organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const query = invitesQuery(organization.id)
  const invites = useQuery(query)
  const [deleting, setDeleting] = useState<PendingInvite | null>(null)
  const remove = useMutation({
    mutationFn: (invite: PendingInvite) => deleteInvite(organization.id, invite.id),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: query.queryKey })
      setDeleting(null)
      toast.success('Invite deleted')
    },
  })
  const columns: Column<PendingInvite>[] = [
    {
      id: 'email',
      header: 'E-mail',
      sortValue: (invite) => invite.target_email,
      cell: (invite) => <span className="font-medium">{invite.target_email}</span>,
    },
    { id: 'level', header: 'Role', sortValue: (invite) => invite.level, cell: (invite) => levelLabel(invite.level) },
    {
      id: 'state',
      header: 'State',
      cell: (invite) => (invite.is_expired ? <Badge tone="warning">Expired</Badge> : <Badge>Waiting</Badge>),
    },
    {
      id: 'created',
      header: 'Sent',
      sortValue: (invite) => invite.created_at,
      cell: (invite) => <TimeAgo value={invite.created_at} />,
    },
    {
      id: 'delete',
      header: 'Delete',
      hideHeader: true,
      align: 'right',
      cell: (invite) => (
        <IconButton
          label={`Delete invite for ${invite.target_email}`}
          size="sm"
          icon={<Trash2 size={14} aria-hidden />}
          onClick={() => {
            remove.reset()
            setDeleting(invite)
          }}
        />
      ),
    },
  ]
  return (
    <Panel title="Open invites" flush>
      <DataTable
        label="Open invites"
        columns={columns}
        rows={invites.data}
        rowKey={(invite) => invite.id}
        error={invites.error}
        onRetry={() => void invites.refetch()}
        defaultSort={{ column: 'created', descending: true }}
        empty={<EmptyState title="No open invites">Invites appear here until they are accepted.</EmptyState>}
      />
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title="Delete this invite?"
        confirmLabel="Delete invite"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        The link for {deleting?.target_email} stops working.
      </ConfirmDialog>
    </Panel>
  )
}

function InviteDialog({ onClose }: { onClose: () => void }) {
  const { organization, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const [level, setLevel] = useState<LevelValue>('1')
  const invite = useMutation({
    mutationFn: ({ target_email }: { target_email: string }) =>
      createInvite(organization.id, { target_email, level: toLevel(level) }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: invitesQuery(organization.id).queryKey }),
    gcTime: 0,
  })
  const onOpenChange = (open: boolean) => !open && onClose()
  if (invite.data) {
    const { token, target_email, emailing_attempt_made: sent } = invite.data
    return (
      <Dialog
        open
        sticky
        onOpenChange={onOpenChange}
        title={sent ? 'Invite sent' : 'Pass on this link'}
        description={
          sent
            ? `${target_email} gets an e-mail with a link. You can also pass it on yourself.`
            : `This server cannot send e-mail. Send this link to ${target_email} yourself.`
        }
      >
        <div className="flex flex-col gap-4">
          {token !== undefined && (
            <>
              <CopyField value={`${window.location.origin}/signup/${token}`} label="invite link" />
              <Banner tone="warning">This is the only time you can see the link.</Banner>
            </>
          )}
          <DialogActions>
            <Button variant="primary" onClick={onClose}>
              Done
            </Button>
          </DialogActions>
        </div>
      </Dialog>
    )
  }
  return (
    <Dialog open onOpenChange={onOpenChange} title={`Invite someone to ${organization.name}`}>
      <Form<{ target_email: string }> onSubmit={invite.mutate} error={invite.error}>
        <TextField label="E-mail" name="target_email" type="email" required autoComplete="off" />
        <Field label="Role" name="level">
          <Select
            options={LEVEL_OPTIONS.filter((option) => isOwner || option.level < LEVELS.owner)}
            value={level}
            onChange={setLevel}
          />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={invite.isPending}>
            Create invite
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
