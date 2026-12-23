import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { Archive, ArchiveRestore, Copy, CopyPlus, Trash2 } from 'lucide-react'
import { type ReactElement, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'

import { copySurvey, deleteSurvey, launchSurvey, stopSurvey, surveysKey, updateSurvey } from './api'
import { statusOf, type Survey } from './model'

export function StatusBadge({ survey }: { survey: Survey }) {
  if (survey.archived) return <Badge>Archived</Badge>
  const status = statusOf(survey)
  if (status === 'running') return <Badge tone="success">Running</Badge>
  return <Badge {...(status === 'complete' && { tone: 'info' as const })}>{status === 'draft' ? 'Draft' : 'Stopped'}</Badge>
}

/** A change of one survey, with a message at the end. */
function useSurveyAction<T>(teamId: number, run: () => Promise<T>, done: string, after?: (result: T) => void) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: run,
    onSuccess: async (result: T) => {
      await queryClient.invalidateQueries({ queryKey: surveysKey(teamId) })
      toast.success(done)
      after?.(result)
    },
    onError: (error: Error) => toast.error('This did not work', error.message),
  })
}

/** Launch, stop or resume, whichever comes next. */
export function LifecycleButton({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const [asking, setAsking] = useState(false)
  const close = () => setAsking(false)
  const launch = useSurveyAction(team.id, () => launchSurvey(team.id, survey.id), 'Survey launched')
  const stop = useSurveyAction(team.id, () => stopSurvey(team.id, survey.id), 'Survey stopped', close)
  const resume = useSurveyAction(team.id, () => updateSurvey(team.id, survey.id, { end_date: null }), 'Survey resumed')
  if (survey.archived) return null
  const status = statusOf(survey)
  if (status === 'draft') {
    return (
      <Button variant="primary" loading={launch.isPending} onClick={() => launch.mutate()}>
        Launch
      </Button>
    )
  }
  if (status === 'complete') {
    return (
      <Button loading={resume.isPending} onClick={() => resume.mutate()}>
        Resume
      </Button>
    )
  }
  return (
    <>
      <Button onClick={() => setAsking(true)}>Stop</Button>
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title="Stop this survey?"
        confirmLabel="Stop survey"
        onConfirm={() => stop.mutate()}
        pending={stop.isPending}
      >
        Nobody sees it any more. The responses stay, and you can resume it later.
      </ConfirmDialog>
    </>
  )
}

/** Everything else that can be done with a survey. */
export function SurveyMenu({ survey, trigger, onDeleted }: { survey: Survey; trigger: ReactElement; onDeleted?: () => void }) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const [open, setOpen] = useState<'delete' | 'copy' | null>(null)
  const copy = useSurveyAction(
    team.id,
    () => copySurvey(team.id, survey.id, [team.id]),
    'Survey copied',
    ({ created_surveys: [copied] }) => {
      if (copied) {
        void navigate({
          to: '/project/$teamId/surveys/$surveyId/edit',
          params: { teamId: team.id, surveyId: copied.survey_id },
        })
      }
    },
  )
  const archive = useSurveyAction(
    team.id,
    () => updateSurvey(team.id, survey.id, { archived: !survey.archived }),
    survey.archived ? 'Survey restored' : 'Survey archived',
  )
  const remove = useSurveyAction(
    team.id,
    () => deleteSurvey(team.id, survey.id),
    'Survey deleted',
    () => {
      setOpen(null)
      onDeleted?.()
    },
  )
  return (
    <>
      <Menu trigger={trigger} align="end">
        <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => copy.mutate()}>
          Copy
        </MenuItem>
        <MenuItem icon={<CopyPlus size={14} aria-hidden />} onSelect={() => setOpen('copy')}>
          Copy to other projects
        </MenuItem>
        <MenuItem
          icon={survey.archived ? <ArchiveRestore size={14} aria-hidden /> : <Archive size={14} aria-hidden />}
          onSelect={() => archive.mutate()}
        >
          {survey.archived ? 'Restore' : 'Archive'}
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon={<Trash2 size={14} aria-hidden />} danger onSelect={() => setOpen('delete')}>
          Delete
        </MenuItem>
      </Menu>
      <ConfirmDialog
        open={open === 'delete'}
        onOpenChange={(next) => !next && setOpen(null)}
        title={`Delete “${survey.name}”?`}
        confirmLabel="Delete survey"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
      >
        The survey and its results page are gone. The events with the answers stay. This cannot be undone.
      </ConfirmDialog>
      <CopyDialog survey={survey} open={open === 'copy'} onClose={() => setOpen(null)} />
    </>
  )
}

function CopyDialog({ survey, open, onClose }: { survey: Survey; open: boolean; onClose: () => void }) {
  const { team, organization } = useCurrentProject()
  const [targets, setTargets] = useState<number[]>([])
  const copy = useSurveyAction(team.id, () => copySurvey(team.id, survey.id, targets), 'Survey copied', () => {
    setTargets([])
    onClose()
  })
  const others = organization.teams.filter(({ id }) => id !== team.id)
  const nameOf = ({ name, project_id: id }: (typeof others)[number]) => {
    const project = organization.projects.find((item) => item.id === id)?.name
    return project === undefined || project === name ? name : `${project} · ${name}`
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Copy to other projects"
      description="The copies are drafts. Flags, events and actions stay behind, since other projects do not have them."
    >
      {others.length === 0 ? (
        <p className="text-muted">There are no other projects in this organisation.</p>
      ) : (
        <div className="flex flex-col gap-2">
          {others.map((other) => (
            <Checkbox
              key={other.id}
              label={nameOf(other)}
              checked={targets.includes(other.id)}
              onChange={(checked) =>
                setTargets((now) => (checked ? [...now, other.id] : now.filter((id) => id !== other.id)))
              }
            />
          ))}
        </div>
      )}
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" disabled={targets.length === 0} loading={copy.isPending} onClick={() => copy.mutate()}>
          Copy
        </Button>
      </DialogActions>
    </Dialog>
  )
}
