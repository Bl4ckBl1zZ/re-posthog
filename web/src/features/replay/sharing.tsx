import { useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { ErrorState, LoadingState } from '@/components/states'
import { Checkbox, Switch } from '@/components/switch'

import { renewRecordingLink, type Sharing, sharingQuery, shareRecording } from './api'
import { formatClock } from './format'

interface ShareProps {
  sessionId: string
  /** Where the player is, in seconds after the start. */
  seconds: number
}

interface DialogProps extends ShareProps {
  open: boolean
  onClose: () => void
}

/** `1:23`, `1:02:03` or `83` as seconds. */
export function readClock(text: string): number | null {
  const parts = text.trim().split(':')
  if (parts.length > 3 || parts.some((part) => !/^\d+$/.test(part))) return null
  return parts.reduce((sum, part) => sum * 60 + Number(part), 0)
}

/** Whether the link starts at a moment, and which. */
function useStart(seconds: number): [start: number, control: ReactNode] {
  const [isOn, setIsOn] = useState(seconds > 0)
  const [text, setText] = useState(formatClock(seconds))
  const at = readClock(text)
  return [
    isOn ? (at ?? 0) : 0,
    <div key="start" className="flex items-center gap-3">
      <Checkbox label="Start at" checked={isOn} onChange={setIsOn} />
      <span className="w-24">
        <Input aria-label="Time to start at" value={text} disabled={!isOn} onValueChange={setText} />
      </span>
      {isOn && at === null && <span className="text-xs text-danger">Use a time such as 1:23.</span>}
    </div>,
  ]
}

export const privateLink = (teamId: number, sessionId: string, seconds: number) =>
  `${window.location.origin}/project/${teamId}/replay/${encodeURIComponent(sessionId)}${seconds > 0 ? `?t=${seconds}` : ''}`

/** A link for people who can sign in here. */
export function PrivateShare({ sessionId, seconds, open, onClose }: DialogProps) {
  const teamId = useTeamId()
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Share private link" description="Only people of this project can open it.">
      <PrivateLink teamId={teamId} sessionId={sessionId} seconds={seconds} />
    </Dialog>
  )
}

function PrivateLink({ teamId, sessionId, seconds }: ShareProps & { teamId: number }) {
  const [start, control] = useStart(seconds)
  return (
    <div className="flex flex-col gap-3">
      {control}
      <CopyField label="private link" value={privateLink(teamId, sessionId, start)} />
    </div>
  )
}

/** The public link of a recording. */
export function PublicShare({ sessionId, seconds, open, onClose }: DialogProps) {
  const teamId = useTeamId()
  const sharing = useQuery({ ...sharingQuery(teamId, sessionId), enabled: open })
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Share public link"
      description="People with the link see the recording without an account, and nothing else of the project."
    >
      {sharing.data ? (
        <Settings sessionId={sessionId} seconds={seconds} sharing={sharing.data} />
      ) : sharing.error ? (
        <ErrorState error={sharing.error} onRetry={() => void sharing.refetch()} />
      ) : (
        <LoadingState />
      )}
    </Dialog>
  )
}

function Settings({ sessionId, seconds, sharing }: ShareProps & { sharing: Sharing }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [asking, setAsking] = useState(false)
  const [opening, setOpening] = useState(false)
  const [start, control] = useStart(seconds)
  const onSuccess = (next: Sharing) => client.setQueryData(sharingQuery(teamId, sessionId).queryKey, next)
  const change = useMutation({
    mutationFn: (body: Parameters<typeof shareRecording>[2]) => shareRecording(teamId, sessionId, body),
    onSuccess,
  })
  const renew = useMutation({ mutationFn: () => renewRecordingLink(teamId, sessionId), onSuccess })
  const { access_token: token, enabled, password_required: hasPassword, show_inspector: hasInspector = true } = sharing
  const query = start > 0 ? `?t=${start}` : ''
  const link = `${window.location.origin}/shared/${token}${query}`
  const embed = `<iframe width="100%" height="450" frameborder="0" allowfullscreen src="${window.location.origin}/embedded/${token}${query}"></iframe>`
  return (
    <div className="flex flex-col gap-5">
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      <Switch label="Share with a link" checked={enabled} onChange={(next) => change.mutate({ enabled: next })} disabled={change.isPending} />
      {enabled && token !== null && (
        <section className="flex flex-col gap-3">
          {hasPassword && (
            <Banner>
              <p className="pb-2">This link came from PostHog with a password, and still asks for it. A new link asks for the same one.</p>
              <Button size="sm" onClick={() => setOpening(true)}>
                Let everyone in
              </Button>
            </Banner>
          )}
          {control}
          <h3 className="font-medium">Link</h3>
          <CopyField label="link" value={link} />
          <h3 className="font-medium">Code to embed it</h3>
          <CodeBlock label="Code to embed it" code={embed} />
          <Switch
            label="Show the inspector"
            hint="The console and the requests, which can hold more than the page shows."
            checked={hasInspector}
            onChange={(next) => change.mutate({ enabled: true, show_inspector: next })}
            disabled={change.isPending}
          />
          <div>
            <Button size="sm" onClick={() => setAsking(true)}>
              Make a new link
            </Button>
          </div>
        </section>
      )}
      <ConfirmDialog
        open={opening}
        onOpenChange={setOpening}
        title="Let everyone with the link in?"
        confirmLabel="Let everyone in"
        pending={change.isPending}
        error={change.error}
        onConfirm={() => change.mutate({ enabled: true, password_required: false }, { onSuccess: () => setOpening(false) })}
      >
        The link will not ask for a password any more. Whoever has it or gets it sees the recording, without an account.
      </ConfirmDialog>
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title="Make a new link?"
        confirmLabel="Make a new link"
        pending={renew.isPending}
        error={renew.error}
        onConfirm={() => renew.mutate(undefined, { onSuccess: () => setAsking(false) })}
      >
        The link from before stops working at once.
      </ConfirmDialog>
    </div>
  )
}
