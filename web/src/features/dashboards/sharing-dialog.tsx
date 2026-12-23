import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'

import { addPassword, removePassword, renewLink, type Shareable, type SharePassword, type Sharing, sharingQuery, updateSharing } from './api'

interface SharingDialogProps {
  of: Shareable
  name: string
  open: boolean
  onClose: () => void
}

/** The public link of a dashboard or an insight. */
export function SharingDialog({ of, name, open, onClose }: SharingDialogProps) {
  const teamId = useTeamId()
  const sharing = useQuery({ ...sharingQuery(teamId, of), enabled: open })
  const thing = of.kind === 'dashboards' ? 'dashboard' : 'insight'
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={`Share ${name}`}
      description={`People with the link see this ${thing} without an account, and nothing else of the project.`}
    >
      {sharing.data ? (
        <Settings of={of} sharing={sharing.data} />
      ) : sharing.error ? (
        <ErrorState error={sharing.error} onRetry={() => void sharing.refetch()} />
      ) : (
        <LoadingState />
      )}
    </Dialog>
  )
}

function useSharingChange<Variables>(of: Shareable, change: (variables: Variables) => Promise<unknown>) {
  const teamId = useTeamId()
  const client = useQueryClient()
  return useMutation({
    mutationFn: change,
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: sharingQuery(teamId, of).queryKey })
      // The list says what is shared.
      void client.invalidateQueries({ queryKey: [of.kind, teamId] })
    },
  })
}

function Settings({ of, sharing }: { of: Shareable; sharing: Sharing }) {
  const teamId = useTeamId()
  const [asking, setAsking] = useState(false)
  const change = useSharingChange(of, (enabled: boolean) => updateSharing(teamId, of, { enabled }))
  const renew = useSharingChange(of, () => renewLink(teamId, of))
  const { origin } = window.location
  const { access_token: token, enabled } = sharing
  return (
    <div className="flex flex-col gap-5">
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      <Switch label="Share with a link" checked={enabled} onChange={change.mutate} disabled={change.isPending} />
      {enabled && token !== null && (
        <>
          <section className="flex flex-col gap-2">
            <h3 className="font-medium">Link</h3>
            <CopyField label="link" value={`${origin}/shared/${token}`} />
            <h3 className="font-medium">Embed in a page</h3>
            <CopyField
              label="embed code"
              value={`<iframe src="${origin}/embedded/${token}" width="100%" height="600" frameborder="0" allowfullscreen></iframe>`}
            />
            <div>
              <Button size="sm" onClick={() => setAsking(true)}>
                Make a new link
              </Button>
            </div>
          </section>
          <Passwords of={of} passwords={sharing.share_passwords} />
        </>
      )}
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title="Make a new link?"
        confirmLabel="Make a new link"
        pending={renew.isPending}
        error={renew.error}
        onConfirm={() => renew.mutate(undefined, { onSuccess: () => setAsking(false) })}
      >
        The link from before stops working at once, also where it is embedded. The passwords stay.
      </ConfirmDialog>
    </div>
  )
}

function Passwords({ of, passwords }: { of: Shareable; passwords: SharePassword[] }) {
  const teamId = useTeamId()
  const [adding, setAdding] = useState(false)
  const [removing, setRemoving] = useState<SharePassword | null>(null)
  const add = useSharingChange(of, (body: { raw_password: string; note: string }) => addPassword(teamId, of, body))
  const remove = useSharingChange(of, (id: number) => removePassword(teamId, of, id))
  const made = add.data as { password: string } | undefined
  const isLast = passwords.length === 1
  return (
    <section className="flex flex-col gap-2 border-t border-line pt-4">
      <h3 className="font-medium">Passwords</h3>
      <p className="text-muted">
        {passwords.length === 0 ? 'Everyone with the link can open it.' : 'The link opens with any of these passwords.'}
      </p>
      {passwords.length > 0 && (
        <ul className="flex flex-col rounded-md border border-line">
          {passwords.map((item) => (
            <li key={item.id} className="flex items-center gap-2 border-b border-line px-3 py-1 last:border-0">
              <span className="min-w-0 flex-1 truncate">{item.note || 'Without a note'}</span>
              <span className="text-xs text-muted">
                <TimeAgo value={item.created_at} />
              </span>
              <IconButton
                size="sm"
                label={`Remove password ${item.note || item.id}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => setRemoving(item)}
              />
            </li>
          ))}
        </ul>
      )}
      {made && (
        <Banner tone="success">
          <p className="pb-1">This password is shown only once.</p>
          <CopyField label="password" value={made.password} />
        </Banner>
      )}
      {adding ? (
        <Form<{ raw_password: string; note: string }>
          error={add.error}
          onSubmit={(body) => add.mutate(body, { onSuccess: () => setAdding(false) })}
        >
          <TextField label="Password" name="raw_password" minLength={8} autoComplete="off" hint="Leave it empty for a random one." />
          <TextField label="Note" name="note" maxLength={100} hint="Whom it is for. Visitors do not see this." />
          <div className="flex gap-2">
            <Button type="submit" loading={add.isPending}>
              Add
            </Button>
            <Button variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
          </div>
        </Form>
      ) : (
        <div>
          <Button size="sm" onClick={() => setAdding(true)}>
            Add password
          </Button>
        </div>
      )}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title="Remove this password?"
        confirmLabel="Remove password"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => removing && remove.mutate(removing.id, { onSuccess: () => setRemoving(null) })}
      >
        {isLast
          ? 'It is the last one, so the link is turned off as well. Turned on again, it opens without a password.'
          : 'Whoever has opened the link with it has to give another one.'}
      </ConfirmDialog>
    </section>
  )
}
