import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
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
            <Embed key={token} address={`${origin}/embedded/${token}`} />
            <div>
              <Button size="sm" onClick={() => setAsking(true)}>
                Make a new link
              </Button>
            </div>
          </section>
          <Looks of={of} settings={sharing.settings} />
          <Passwords of={of} passwords={sharing.share_passwords} isProtected={sharing.password_required} />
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

/** What the width and the height of a frame can be: pixels, or a part of the page around it. */
const SIZE = /^\d{1,4}(px|%)?$/

/** The code for another page, in the size that somebody wants, and what it looks like there. */
function Embed({ address }: { address: string }) {
  const [width, setWidth] = useState('100%')
  const [height, setHeight] = useState('600')
  const [shows, setShows] = useState(false)
  const size = { width: SIZE.test(width) ? width : '100%', height: SIZE.test(height) ? height : '600' }
  return (
    <>
      <h3 className="font-medium">Embed in a page</h3>
      <div className="flex flex-wrap gap-3">
        <div className="w-28">
          <TextField label="Width" value={width} onValueChange={(next) => setWidth(next.trim())} />
        </div>
        <div className="w-28">
          <TextField label="Height" value={height} onValueChange={(next) => setHeight(next.trim())} />
        </div>
      </div>
      {(size.width !== width || size.height !== height) && <p className="text-xs text-danger">A size is a number of pixels, such as 600, or a part, such as 100%.</p>}
      <CopyField label="embed code" value={`<iframe src="${address}" width="${size.width}" height="${size.height}" frameborder="0" allowfullscreen></iframe>`} />
      <div>
        <Button size="sm" aria-expanded={shows} onClick={() => setShows(!shows)}>
          {shows ? 'Hide preview' : 'Show preview'}
        </Button>
      </div>
      {shows && (
        <div className="overflow-auto rounded-md border border-line">
          <iframe title="Preview of the embed" src={address} width={size.width} height={size.height} className="block border-0" />
        </div>
      )}
    </>
  )
}

const THEMES = [
  { value: 'system', label: 'That of the visitor' },
  { value: 'light', label: 'Light' },
  { value: 'dark', label: 'Dark' },
]

/** How the page of the link looks, in PostHog's format. */
function Looks({ of, settings }: { of: Shareable; settings: Sharing['settings'] }) {
  const teamId = useTeamId()
  const change = useSharingChange(of, (next: Sharing['settings']) => updateSharing(teamId, of, { settings: { ...settings, ...next } }))
  const toggle = (label: string, key: string, isOn: boolean, valueOf: (on: boolean) => unknown = (on) => on, hint?: string) => (
    <Switch label={label} checked={isOn} disabled={change.isPending} onChange={(on) => change.mutate({ [key]: valueOf(on) })} {...(hint !== undefined && { hint })} />
  )
  return (
    <section className="flex flex-col gap-3 border-t border-line pt-4">
      <h3 className="font-medium">Look</h3>
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      {toggle('Show the title', 'noHeader', settings.noHeader !== true, (on) => !on)}
      {toggle('Name this app in the browser tab', 'whitelabel', settings.whitelabel !== true, (on) => !on)}
      {of.kind === 'dashboards' ? (
        <Field label="Colours of the page">
          <Select
            value={THEMES.some(({ value }) => value === settings.theme) ? String(settings.theme) : 'system'}
            options={THEMES}
            disabled={change.isPending}
            onChange={(theme) => change.mutate({ theme })}
          />
        </Field>
      ) : (
        <>
          {toggle('Show the legend', 'legend', settings.legend !== false, undefined, 'Only for trends.')}
          {toggle('Show the numbers below the chart', 'detailed', settings.detailed === true, undefined, 'Only for trends.')}
        </>
      )}
    </section>
  )
}

function Passwords({ of, passwords, isProtected }: { of: Shareable; passwords: SharePassword[]; isProtected: boolean }) {
  const teamId = useTeamId()
  const [adding, setAdding] = useState(false)
  const [removing, setRemoving] = useState<SharePassword | null>(null)
  const add = useSharingChange(of, (body: { raw_password: string; note: string }) => addPassword(teamId, of, body))
  const remove = useSharingChange(of, (id: number) => removePassword(teamId, of, id))
  const protect = useSharingChange(of, (on: boolean) => updateSharing(teamId, of, { password_required: on }))
  const [opening, setOpening] = useState(false)
  const made = add.data as { password: string } | undefined
  const isLast = isProtected && passwords.length === 1
  return (
    <section className="flex flex-col gap-2 border-t border-line pt-4">
      <h3 className="font-medium">Passwords</h3>
      {protect.error && !opening && <Banner tone="danger">{protect.error.message}</Banner>}
      <Switch
        label="Ask for a password"
        hint={isProtected ? 'The link opens only with one of the passwords below.' : 'Everyone with the link can open it.'}
        checked={isProtected}
        disabled={protect.isPending}
        onChange={(on) => (on ? protect.mutate(true) : setOpening(true))}
      />
      {isProtected && passwords.length === 0 && <Banner tone="warning">Nobody can open the link now, since it has no password. Add one, or let everyone in.</Banner>}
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
        open={opening}
        onOpenChange={setOpening}
        title="Let everyone with the link in?"
        confirmLabel="Let everyone in"
        pending={protect.isPending}
        error={protect.error}
        onConfirm={() => protect.mutate(false, { onSuccess: () => setOpening(false) })}
      >
        The link will not ask for a password any more. Whoever has it or gets it sees this, without an account.
      </ConfirmDialog>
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
          ? 'It is the last one, so nobody can open the link until you add another.'
          : 'Whoever has opened the link with it has to give another one.'}
      </ConfirmDialog>
    </section>
  )
}
