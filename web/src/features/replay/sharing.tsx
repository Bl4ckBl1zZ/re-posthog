import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Share2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'

import { renewRecordingLink, type Sharing, sharingQuery, shareRecording } from './api'
import { formatClock } from './format'

interface ShareRecordingProps {
  sessionId: string
  /** Where the player is, in seconds after the start. */
  seconds: number
}

/** The public link of a recording. */
export function ShareRecording({ sessionId, seconds }: ShareRecordingProps) {
  const teamId = useTeamId()
  const [open, setOpen] = useState(false)
  const sharing = useQuery({ ...sharingQuery(teamId, sessionId), enabled: open })
  return (
    <>
      <Button icon={<Share2 size={14} aria-hidden />} onClick={() => setOpen(true)}>
        Share
      </Button>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Share this recording"
        description="People with the link see the page, its console and its requests without an account, and nothing else of the project."
      >
        {sharing.data ? (
          <Settings sessionId={sessionId} seconds={seconds} sharing={sharing.data} />
        ) : sharing.error ? (
          <ErrorState error={sharing.error} onRetry={() => void sharing.refetch()} />
        ) : (
          <LoadingState />
        )}
      </Dialog>
    </>
  )
}

function Settings({ sessionId, seconds, sharing }: ShareRecordingProps & { sharing: Sharing }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [asking, setAsking] = useState(false)
  const [opening, setOpening] = useState(false)
  const onSuccess = (next: Sharing) => client.setQueryData(sharingQuery(teamId, sessionId).queryKey, next)
  const change = useMutation({ mutationFn: (enabled: boolean) => shareRecording(teamId, sessionId, enabled), onSuccess })
  const unprotect = useMutation({ mutationFn: () => shareRecording(teamId, sessionId, true, false), onSuccess })
  const renew = useMutation({ mutationFn: () => renewRecordingLink(teamId, sessionId), onSuccess })
  const { access_token: token, enabled, password_required: hasPassword } = sharing
  const link = `${window.location.origin}/shared/${token}`
  return (
    <div className="flex flex-col gap-5">
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      <Switch label="Share with a link" checked={enabled} onChange={change.mutate} disabled={change.isPending} />
      {enabled && token !== null && (
        <section className="flex flex-col gap-2">
          {hasPassword && (
            <Banner>
              <p className="pb-2">This link came from PostHog with a password, and still asks for it. A new link asks for the same one.</p>
              <Button size="sm" onClick={() => setOpening(true)}>
                Let everyone in
              </Button>
            </Banner>
          )}
          <h3 className="font-medium">Link</h3>
          <CopyField label="link" value={link} />
          {seconds > 0 && (
            <>
              <h3 className="font-medium">Link that starts at {formatClock(seconds)}</h3>
              <CopyField label="link at this time" value={`${link}?t=${seconds}`} />
            </>
          )}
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
        pending={unprotect.isPending}
        error={unprotect.error}
        onConfirm={() => unprotect.mutate(undefined, { onSuccess: () => setOpening(false) })}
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
