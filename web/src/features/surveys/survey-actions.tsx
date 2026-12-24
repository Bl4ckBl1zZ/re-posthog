import { useQuery, useQueryClient } from '@tanstack/react-query'
import { linkOptions, useNavigate } from '@tanstack/react-router'
import { Archive, ArchiveRestore, CirclePause, CirclePlay, Copy, CopyPlus, Eye, Pencil, Rocket, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import type { MenuEntry } from '@/components/menu'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { formatDateTime } from '@/lib/format'

import { copySurvey, deleteSurvey, launchSurvey, restoreSurvey, stopSurvey, surveySettingsQuery, surveysKey, switchSurveys, updateSurvey } from './api'
import { ConditionList, describeSchedule } from './conditions'
import { statusOf, type Survey, toDraft } from './model'

const STATUS = {
  draft: { label: 'Draft', tone: 'warning' },
  running: { label: 'Running', tone: 'success' },
  complete: { label: 'Complete', tone: 'info' },
} as const

export function StatusBadge({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const status = statusOf(survey)
  const { label, tone } = STATUS[status]
  const badge = survey.archived ? <Badge>Archived</Badge> : <Badge tone={tone}>{label}</Badge>
  const time = status === 'complete' ? survey.end_date : survey.start_date
  if (time === null) return badge
  return (
    <Tooltip content={`${status === 'complete' ? 'Ended' : 'Started'} ${formatDateTime(time, team.timezone)}`}>
      <span tabIndex={0} className="inline-flex rounded-sm">
        {badge}
      </span>
    </Tooltip>
  )
}

/** A change of one survey, with a message at the end, which can have an "Undo". */
function useSurveyAction<T>(run: () => Promise<T>, done: string, after?: (result: T) => void, undo?: () => Promise<unknown>) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: run,
    onSuccess: async (result: T) => {
      const refresh = () => queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
      // The page of a deleted survey must not ask for it again.
      if (undo) after?.(result)
      await refresh()
      if (undo) toast.undo(done, () => undo().then(refresh))
      else toast.success(done)
      if (!undo) after?.(result)
    },
  })
}

export type Question = 'launch' | 'stop' | 'resume' | 'archive' | 'delete' | 'copy'

interface Asked {
  what: Question
  survey: Survey
}

/** What changes a survey asks first. `ask` opens the question, and `dialogs` must stand somewhere on the page. */
export function useSurveyQuestions({ onDeleted, onLaunched }: { onDeleted?: () => void; onLaunched?: () => void } = {}): {
  ask: (what: Question, survey: Survey) => void
  dialogs: ReactNode
} {
  const [asked, setAsked] = useState<Asked | null>(null)
  const close = () => setAsked(null)
  const props = asked && { key: `${asked.what} ${asked.survey.id}`, survey: asked.survey, onClose: close }
  return {
    ask: (what, survey) => setAsked({ what, survey }),
    dialogs: props && (
      <>
        {asked.what === 'launch' && <LaunchDialog {...props} {...(onLaunched && { onDone: onLaunched })} />}
        {asked.what === 'stop' && <StopDialog {...props} />}
        {asked.what === 'resume' && <ResumeDialog {...props} />}
        {asked.what === 'archive' && <ArchiveDialog {...props} />}
        {asked.what === 'delete' && <DeleteDialog {...props} {...(onDeleted && { onDone: onDeleted })} />}
        {asked.what === 'copy' && <CopyDialog {...props} />}
      </>
    ),
  }
}

interface QuestionProps {
  survey: Survey
  onClose: () => void
  onDone?: () => void
}

const onChange = (onClose: () => void) => (open: boolean) => {
  if (!open) onClose()
}

/** Says who will see it before real people do. */
export function LaunchDialog({ survey, onClose, onDone }: QuestionProps) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const settings = useQuery(surveySettingsQuery(team.id))
  const isOff = settings.data?.isOn === false && survey.type !== 'external_survey'
  const draft = toDraft(survey)
  const launch = useSurveyAction(
    async () => {
      // Otherwise nobody would see it, and nothing would say so.
      if (isOff) {
        await switchSurveys(team.id, true)
        await queryClient.invalidateQueries({ queryKey: surveySettingsQuery(team.id).queryKey })
      }
      return launchSurvey(team.id, survey.id)
    },
    'Survey launched',
    () => {
      onClose()
      onDone?.()
    },
  )
  return (
    <Dialog open onOpenChange={onChange(onClose)} title="Launch this survey?" description={`“${survey.name}” starts at once.`}>
      <div className="flex flex-col gap-4">
        {isOff && <Banner tone="warning">Surveys are turned off in this project. Launching this one turns them on.</Banner>}
        <ConditionList draft={draft} flag={survey.linked_flag} />
        {draft.type !== 'external_survey' && <p className="text-muted">How often: {describeSchedule(draft).toLowerCase()}.</p>}
        {launch.error && <Banner tone="danger">{launch.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={launch.isPending} onClick={() => launch.mutate()}>
            Launch
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function StopDialog({ survey, onClose }: QuestionProps) {
  const { team } = useCurrentProject()
  const stop = useSurveyAction(() => stopSurvey(team.id, survey.id), 'Survey stopped', onClose)
  return (
    <ConfirmDialog
      open
      onOpenChange={onChange(onClose)}
      title="Stop this survey?"
      confirmLabel="Stop survey"
      onConfirm={() => stop.mutate()}
      pending={stop.isPending}
      error={stop.error}
    >
      Nobody sees it any more. The responses stay, and you can resume it later.
    </ConfirmDialog>
  )
}

function ResumeDialog({ survey, onClose }: QuestionProps) {
  const { team } = useCurrentProject()
  const resume = useSurveyAction(() => updateSurvey(team.id, survey.id, { end_date: null }), 'Survey resumed', onClose)
  return (
    <Dialog open onOpenChange={onChange(onClose)} title="Resume this survey?" description="People see it again at once, under the same conditions as before.">
      <div className="flex flex-col gap-4">
        <ConditionList draft={toDraft(survey)} flag={survey.linked_flag} />
        {resume.error && <Banner tone="danger">{resume.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={resume.isPending} onClick={() => resume.mutate()}>
            Resume survey
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function ArchiveDialog({ survey, onClose }: QuestionProps) {
  const { team } = useCurrentProject()
  const isRunning = statusOf(survey) === 'running'
  const archive = useSurveyAction(
    // One that comes back out of the archive must not be live again without a word.
    () => updateSurvey(team.id, survey.id, { archived: true, ...(isRunning && { end_date: new Date().toISOString() }) }),
    isRunning ? 'Survey stopped and archived' : 'Survey archived',
    onClose,
  )
  return (
    <ConfirmDialog
      open
      onOpenChange={onChange(onClose)}
      title={isRunning ? 'Stop and archive this survey?' : 'Archive this survey?'}
      confirmLabel={isRunning ? 'Stop and archive' : 'Archive survey'}
      onConfirm={() => archive.mutate()}
      pending={archive.isPending}
      error={archive.error}
    >
      {isRunning && 'It is running, so it stops first: nobody sees it any more. '}
      It moves to the archive with all of its responses. You can take it out again.
    </ConfirmDialog>
  )
}

function DeleteDialog({ survey, onClose, onDone }: QuestionProps) {
  const { team } = useCurrentProject()
  const remove = useSurveyAction(
    () => deleteSurvey(team.id, survey.id),
    'Survey deleted',
    () => {
      onClose()
      onDone?.()
    },
    () => restoreSurvey(team.id, survey.id),
  )
  return (
    <ConfirmDialog
      open
      onOpenChange={onChange(onClose)}
      title={`Delete “${survey.name}”?`}
      confirmLabel="Delete survey"
      onConfirm={() => remove.mutate()}
      pending={remove.isPending}
      error={remove.error}
    >
      The survey and its results page are gone. The events with the answers stay. Right after it, you can still undo this.
    </ConfirmDialog>
  )
}

function CopyDialog({ survey, onClose }: QuestionProps) {
  const { team, organization } = useCurrentProject()
  const [targets, setTargets] = useState<number[]>([])
  const copy = useSurveyAction(() => copySurvey(team.id, survey.id, targets), 'Survey copied', onClose)
  const others = organization.teams.filter(({ id }) => id !== team.id)
  const nameOf = ({ name, project_id: id }: (typeof others)[number]) => {
    const project = organization.projects.find((item) => item.id === id)?.name
    return project === undefined || project === name ? name : `${project} · ${name}`
  }
  return (
    <Dialog
      open
      onOpenChange={onChange(onClose)}
      title="Copy to other projects"
      description="The copies are drafts. Flags, events and actions stay behind, since other projects do not have them."
    >
      <div className="flex flex-col gap-4">
        {others.length === 0 ? (
          <p className="text-muted">There are no other projects in this organisation.</p>
        ) : (
          <div className="flex flex-col gap-2">
            {others.map((other) => (
              <Checkbox
                key={other.id}
                label={nameOf(other)}
                checked={targets.includes(other.id)}
                onChange={(checked) => setTargets((now) => (checked ? [...now, other.id] : now.filter((id) => id !== other.id)))}
              />
            ))}
          </div>
        )}
        {copy.error && <Banner tone="danger">{copy.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={targets.length === 0} loading={copy.isPending} onClick={() => copy.mutate()}>
            Copy
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

/** Makes a copy in this project, and opens it. */
export function useDuplicate() {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  return useMutation({
    mutationFn: ({ id }: Pick<Survey, 'id'>) => copySurvey(team.id, id, [team.id]),
    onSuccess: async ({ created_surveys: [copied] }) => {
      await queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
      toast.success('Survey copied')
      if (copied) {
        await navigate({ to: '/project/$teamId/surveys/$surveyId/edit', params: { teamId: team.id, surveyId: copied.survey_id } })
      }
    },
    onError: (error) => toast.error('Could not copy the survey', error.message),
  })
}

export function useRestore() {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id }: Pick<Survey, 'id'>) => updateSurvey(team.id, id, { archived: false }),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
      toast.success('Survey taken out of the archive')
    },
    onError: (error) => toast.error('Could not take it out of the archive', error.message),
  })
}

export const canDelete = (survey: Survey) => survey.archived || statusOf(survey) === 'draft'

/** The menu of a row in the list. */
export function useRowMenu(ask: (what: Question, survey: Survey) => void): (survey: Survey) => MenuEntry[] {
  const { team } = useCurrentProject()
  const duplicate = useDuplicate()
  const restore = useRestore()
  return (survey) => {
    const params = { teamId: team.id, surveyId: survey.id }
    const status = statusOf(survey)
    return [
      { label: 'View', icon: <Eye size={14} aria-hidden />, link: linkOptions({ to: '/project/$teamId/surveys/$surveyId', params }) },
      { label: 'Edit', icon: <Pencil size={14} aria-hidden />, link: linkOptions({ to: '/project/$teamId/surveys/$surveyId/edit', params }) },
      { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => duplicate.mutate(survey) },
      { label: 'Copy to other projects', icon: <CopyPlus size={14} aria-hidden />, onSelect: () => ask('copy', survey) },
      !survey.archived &&
        (status === 'draft'
          ? { label: 'Launch survey', icon: <Rocket size={14} aria-hidden />, onSelect: () => ask('launch', survey) }
          : status === 'running'
            ? { label: 'Stop survey', icon: <CirclePause size={14} aria-hidden />, onSelect: () => ask('stop', survey) }
            : { label: 'Resume survey', icon: <CirclePlay size={14} aria-hidden />, onSelect: () => ask('resume', survey) }),
      survey.archived
        ? { label: 'Unarchive', icon: <ArchiveRestore size={14} aria-hidden />, separator: true, onSelect: () => restore.mutate(survey) }
        : { label: 'Archive', icon: <Archive size={14} aria-hidden />, separator: true, onSelect: () => ask('archive', survey) },
      canDelete(survey) && {
        label: 'Delete',
        icon: <Trash2 size={14} aria-hidden />,
        danger: true,
        onSelect: () => ask('delete', survey),
      },
    ]
  }
}
