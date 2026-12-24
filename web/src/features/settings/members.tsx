import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Ellipsis } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { displayName, type Level, LEVELS, preflightQuery } from '@/features/auth/api'
import { Avatar } from '@/features/discussion/avatar'
import { plural } from '@/lib/format'

import { type Member, membersQuery, projectAccessQuery, updateMember } from './api'
import { AskDialog } from './ask-dialog'
import { LEVEL_OPTIONS, levelLabel } from './levels'
import { LeaveDialog, PasswordDialog, ProjectAccessDialog } from './member-dialogs'
import { type Access, accessOf, isOpen, toCsv } from './project-access'

/** So many projects of a person stand in the table. */
const SHOWN = 3

/** Lets the browser save a text that the page has made. */
function saveText(name: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: 'text/csv;charset=utf-8' }))
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  URL.revokeObjectURL(url)
}

type Open = { dialog: 'leave' | 'password' | 'access'; member: Member } | { dialog: 'level'; member: Member; level: Level }

export function Members() {
  const me = useMe()
  const { organization, team, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const query = membersQuery(organization.id)
  const members = useQuery(query)
  const listed = useQuery({ ...projectAccessQuery(organization.id), enabled: isAdmin })
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? false
  const [search, setSearch] = useState('')
  const [open, setOpen] = useState<Open | null>(null)
  const change = useMutation({
    mutationFn: ({ member, level }: { member: Member; level: Level }) => updateMember(organization.id, member.user.uuid, level),
    onSuccess: async (_, { member, level }) => {
      await queryClient.invalidateQueries({ queryKey: query.queryKey })
      setOpen(null)
      toast.success(`${displayName(member.user)} is now ${levelLabel(level).toLowerCase()}`)
    },
    onError: (error) => void toast.error('Could not change the level', error.message),
  })

  /** Nobody changes people above them, and the last owner has to stay. */
  const owners = members.data?.filter((member) => member.level === LEVELS.owner).length ?? 0
  const isLastOwner = (member: Member) => member.level === LEVELS.owner && owners === 1
  const isSelf = (member: Member) => member.user.uuid === me.uuid
  const canManage = (member: Member) => isAdmin && (isOwner || member.level < LEVELS.owner)
  const access = (member: Member): Access[] | undefined => listed.data && accessOf(member, organization.projects, listed.data).filter(isOpen)

  const words = search.trim().toLowerCase()
  const rows = members.data?.filter(({ user }) => `${user.name} ${user.email}`.toLowerCase().includes(words))
  const hidden = isAdmin || organization.members_can_see_org_members ? 0 : (organization.member_count ?? 0) - (members.data?.length ?? 0)

  const download = () => {
    const head = ['Name', 'Email', 'Level', 'Project access', '2FA', 'Joined', 'Last logged in']
    const lines = (members.data ?? []).map((member) => [
      member.user.name,
      member.user.email,
      levelLabel(member.level),
      (access(member) ?? []).map(({ project, role }) => (role === 'admin' ? `${project.name} (administrator)` : project.name)).join('; '),
      member.is_2fa_enabled ? 'Enabled' : 'Not enabled',
      member.joined_at,
      member.last_login_at ?? 'Never',
    ])
    saveText('members.csv', toCsv([head, ...lines]))
  }

  const actions = (member: Member) => {
    const self = isSelf(member)
    const levels = LEVEL_OPTIONS.filter((option) => option.level !== member.level && (isOwner || option.level < LEVELS.owner))
    const canLeave = (self || canManage(member)) && !isLastOwner(member)
    if (!isAdmin && !canLeave) return null
    return (
      <Menu align="end" trigger={<IconButton size="sm" label={`Actions for ${displayName(member.user)}`} icon={<Ellipsis size={14} aria-hidden />} />}>
        {isAdmin && <MenuItem onSelect={() => setOpen({ dialog: 'access', member })}>Manage project access</MenuItem>}
        {canManage(member) &&
          !self &&
          levels.map(({ level, label }) => (
            <MenuItem
              key={level}
              onSelect={() => {
                // Who becomes an owner can throw out everybody else.
                if (level === LEVELS.owner) setOpen({ dialog: 'level', member, level })
                else change.mutate({ member, level })
              }}
            >
              {level > member.level ? 'Upgrade' : 'Downgrade'} to {label.toLowerCase()}
            </MenuItem>
          ))}
        {canManage(member) && !self && <MenuItem onSelect={() => setOpen({ dialog: 'password', member })}>Make a link for a new password</MenuItem>}
        {canLeave && isAdmin && <MenuSeparator />}
        {canLeave && (
          <MenuItem danger onSelect={() => setOpen({ dialog: 'leave', member })}>
            {self ? 'Leave organisation' : 'Remove from organisation'}
          </MenuItem>
        )}
      </Menu>
    )
  }

  const columns: Column<Member>[] = [
    {
      id: 'name',
      header: 'Member',
      sortValue: (member) => displayName(member.user),
      cell: (member) => (
        <span className="flex items-center gap-2 py-1">
          <Avatar person={member.user} size="lg" />
          <span className="flex min-w-0 flex-col items-start">
            <span className="font-medium wrap-anywhere">
              {displayName(member.user)}
              {isSelf(member) && ' (you)'}
            </span>
            {member.user.name !== '' && <span className="text-xs wrap-anywhere text-muted">{member.user.email}</span>}
            {canMail && member.is_email_verified === false && (
              <span className="mt-1">
                <Badge tone="info">Pending e-mail verification</Badge>
              </span>
            )}
          </span>
        </span>
      ),
    },
    {
      id: 'level',
      belowOnPhone: true,
      header: 'Level',
      sortValue: (member) => member.level,
      cell: (member) => <Badge>{levelLabel(member.level)}</Badge>,
    },
    ...(isAdmin
      ? [
          {
            id: 'projects',
            belowOnPhone: true,
            header: 'Project access',
            sortValue: (member: Member) => access(member)?.length,
            cell: (member: Member) => <ProjectCell access={access(member)} onOpen={() => setOpen({ dialog: 'access', member })} name={displayName(member.user)} />,
          },
        ]
      : []),
    {
      id: 'second-factor',
      belowOnPhone: true,
      header: '2FA',
      sortValue: (member) => Number(member.is_2fa_enabled),
      cell: (member) => {
        if (member.is_2fa_enabled) return <Badge tone="success">2FA enabled</Badge>
        const badge = <Badge tone="warning">2FA not enabled</Badge>
        if (!isSelf(member)) return badge
        return (
          <Tooltip content="Set up 2FA for your account">
            <Link to="/project/$teamId/settings/account" params={{ teamId: team.id }} hash="2fa">
              {badge}
            </Link>
          </Tooltip>
        )
      },
    },
    {
      id: 'joined',
      belowOnPhone: true,
      header: 'Joined',
      sortValue: (member) => member.joined_at,
      cell: (member) => <TimeAgo value={member.joined_at} />,
    },
    {
      id: 'last-login',
      belowOnPhone: true,
      header: 'Last logged in',
      sortValue: (member) => member.last_login_at,
      cell: (member) => (member.last_login_at ? <TimeAgo value={member.last_login_at} /> : 'Never'),
    },
    { id: 'actions', header: 'Actions', hideHeader: true, align: 'right', cell: actions },
  ]

  const close = () => setOpen(null)
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1 basis-72">
          <Input type="search" aria-label="Search for members" placeholder="Search for members" value={search} onValueChange={setSearch} />
        </div>
        {isAdmin && (
          <Button onClick={download} disabledReason={members.data && listed.data ? undefined : 'The list is still loading'}>
            Download members list
          </Button>
        )}
      </div>
      <div className="rounded-md border border-line bg-surface">
        <DataTable
          label="Members"
          columns={columns}
          rows={rows}
          rowKey={(member) => member.id}
          error={members.error}
          onRetry={() => void members.refetch()}
          defaultSort={{ column: 'level', descending: true }}
          empty={
            <EmptyState title="Nobody found" action={<Button onClick={() => setSearch('')}>Clear search</Button>}>
              No member has “{search}” in their name or address.
            </EmptyState>
          }
        />
        {hidden > 0 && (
          <p className="flex items-center gap-2 border-t border-line px-3 py-2 text-muted">
            <span className="flex -space-x-1.5" aria-hidden>
              {[0, 1, 2].map((index) => (
                <span key={index} className="flex size-6 items-center justify-center rounded-full border border-surface bg-sunken text-xs">
                  ?
                </span>
              ))}
            </span>
            {plural(hidden, 'other member')}. Only administrators see all of them.
          </p>
        )}
      </div>
      {open?.dialog === 'access' && <ProjectAccessDialog member={open.member} listed={listed.data} error={listed.error} onClose={close} />}
      {open?.dialog === 'password' && <PasswordDialog member={open.member} onClose={close} />}
      {open?.dialog === 'leave' && <LeaveDialog member={open.member} isSelf={isSelf(open.member)} onClose={close} />}
      <AskDialog
        open={open?.dialog === 'level'}
        onClose={close}
        title={`Make ${open ? displayName(open.member.user) : 'this person'} an owner?`}
        confirmLabel="Make owner"
        onConfirm={() => open?.dialog === 'level' && change.mutate(open)}
        pending={change.isPending}
        error={change.error}
      >
        Owners can do everything you can: remove any member, also you, and delete the organisation. You stay an owner too.
      </AskDialog>
    </>
  )
}

function ProjectCell({ access, name, onOpen }: { access: Access[] | undefined; name: string; onOpen: () => void }) {
  // A list that could not be loaded must not read as "no projects".
  if (!access) return <span className="text-muted">–</span>
  if (access.length === 0) return <span className="text-muted">No projects</span>
  return (
    <button type="button" onClick={onOpen} className="relative flex flex-wrap items-center gap-1 text-left">
      <span className="sr-only">Projects of {name}:</span>
      {access.slice(0, SHOWN).map(({ project }) => (
        <span key={project.id} className="inline-flex h-5 max-w-40 items-center rounded-sm bg-sunken px-1 text-[0.6875rem] font-medium">
          <span className="truncate">{project.name}</span>
        </span>
      ))}
      {access.length > SHOWN && <span className="text-xs font-medium text-accent">+{access.length - SHOWN} more</span>}
    </button>
  )
}
