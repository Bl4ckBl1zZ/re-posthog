import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { Dialog, DialogActions } from '@/components/dialog'
import { Select } from '@/components/select'
import { ErrorState, LoadingState, Skeleton } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { displayName } from '@/features/auth/api'

import {
  type Belonging,
  belongingsQuery,
  type Member,
  membersQuery,
  projectAccessQuery,
  removeMember,
  removeProjectMember,
  resetMemberPassword,
  setProjectMember,
} from './api'
import { type Access, accessOf, type Listed } from './project-access'

// --- Projects of a member --------------------------------------------------------------

const SOURCES: Record<Access['source'], string> = {
  organisation: 'As administrator of the organisation',
  open: 'The project is open to all members',
  listed: 'Given for this project',
  none: 'The project is private',
}

/** Which projects somebody can open and why, with a choice where it was made for the project. */
export function ProjectAccessDialog({ member, listed, error, onClose }: { member: Member; listed: Listed[] | undefined; error: Error | null; onClose: () => void }) {
  const { organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const name = displayName(member.user)
  const change = useMutation({
    mutationFn: ({ project, role }: { project: number; role: Access['role'] }) =>
      role === 'none' ? removeProjectMember(project, member.user.uuid) : setProjectMember(project, member.user.uuid, role === 'admin'),
    onSuccess: async (_, { project }) => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: projectAccessQuery(organization.id).queryKey }),
        queryClient.invalidateQueries({ queryKey: ['project-members', project] }),
      ])
      toast.success('Project access saved')
    },
    onError: (error) => void toast.error('The access was not changed', error.message),
  })
  const columns: Column<Access>[] = [
    { id: 'project', header: 'Project', cell: ({ project }) => <span className="font-medium">{project.name}</span> },
    {
      id: 'access',
      header: 'Access',
      cell: ({ project, role, source }) => (
        <span className="flex flex-col items-start gap-0.5 py-1">
          {source === 'organisation' ? (
            'Administrator'
          ) : (
            <Select
              aria-label={`Access to ${project.name}`}
              inline
              options={[
                // Nobody can be kept out of an open project.
                ...(project.is_private ? [{ value: 'none' as const, label: 'No access' }] : []),
                { value: 'member' as const, label: 'Member' },
                { value: 'admin' as const, label: 'Administrator' },
              ]}
              value={role}
              onChange={(next: Access['role']) => {
                if (next === role) return
                // In an open project everybody is a member without being listed.
                change.mutate({ project: project.id, role: next === 'member' && !project.is_private ? 'none' : next })
              }}
              disabled={change.isPending}
            />
          )}
          <span className="text-xs text-muted">{SOURCES[source]}</span>
        </span>
      ),
    },
  ]
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => !open && onClose()}
      title={`Project access for ${name}`}
      description="Each change is saved at once. Administrators of a project manage its settings and who can open it."
    >
      {error ? (
        <ErrorState error={error} />
      ) : listed ? (
        <DataTable label="Project access" columns={columns} rows={accessOf(member, organization.projects, listed)} rowKey={({ project }) => project.id} />
      ) : (
        <LoadingState />
      )}
    </Dialog>
  )
}

// --- A new password ----------------------------------------------------------------------

/** For somebody who cannot sign in any more. */
export function PasswordDialog({ member, onClose }: { member: Member; onClose: () => void }) {
  const { organization } = useCurrentProject()
  const [options, setOptions] = useState({ remove_second_factor: false, remove_api_keys: false })
  const reset = useMutation({
    mutationFn: () => resetMemberPassword(organization.id, member.user.uuid, options),
    gcTime: 0,
    onSuccess: ({ link }) => {
      if (link != null) return
      toast.success('Link sent', `${member.user.email} gets an e-mail to choose a new password.`)
      onClose()
    },
  })
  const link = reset.data?.link
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={`New password for ${displayName(member.user)}`}
      description={
        link
          ? 'Pass this link on in a safe way. Whoever opens it first controls the account.'
          : 'Makes a link to choose a new password. It works once.'
      }
      sticky={Boolean(link)}
      closable={!reset.isPending}
    >
      <div className="flex flex-col gap-4">
        {link && <CopyField value={link} label="reset link" />}
        {!link && (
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
          {link ? (
            <Button variant="primary" onClick={onClose}>
              Done
            </Button>
          ) : (
            <>
              <Button onClick={onClose} disabled={reset.isPending}>
                Cancel
              </Button>
              <Button variant="primary" loading={reset.isPending} onClick={() => reset.mutate()}>
                Make link
              </Button>
            </>
          )}
        </DialogActions>
      </div>
    </Dialog>
  )
}

// --- Leaving -----------------------------------------------------------------------------

function BelongingLink({ item }: { item: Belonging }) {
  const teamId = item.team_id
  const name = item.name || (item.scope === 'Replay' ? 'Recording' : 'Without a name')
  const look = 'font-medium text-accent hover:underline'
  if (item.scope === 'Replay') return <span className="font-medium">{name}</span>
  // A subscription has the address of what it sends: a number for a dashboard, or else an insight.
  if (/^\d+$/.test(item.item_id)) {
    return (
      <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: Number(item.item_id) }} className={look}>
        {name}
      </Link>
    )
  }
  return (
    <Link to="/project/$teamId/insights/$shortId" params={{ teamId, shortId: item.item_id }} className={look}>
      {name}
    </Link>
  )
}

const BELONGINGS: Column<Belonging>[] = [
  { id: 'name', header: 'Name', cell: (item) => <BelongingLink item={item} /> },
  { id: 'project', header: 'Project', belowOnPhone: true, cell: ({ project_name }) => project_name },
  { id: 'created', header: 'Created', belowOnPhone: true, cell: ({ created_at }) => <TimeAgo value={created_at} /> },
]

function Part({ title, about, children }: { title: string; about: string; children: ReactNode }) {
  return (
    <section aria-label={title}>
      <h3 className="font-semibold">{title}</h3>
      <p className="mb-2 text-warning">{about}</p>
      <div className="rounded-md border border-line">{children}</div>
    </section>
  )
}

/** Asks before somebody leaves, and says what goes on without them and what stops. */
export function LeaveDialog({ member, isSelf, onClose }: { member: Member; isSelf: boolean; onClose: () => void }) {
  const { organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const name = displayName(member.user)
  const found = useQuery(belongingsQuery(organization.id, member.user.uuid))
  const [isRead, setRead] = useState(false)
  const remove = useMutation({
    mutationFn: () => removeMember(organization.id, member.user.uuid),
    onSuccess: async () => {
      if (isSelf) return window.location.assign('/')
      await queryClient.invalidateQueries({ queryKey: membersQuery(organization.id).queryKey })
      toast.success(`${name} was removed`)
      onClose()
    },
  })
  const { shared = [], subscriptions = [], api_keys: keys = [] } = found.data ?? {}
  const goesOn = shared.length + subscriptions.length
  const hasAny = goesOn + keys.length > 0
  const mustRead = goesOn > 0
  return (
    <Dialog
      open
      size={hasAny ? 'lg' : 'sm'}
      closable={!remove.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={isSelf ? 'Leave organisation?' : `Remove ${name} from the organisation?`}
    >
      <div className="flex flex-col gap-5">
        <p>
          {isSelf ? 'You lose' : 'They lose'} access to all projects of {organization.name} at once, also with API keys. What{' '}
          {isSelf ? 'you' : 'they'} made stays. A new invite brings {isSelf ? 'you' : 'them'} back.
        </p>
        {found.isPending && <Skeleton className="h-12 w-full" />}
        {found.error && (
          <Banner tone="warning">
            The list of links, subscriptions and keys could not be loaded: {found.error.message}{' '}
            <button type="button" className="font-medium underline" onClick={() => void found.refetch()}>
              Try again
            </button>
          </Banner>
        )}
        {shared.length > 0 && (
          <Part title="Shared publicly" about="Whoever has these links can still open them.">
            <DataTable label="Shared publicly" columns={BELONGINGS} rows={shared} rowKey={({ scope, item_id, created_at }) => `${scope} ${item_id} ${created_at}`} />
          </Part>
        )}
        {subscriptions.length > 0 && (
          <Part title="Subscriptions" about="These go on sending charts to the same people.">
            <DataTable label="Subscriptions" columns={BELONGINGS} rows={subscriptions} rowKey={({ item_id, created_at }) => `${item_id} ${created_at}`} />
          </Part>
        )}
        {keys.length > 0 && (
          <Part title="Personal API keys" about="These lose this organisation at once. Look first at what uses them.">
            <DataTable
              label="Personal API keys"
              columns={[
                {
                  id: 'label',
                  header: 'Name',
                  cell: ({ label, mask_value }) => (
                    <span>
                      <span className="font-medium">{label}</span> <code className="font-mono text-xs text-muted">{mask_value}</code>
                    </span>
                  ),
                },
                { id: 'used', header: 'Last used', cell: ({ last_used_at }) => (last_used_at ? <TimeAgo value={last_used_at} /> : 'Never') },
              ]}
              rows={keys}
              rowKey={({ mask_value, label }) => `${mask_value} ${label}`}
            />
          </Part>
        )}
        {mustRead && (
          <Checkbox
            label={`I know that ${[shared.length > 0 && 'the public links', subscriptions.length > 0 && 'the subscriptions'].filter(Boolean).join(' and ')} go on`}
            checked={isRead}
            onChange={setRead}
          />
        )}
        {remove.error && <Banner tone="danger">{remove.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose} disabled={remove.isPending}>
            Cancel
          </Button>
          <Button
            variant="danger"
            loading={remove.isPending}
            disabledReason={mustRead && !isRead ? 'Tick the box first' : undefined}
            onClick={() => remove.mutate()}
          >
            {isSelf ? 'Leave' : 'Remove'}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
