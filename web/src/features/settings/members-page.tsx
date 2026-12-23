import { useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Plus, Trash2, UserMinus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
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
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { displayName, type Level, LEVELS, preflightQuery } from '@/features/auth/api'
import { formatRelative } from '@/lib/format'

import {
  createInvite,
  deleteInvite,
  invitesQuery,
  type Member,
  membersQuery,
  type PendingInvite,
  removeMember,
  resetMemberPassword,
  type ResetOptions,
  updateMember,
} from './api'

const LEVEL_OPTIONS = [
  { value: '1', level: LEVELS.member, label: 'Member', description: 'Uses projects and changes what is in them' },
  { value: '8', level: LEVELS.admin, label: 'Administrator', description: 'Also manages people, projects and settings' },
  { value: '15', level: LEVELS.owner, label: 'Owner', description: 'Also manages owners and deletes the organisation' },
] as const
type LevelValue = (typeof LEVEL_OPTIONS)[number]['value']

const toValue = (level: number) => String(level) as LevelValue
const toLevel = (value: LevelValue) => Number(value) as Level
const levelLabel = (level: number) => LEVEL_OPTIONS.find((option) => option.level === level)?.label ?? String(level)

export function MembersPage() {
  const { organization, canInvite } = useCurrentProject()
  const [inviting, setInviting] = useState(false)
  return (
    <>
      <PageHeader
        title="Members and invites"
        description={`People who can use the projects of ${organization.name}.`}
        actions={
          canInvite && (
            <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setInviting(true)}>
              Invite someone
            </Button>
          )
        }
      />
      <div className="flex flex-col gap-5">
        <Members />
        {canInvite && <Invites />}
      </div>
      {inviting && <InviteDialog onClose={() => setInviting(false)} />}
    </>
  )
}

const NO_OPTIONS: ResetOptions = { remove_second_factor: false, remove_api_keys: false }

function Members() {
  const me = useMe()
  const { organization, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const query = membersQuery(organization.id)
  const members = useQuery(query)
  const [removing, setRemoving] = useState<Member | null>(null)
  const [resetting, setResetting] = useState<Member | null>(null)
  const reset = useMutation({
    mutationFn: ({ member, options }: { member: Member; options: ResetOptions }) =>
      resetMemberPassword(organization.id, member.user.uuid, options),
    gcTime: 0,
    onSuccess: ({ link }, { member }) => {
      if (link != null) return
      setResetting(null)
      toast.success('Link sent', `${member.user.email} gets an e-mail to choose a new password.`)
    },
  })
  const [options, setOptions] = useState(NO_OPTIONS)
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
          <div className="flex items-center gap-1.5 font-medium">
            <span className="wrap-anywhere">{displayName(member.user)}</span>
            {isSelf(member) && <Badge>You</Badge>}
          </div>
          <div className="text-xs wrap-anywhere text-muted">{member.user.email}</div>
        </div>
      ),
    },
    {
      id: 'level',
      belowOnPhone: true,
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
      belowOnPhone: true,
      header: 'Second factor',
      sortValue: (member) => Number(member.is_2fa_enabled),
      cell: (member) => (member.is_2fa_enabled ? <Badge tone="success">On</Badge> : <Badge>Off</Badge>),
    },
    {
      id: 'joined',
      belowOnPhone: true,
      header: 'Joined',
      sortValue: (member) => member.joined_at,
      cell: (member) => <TimeAgo value={member.joined_at} />,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (member) => (
        <span className="inline-flex">
          {!isSelf(member) && canManage(member) && (
            <IconButton
              label={`New password for ${displayName(member.user)}`}
              size="sm"
              icon={<KeyRound size={14} aria-hidden />}
              onClick={() => {
                reset.reset()
                setOptions(NO_OPTIONS)
                setResetting(member)
              }}
            />
          )}
          {(isSelf(member) || canManage(member)) && !isLastOwner(member) && (
            <IconButton
              label={isSelf(member) ? `Leave ${organization.name}` : `Remove ${displayName(member.user)}`}
              size="sm"
              icon={<UserMinus size={14} aria-hidden />}
              onClick={() => {
                remove.reset()
                setRemoving(member)
              }}
            />
          )}
        </span>
      ),
    },
  ]
  const leaving = removing !== null && isSelf(removing)
  const resetLink = reset.data?.link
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
      <Dialog
        open={resetting !== null}
        onOpenChange={(open) => !open && setResetting(null)}
        title={`New password for ${resetting ? displayName(resetting.user) : 'member'}`}
        description={
          resetLink
            ? 'Pass this link on in a safe way. Whoever opens it first controls the account.'
            : 'Makes a link to choose a new password. It works once.'
        }
        sticky={Boolean(resetLink)}
        closable={!reset.isPending}
      >
        <div className="flex flex-col gap-4">
          {resetLink && <CopyField value={resetLink} label="reset link" />}
          {!resetLink && (
            <>
              <Checkbox
                label="Also remove the second factor"
                hint="Only if they lost their phone and the backup codes, and you are sure who is asking. Then the password alone is enough to sign in."
                checked={options.remove_second_factor}
                onChange={(remove_second_factor) => setOptions({ ...options, remove_second_factor })}
              />
              <Checkbox
                label="Also remove their API keys"
                hint="If someone else may have used the account. Scripts that use these keys stop working."
                checked={options.remove_api_keys}
                onChange={(remove_api_keys) => setOptions({ ...options, remove_api_keys })}
              />
              <p className="text-xs text-muted">This happens when they choose the new password, not before.</p>
            </>
          )}
          {reset.error && <Banner tone="danger">{reset.error.message}</Banner>}
          <DialogActions>
            {resetLink ? (
              <Button variant="primary" onClick={() => setResetting(null)}>
                Done
              </Button>
            ) : (
              <>
                <Button onClick={() => setResetting(null)} disabled={reset.isPending}>
                  Cancel
                </Button>
                <Button
                  variant="primary"
                  loading={reset.isPending}
                  onClick={() => resetting && reset.mutate({ member: resetting, options })}
                >
                  Make link
                </Button>
              </>
            )}
          </DialogActions>
        </div>
      </Dialog>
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
      cell: (invite) => <span className="font-medium wrap-anywhere">{invite.target_email}</span>,
    },
    { id: 'level', header: 'Role', sortValue: (invite) => invite.level, cell: (invite) => levelLabel(invite.level) },
    {
      id: 'state',
      belowOnPhone: true,
      header: 'State',
      cell: (invite) => 
        invite.is_expired ? (
          <Badge tone="warning">Expired</Badge>
        ) : (
          <span className="whitespace-nowrap">Expires {formatRelative(invite.expires_at)}</span>
        ),
    },
    {
      id: 'created',
      belowOnPhone: true,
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
  const { organization, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const [level, setLevel] = useState<LevelValue>('1')
  const [asLink, setAsLink] = useState(false)
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? true
  const invite = useMutation({
    mutationFn: ({ target_email }: { target_email: string }) =>
      createInvite(organization.id, { target_email, level: toLevel(level), send_email: canMail && !asLink }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: invitesQuery(organization.id).queryKey }),
    gcTime: 0,
  })
  const onOpenChange = (open: boolean) => !open && onClose()
  if (invite.data) {
    const { invite_link: link = null, target_email, emailing_attempt_made: sent } = invite.data
    return (
      <Dialog
        open
        sticky={link !== null}
        onOpenChange={onOpenChange}
        title={link !== null ? 'Pass on this link' : sent ? 'Invite sent' : 'The e-mail could not be sent'}
        {...(link !== null && { description: `Send it to ${target_email} yourself.` })}
      >
        <div className="flex flex-col gap-4">
          {link !== null ? (
            <>
              <CopyField value={link} label="invite link" />
              <Banner tone="warning">This is the only time you can see the link.</Banner>
            </>
          ) : sent ? (
            <p>{target_email} gets an e-mail with a link to join.</p>
          ) : (
            <Banner tone="danger">Invite {target_email} again, and choose to get a link instead.</Banner>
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
    <Dialog
      open
      closable={!invite.isPending}
      onOpenChange={onOpenChange}
      title={`Invite someone to ${organization.name}`}
    >
      <Form<{ target_email: string }> onSubmit={invite.mutate} error={invite.error}>
        <TextField label="E-mail" name="target_email" type="email" required autoComplete="off" />
        <Field label="Role" name="level">
          <Select
            options={LEVEL_OPTIONS.filter(
              (option) => isOwner || option.level < (isAdmin ? LEVELS.owner : LEVELS.admin),
            )}
            value={level}
            onChange={setLevel}
          />
        </Field>
        {canMail ? (
          <Checkbox label="Give me a link instead of sending an e-mail" checked={asLink} onChange={setAsLink} />
        ) : (
          <p className="text-muted">This server cannot send e-mail. You get a link to pass on.</p>
        )}
        <DialogActions>
          <Button onClick={onClose} disabled={invite.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={invite.isPending}>
            Create invite
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
