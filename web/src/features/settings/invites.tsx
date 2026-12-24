import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Send, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { displayName } from '@/features/auth/api'
import { Avatar } from '@/features/discussion/avatar'

import { deleteInvite, invitesQuery, type PendingInvite, resendInvite } from './api'
import { InviteDialog } from './invite-dialog'
import { levelLabel } from './levels'

/** Those that wait, with their links, and the button for new ones. */
export function Invites() {
  const { organization, canInvite } = useCurrentProject()
  const queryClient = useQueryClient()
  const query = invitesQuery(organization.id)
  const invites = useQuery({ ...query, enabled: canInvite })
  const [inviting, setInviting] = useState(false)
  const [cancelling, setCancelling] = useState<PendingInvite | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey: query.queryKey })
  const cancel = useMutation({
    mutationFn: (invite: PendingInvite) => deleteInvite(organization.id, invite.id),
    onSuccess: async (_, invite) => {
      await refresh()
      setCancelling(null)
      toast.success('Invite cancelled', `The link for ${invite.target_email} does not work any more.`)
    },
  })
  const resend = useMutation({
    mutationFn: (invite: PendingInvite) => resendInvite(organization.id, invite.id),
    onSuccess: async ({ emailing_attempt_made: sent, invite_link: link, target_email }) => {
      await refresh()
      if (sent) toast.success('Invite sent again', `${target_email} gets an e-mail with a new link.`)
      else if (link) toast.success('The invite has a new link', 'Copy it from the table. The old one does not work any more.')
      else toast.error('The e-mail could not be sent', 'Cancel the invite, and make one with a link instead.')
    },
    onError: (error) => void toast.error('The invite was not sent again', error.message),
  })

  const columns: Column<PendingInvite>[] = [
    {
      id: 'invitee',
      header: 'Invitee',
      sortValue: (invite) => invite.target_email,
      cell: (invite) => (
        <span className="flex items-center gap-2">
          <Avatar person={{ uuid: '', name: invite.name ?? '', email: invite.target_email }} />
          <span className="font-medium wrap-anywhere">
            {invite.target_email}
            {invite.name ? ` (${invite.name})` : ''}
          </span>
        </span>
      ),
    },
    {
      id: 'level',
      header: 'Level',
      belowOnPhone: true,
      sortValue: (invite) => invite.level,
      cell: (invite) => <Badge>{levelLabel(invite.level)}</Badge>,
    },
    {
      id: 'created-by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by }) => (created_by ? displayName(created_by) : null),
      cell: ({ created_by }) => (created_by ? displayName(created_by) : <span className="text-muted">–</span>),
    },
    {
      id: 'created',
      header: 'Created',
      belowOnPhone: true,
      sortValue: (invite) => invite.created_at,
      cell: (invite) => <TimeAgo value={invite.created_at} />,
    },
    {
      id: 'link',
      header: 'Invite link',
      belowOnPhone: true,
      cell: (invite) => {
        if (invite.is_expired) return <strong className="font-semibold">Expired – please send it again</strong>
        if (!invite.invite_link) return <span className="text-muted">Only in the e-mail</span>
        return (
          <span className="flex max-w-72 items-center gap-1">
            <CopyButton text={invite.invite_link} label={`Copy invite link for ${invite.target_email}`} />
            <code className="min-w-0 truncate font-mono text-xs" title={invite.invite_link}>
              {invite.invite_link}
            </code>
          </span>
        )
      },
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (invite) => (
        <span className="inline-flex">
          <IconButton
            label={`Send the invite for ${invite.target_email} again`}
            size="sm"
            icon={<Send size={14} aria-hidden />}
            loading={resend.isPending && resend.variables.id === invite.id}
            onClick={() => resend.mutate(invite)}
          />
          <IconButton
            label={`Cancel the invite for ${invite.target_email}`}
            size="sm"
            icon={<X size={14} className="text-danger" aria-hidden />}
            onClick={() => {
              cancel.reset()
              setCancelling(invite)
            }}
          />
        </span>
      ),
    },
  ]
  return (
    <>
      {canInvite && (
        <div className="rounded-md border border-line bg-surface">
          <DataTable
            label="Pending invites"
            columns={columns}
            rows={invites.data}
            rowKey={(invite) => invite.id}
            error={invites.error}
            onRetry={() => void invites.refetch()}
            defaultSort={{ column: 'created', descending: true }}
            empty={<EmptyState title="There are no pending invites">Invites are here until somebody accepts them.</EmptyState>}
          />
        </div>
      )}
      <div>
        <Button
          variant="primary"
          onClick={() => setInviting(true)}
          disabledReason={canInvite ? undefined : 'Your organisation does not let members invite others.'}
        >
          Invite team member
        </Button>
      </div>
      {inviting && <InviteDialog onClose={() => setInviting(false)} />}
      <ConfirmDialog
        open={cancelling !== null}
        onOpenChange={(open) => !open && setCancelling(null)}
        title={`Cancel the invite for ${cancelling?.target_email ?? 'this person'}?`}
        confirmLabel="Yes, cancel invite"
        cancelLabel="No, keep invite"
        onConfirm={() => cancelling && cancel.mutate(cancelling)}
        pending={cancel.isPending}
        error={cancel.error}
      >
        The link stops working at once. You can invite them again later.
      </ConfirmDialog>
    </>
  )
}
