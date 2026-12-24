import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { LEVELS, preflightQuery, type ProjectSummary } from '@/features/auth/api'
import { plural } from '@/lib/format'

import { createInvites, type InviteProject, invitesQuery, membersQuery, type NewInvite } from './api'
import { LEVEL_OPTIONS, levelLabel, type LevelValue, toLevel } from './levels'

const MOST = 20
const SENTENCE = 'send invites'
const MAILS = /^[^\s@]+@[^\s@]+\.[^\s@]+$/

interface Row {
  key: number
  email: string
  name: string
  level: LevelValue
  projects: InviteProject[]
}

/** Which row an error of the server is about, as in `invites.2.target_email`. */
function placeOf(error: Error | null): number | null {
  const found = error instanceof ApiError ? /^invites\.(\d+)\./.exec(error.attr ?? '') : null
  return found ? Number(found[1]) : null
}

/** Up to 20 people at once, each with a level and projects, and one message for all of them. */
export function InviteDialog({ onClose }: { onClose: () => void }) {
  const { organization, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const [next, setNext] = useState(1)
  const [rows, setRows] = useState<Row[]>([{ key: 0, email: '', name: '', level: '1', projects: [] }])
  const [message, setMessage] = useState('')
  const [asLink, setAsLink] = useState(false)
  const [typed, setTyped] = useState('')
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? true
  const members = useQuery(membersQuery(organization.id))
  const levels = LEVEL_OPTIONS.filter((option) => isOwner || option.level < (isAdmin ? LEVELS.owner : LEVELS.admin))
  const projects = organization.projects.filter((project) => project.effective_membership_level >= LEVELS.admin)
  const mails = canMail && !asLink

  const filled = rows.filter(({ email }) => email.trim() !== '')
  const isMember = ({ email }: Row) =>
    members.data?.some(({ user }) => user.email.toLowerCase() === email.trim().toLowerCase()) ?? false
  const hasOwner = filled.some(({ level }) => level === '15')

  const invite = useMutation({
    mutationFn: () =>
      createInvites(organization.id, {
        invites: filled.map(({ email, name, level, projects }) => ({
          target_email: email.trim(),
          name: name.trim(),
          level: toLevel(level),
          projects,
        })),
        message: mails ? message.trim() : '',
        send_email: mails,
      }),
    gcTime: 0,
    onSuccess: async (made) => {
      await queryClient.invalidateQueries({ queryKey: invitesQuery(organization.id).queryKey })
      if (!made.every((one) => one.emailing_attempt_made)) return
      toast.success(`Invited ${plural(made.length, 'team member')}`, 'Each gets an e-mail with a link to join.')
      onClose()
    },
  })
  const wrongRow = placeOf(invite.error)
  const reason =
    filled.length === 0 || filled.some(({ email }) => !MAILS.test(email.trim()))
      ? 'Fill in the e-mail addresses first'
      : filled.some(isMember)
        ? 'Remove people who are members already'
        : hasOwner && typed.trim().toLowerCase() !== SENTENCE
          ? `Type “${SENTENCE}” first`
          : undefined
  const submit = () => {
    if (reason === undefined && !invite.isPending) invite.mutate()
  }
  const change = (key: number, value: Partial<Row>) => {
    if (invite.error) invite.reset()
    setRows((all) => all.map((row) => (row.key === key ? { ...row, ...value } : row)))
  }

  if (invite.data?.some((one) => !one.emailing_attempt_made)) return <Links invites={invite.data} onClose={onClose} />
  return (
    <Dialog
      open
      size="lg"
      closable={!invite.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={`Invite others to ${organization.name}`}
      description={
        canMail
          ? 'An invite is for one e-mail address and is good for three days. The name is only there to help the person.'
          : 'This server cannot send e-mail. You get a link for each person here, which you pass on yourself.'
      }
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(event) => {
          event.preventDefault()
          submit()
        }}
      >
        <div className="hidden gap-2 px-3 font-semibold sm:flex" aria-hidden>
          <span className="flex-2">E-mail address</span>
          <span className="flex-1">Name (optional)</span>
          {levels.length > 1 && <span className="flex-1">Organisation level</span>}
          {rows.length > 1 && <span className="w-8" />}
        </div>
        <ul aria-label="People to invite" className="flex flex-col gap-3">
          {rows.map((row, index) => {
            const known = isMember(row)
            // The server has only seen the rows that were filled in.
            const isWrong = wrongRow !== null && filled[wrongRow]?.key === row.key
            const wrong = known ? 'This person is already a member of the organisation' : isWrong ? invite.error?.message : undefined
            const bad = row.email.trim() !== '' && !MAILS.test(row.email.trim())
            return (
              <li key={row.key} className="flex flex-col gap-3 rounded-md bg-sunken p-3">
                <div className="flex flex-col gap-2 sm:flex-row">
                  <div className="min-w-0 flex-2">
                    <Input
                      type="email"
                      aria-label={`E-mail address ${index + 1}`}
                      aria-invalid={wrong !== undefined || undefined}
                      placeholder="kim@example.com"
                      autoFocus={index === 0}
                      autoComplete="off"
                      value={row.email}
                      onValueChange={(email) => change(row.key, { email })}
                    />
                    {wrong !== undefined && (
                      <p role="alert" className="mt-1 text-xs text-danger">
                        {wrong}
                      </p>
                    )}
                    {wrong === undefined && bad && row.email.includes(' ') && (
                      <p className="mt-1 text-xs text-danger">One address in each line</p>
                    )}
                  </div>
                  <div className="min-w-0 flex-1">
                    <Input
                      aria-label={`Name ${index + 1}`}
                      placeholder="Kim"
                      maxLength={64}
                      autoComplete="off"
                      value={row.name}
                      onValueChange={(name) => change(row.key, { name })}
                    />
                  </div>
                  {levels.length > 1 && (
                    <div className="min-w-0 flex-1">
                      <Select
                        aria-label={`Organisation level ${index + 1}`}
                        options={levels}
                        value={row.level}
                        onChange={(level) => change(row.key, { level })}
                      />
                    </div>
                  )}
                  {rows.length > 1 && (
                    <IconButton
                      label={`Remove person ${index + 1}`}
                      icon={<Trash2 size={14} className="text-danger" aria-hidden />}
                      onClick={() => {
                        if (invite.error) invite.reset()
                        setRows(rows.filter(({ key }) => key !== row.key))
                      }}
                    />
                  )}
                </div>
                {projects.length > 0 && (
                  <ProjectAccess row={row} projects={projects} onChange={(projects) => change(row.key, { projects })} />
                )}
              </li>
            )
          })}
        </ul>
        {rows.length < MOST && (
          <div className="flex justify-end">
            <Button
              icon={<Plus size={14} aria-hidden />}
              onClick={() => {
                setRows([...rows, { key: next, email: '', name: '', level: '1', projects: [] }])
                setNext(next + 1)
              }}
            >
              Add
            </Button>
          </div>
        )}
        {mails && (
          <Field label="Message (optional)">
            <TextArea
              rows={3}
              maxLength={1000}
              placeholder="Tell them why you invite them"
              value={message}
              onChange={({ target }) => setMessage(target.value)}
            />
          </Field>
        )}
        {canMail && <Checkbox label="Give me links instead of sending e-mails" checked={asLink} onChange={setAsLink} />}
        {hasOwner && (
          <TextField
            label="Confirm owner-level invites"
            hint={`Somebody here becomes an owner, who can delete the organisation. Type “${SENTENCE}” if you want that.`}
            placeholder={SENTENCE}
            autoComplete="off"
            value={typed}
            onValueChange={setTyped}
          />
        )}
        {invite.error && wrongRow === null && <Banner tone="danger">{invite.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose} disabled={invite.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={invite.isPending} disabledReason={invite.isPending ? undefined : reason}>
            {filled.length === 0 ? 'Invite team members' : `Invite ${plural(filled.length, 'team member')}`}
          </Button>
        </DialogActions>
      </form>
    </Dialog>
  )
}

const ACCESS = [
  { value: 'member', label: 'Member' },
  { value: 'admin', label: 'Administrator' },
] as const

function ProjectAccess({ row, projects, onChange }: { row: Row; projects: ProjectSummary[]; onChange: (projects: InviteProject[]) => void }) {
  const rest = projects.filter(({ id }) => !row.projects.some((chosen) => chosen.id === id))
  const isAbove = row.level !== '1'
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium">Project access</span>
        {rest.length > 0 && (
          <Select
            // Empty again after each choice.
            key={row.projects.length}
            aria-label={`Add a project for ${row.email || 'this person'}`}
            inline
            placeholder="Add project"
            options={rest.map(({ id, name, is_private }) => ({
              value: String(id),
              label: name,
              ...(!is_private && { description: 'Open to all members. Choose it to make them its administrator.' }),
            }))}
            onChange={(id) => onChange([...row.projects, { id: Number(id), is_admin: false }])}
          />
        )}
      </div>
      {isAbove && row.projects.length > 0 && (
        <Banner tone="warning">
          As {levelLabel(toLevel(row.level)).toLowerCase()} of the organisation they can do everything in all projects, whatever you choose here.
        </Banner>
      )}
      {row.projects.map((access, index) => {
        const project = projects.find(({ id }) => id === access.id)
        if (!project) return null
        return (
          <div key={access.id} className="flex items-center gap-2 rounded-md border border-line bg-surface p-2">
            <span className="min-w-0 flex-1 truncate font-medium">{project.name}</span>
            <Select
              aria-label={`Access to ${project.name}`}
              inline
              options={ACCESS}
              value={access.is_admin ? 'admin' : 'member'}
              onChange={(value) => onChange(row.projects.with(index, { ...access, is_admin: value === 'admin' }))}
            />
            <IconButton
              size="sm"
              label={`No access to ${project.name}`}
              icon={<Trash2 size={14} className="text-danger" aria-hidden />}
              onClick={() => onChange(row.projects.toSpliced(index, 1))}
            />
          </div>
        )
      })}
    </div>
  )
}

/** Links to pass on, and those whose mail could not be sent. */
function Links({ invites, onClose }: { invites: NewInvite[]; onClose: () => void }) {
  const links = invites.filter((invite) => invite.invite_link)
  const failed = invites.filter((invite) => !invite.invite_link && !invite.emailing_attempt_made)
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={links.length > 0 ? (links.length === 1 ? 'Pass on this link' : 'Pass on these links') : 'The e-mail could not be sent'}
      {...(links.length > 0 && { description: 'Send each to its person yourself. You find them again in the table of pending invites.' })}
    >
      <div className="flex flex-col gap-4">
        {links.map(({ id, target_email, invite_link: link }) => (
          <div key={id}>
            <p className="mb-1 font-medium wrap-anywhere">{target_email}</p>
            <CopyField value={link ?? ''} label={`invite link for ${target_email}`} />
          </div>
        ))}
        {failed.length > 0 && (
          <Banner tone="danger">
            No e-mail went out to {failed.map(({ target_email }) => target_email).join(', ')}. Send the invite again from the table, or
            cancel it and choose a link instead.
          </Banner>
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
