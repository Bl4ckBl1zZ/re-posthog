import { useQueryClient } from '@tanstack/react-query'
import { Ban, Bell, Link2, Split, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { Checkbox } from '@/components/switch'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { AlertButton } from '@/features/alerts/alert-button'
import { Discussion, History } from '@/features/discussion'
import { copyText } from '@/lib/clipboard'
import { formatDateTime, plural } from '@/lib/format'

import { addLink, type IssueDetail, issueQuery, refreshIssues, removeLink, splitIssue, tagIssue } from './api'

const SCOPE = 'ErrorTrackingIssue'

interface IssuePanelProps {
  issue: IssueDetail
  lastSeen: string | null | undefined
  onSuppressSimilar: () => void
}

/** What belongs to an issue besides its exceptions: actions, facts, tickets, comments and changes. */
export function IssuePanel({ issue, lastSeen, onSuppressSimilar }: IssuePanelProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [splitting, setSplitting] = useState(false)
  const setTags = async (tags: string[]) => {
    const added = tags.filter((tag) => !issue.tags.includes(tag))
    const removed = issue.tags.filter((tag) => !tags.includes(tag))
    for (const tag of added) await tagIssue(team.id, issue.id, 'add_tag', tag)
    for (const tag of removed) await tagIssue(team.id, issue.id, 'remove_tag', tag)
    await refreshIssues(client, team.id)
  }
  const copyLink = () =>
    void copyText(`${window.location.origin}/project/${team.id}/error_tracking/${issue.id}`).then(
      () => toast.success('Link copied'),
      () => toast.error('Could not copy', 'Copy the address of the page by hand.'),
    )
  const fingerprint = issue.fingerprints[0]?.fingerprint
  return (
    <ScenePanel>
      <ScenePanelSection>
        <ScenePanelAction icon={<Link2 size={14} aria-hidden />} label="Copy link" onClick={copyLink} />
        <AlertButton
          source="errors"
          {...(fingerprint !== undefined && { filter: { fingerprint } })}
          render={(open) => <ScenePanelAction icon={<Bell size={14} aria-hidden />} label="Alerts on this issue" onClick={open} />}
        />
        <ScenePanelAction
          icon={<Split size={14} aria-hidden />}
          label={`Split ${plural(issue.fingerprints.length, 'fingerprint')}`}
          onClick={() => setSplitting(true)}
          {...(issue.fingerprints.length < 2 && { disabledReason: 'It has only one fingerprint, so there is nothing to split.' })}
        />
        <ScenePanelAction icon={<Ban size={14} aria-hidden />} label="Suppress similar exceptions" onClick={onSuppressSimilar} />
      </ScenePanelSection>
      <ScenePanelSection title="Facts">
        <dl className="grid grid-cols-[6rem_1fr] gap-y-1">
          <dt className="text-muted">First seen</dt>
          <dd>
            <TimeAgo value={issue.first_seen} />
          </dd>
          <dt className="text-muted">Last seen</dt>
          <dd>
            <TimeAgo value={lastSeen} empty="Not in this time" />
          </dd>
          {issue.resolved_at && (
            <>
              <dt className="text-muted">Resolved</dt>
              <dd>
                <TimeAgo value={issue.resolved_at} />
              </dd>
            </>
          )}
        </dl>
      </ScenePanelSection>
      <ScenePanelSection title="Tags">
        <TagEditor tags={issue.tags} onChange={setTags} />
      </ScenePanelSection>
      <Tickets issue={issue} />
      <ScenePanelSection title="Comments">
        <Discussion scope={SCOPE} itemId={issue.id} />
      </ScenePanelSection>
      <ScenePanelSection title="History">
        <History scope={SCOPE} itemId={issue.id} />
      </ScenePanelSection>
      <SplitDialog issue={issue} open={splitting} onClose={() => setSplitting(false)} />
    </ScenePanel>
  )
}

/** `PROJ-12` or `owner/name#12`, or what the address ends with. */
export function ticketName(url: string): string {
  const parsed = URL.parse(url)
  if (!parsed) return url
  const parts = parsed.pathname.split('/').filter((part) => part !== '')
  const key = parts.find((part) => /^[A-Z][A-Z0-9]+-\d+$/.test(part))
  if (key) return key
  const [owner, name, kind, number] = parts
  if (kind === 'issues' && number !== undefined) return `${owner ?? ''}/${name ?? ''}#${number}`
  return [parsed.host, parts.at(-1)].filter(Boolean).join('/')
}

function Tickets({ issue }: { issue: IssueDetail }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [adding, setAdding] = useState(false)
  const show = (saved: IssueDetail) => client.setQueryData(issueQuery(team.id, issue.id).queryKey, saved)
  const add = useMutation({
    mutationFn: ({ url }: { url: string }) => addLink(team.id, issue.id, url),
    onSuccess: (saved) => {
      show(saved)
      setAdding(false)
    },
  })
  const remove = useMutation({
    mutationFn: (link: string) => removeLink(team.id, issue.id, link),
    onSuccess: show,
    onError: (error) => toast.error('Could not remove the link', error.message),
  })
  return (
    <ScenePanelSection title="Tickets">
      {issue.links.length > 0 && (
        <ul aria-label="Tickets" className="flex flex-col">
          {issue.links.map(({ id, url }) => (
            <li key={id} className="flex items-center gap-1">
              <a href={url} target="_blank" rel="noreferrer noopener" title={url} className="min-w-0 flex-1 truncate rounded-sm text-accent hover:underline">
                {ticketName(url)}
              </a>
              <IconButton
                size="sm"
                label={`Remove ${ticketName(url)}`}
                icon={<X size={12} aria-hidden />}
                disabled={remove.isPending}
                onClick={() => remove.mutate(id)}
              />
            </li>
          ))}
        </ul>
      )}
      <div>
        <Button size="sm" onClick={() => setAdding(true)}>
          Link a ticket
        </Button>
      </div>
      <Dialog
        open={adding}
        onOpenChange={setAdding}
        title="Link a ticket"
        description="The address of a ticket about this issue, in GitHub, Linear, Jira or any other tool."
      >
        <Form onSubmit={add.mutate} error={add.error}>
          <TextField name="url" type="url" label="Address" required maxLength={2000} placeholder="https://github.com/owner/name/issues/12" />
          <DialogActions>
            <Button onClick={() => setAdding(false)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={add.isPending}>
              Link ticket
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
    </ScenePanelSection>
  )
}

function SplitDialog({ issue, open, onClose }: { issue: IssueDetail; open: boolean; onClose: () => void }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [picked, setPicked] = useState<readonly string[]>([])
  const split = useMutation({
    mutationFn: () => splitIssue(team.id, issue.id, picked),
    onSuccess: async ({ new_issue_ids }) => {
      await refreshIssues(client, team.id)
      setPicked([])
      toast.success(new_issue_ids.length === 1 ? 'One new issue made' : `${new_issue_ids.length} new issues made`)
      onClose()
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={onClose}
      title="Split issue"
      description="Each fingerprint that you pick gets an issue of its own. At least one has to stay."
    >
      <div className="flex flex-col gap-3">
        {issue.fingerprints.map(({ fingerprint, first_seen }) => (
          <Checkbox
            key={fingerprint}
            label={<span className="font-mono text-xs wrap-anywhere">{fingerprint}</span>}
            hint={`First seen ${formatDateTime(first_seen, team.timezone)}`}
            checked={picked.includes(fingerprint)}
            onChange={(on) => setPicked(on ? [...picked, fingerprint] : picked.filter((other) => other !== fingerprint))}
          />
        ))}
        {split.error && <Banner tone="danger">{split.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={picked.length === 0 || picked.length >= issue.fingerprints.length}
            loading={split.isPending}
            onClick={() => split.mutate()}
          >
            Split
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
