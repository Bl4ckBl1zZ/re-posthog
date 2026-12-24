import { Archive, ArchiveRestore, CodeXml, Copy, CopyPlus, Download, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { FolderOf } from '@/app/folders'
import { useCurrentProject } from '@/app/session'
import { CopyField } from '@/components/code-block'
import { ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { formatDate, formatDateTime, formatNumber, plural } from '@/lib/format'

import { exportUrl, type ResultFilter } from './api'
import { ConditionList, conditionsOf, describeSchedule } from './conditions'
import { hasIntro, languageName, languagesOf, publicUrl, statusOf, type Survey, toDraft, TYPES } from './model'
import { type Stage, SurveyPreview } from './preview'
import { SqlDialog } from './sql-dialog'
import { canDelete, type Question, useDuplicate, useRestore } from './survey-actions'

const STATUS = { draft: 'Draft', running: 'Running', complete: 'Complete' }
const DAY = 86_400_000

interface SurveyPanelProps {
  survey: Survey
  /** What an export has. */
  filter: ResultFilter
  ask: (what: Question, survey: Survey) => void
}

/** What belongs to a survey besides its results: actions, a preview and what it is set to. */
export function SurveyPanel({ survey, filter, ask }: SurveyPanelProps) {
  const { team } = useCurrentProject()
  const [showSql, setShowSql] = useState(false)
  const duplicate = useDuplicate()
  const restore = useRestore()
  const draft = toDraft(survey)
  const [stage, setStage] = useState<Stage>(hasIntro(draft.appearance) ? 'intro' : 0)
  const isDraft = statusOf(survey) === 'draft'
  return (
    <ScenePanel>
      <ScenePanelSection>
        <FolderOf type="survey" ref={survey.id} name={survey.name} href={`/project/${team.id}/surveys/${survey.id}`} />
      </ScenePanelSection>
      <ScenePanelSection>
        <ScenePanelAction icon={<Copy size={14} aria-hidden />} label="Duplicate" onClick={() => duplicate.mutate(survey)} />
        <ScenePanelAction icon={<CopyPlus size={14} aria-hidden />} label="Copy to other projects" onClick={() => ask('copy', survey)} />
        {!isDraft && <ScenePanelAction icon={<CodeXml size={14} aria-hidden />} label="SQL query" onClick={() => setShowSql(true)} />}
        {!isDraft && (
          <ScenePanelAction
            icon={<Download size={14} aria-hidden />}
            label="Export responses"
            onClick={() => {
              const link = document.createElement('a')
              link.href = exportUrl(team.id, survey.id, filter)
              link.download = ''
              link.click()
            }}
          />
        )}
        {survey.archived ? (
          <ScenePanelAction icon={<ArchiveRestore size={14} aria-hidden />} label="Unarchive" onClick={() => restore.mutate(survey)} />
        ) : (
          <ScenePanelAction icon={<Archive size={14} aria-hidden />} label="Archive" onClick={() => ask('archive', survey)} />
        )}
        {canDelete(survey) && <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete" onClick={() => ask('delete', survey)} />}
      </ScenePanelSection>
      {survey.type !== 'api' && (
        <ScenePanelSection title="Preview">
          <SurveyPreview survey={draft} language={null} index={stage} onIndexChange={setStage} />
        </ScenePanelSection>
      )}
      <ScenePanelSection title="At a glance">
        <Glance survey={survey} />
      </ScenePanelSection>
      {conditionsOf(draft, survey.linked_flag).length > 0 && (
        <ScenePanelSection title="Display conditions">
          <ConditionList draft={draft} flag={survey.linked_flag} />
        </ScenePanelSection>
      )}
      <SqlDialog survey={survey} open={showSql} onClose={() => setShowSql(false)} />
    </ScenePanel>
  )
}

/** When the last repeat is over. Before the launch only how long that takes. */
function closing(survey: Survey, timezone: string): string | null {
  const days = (survey.iteration_count ?? 0) * (survey.iteration_frequency_days ?? 0)
  if (survey.schedule !== 'recurring' || survey.repeat_until_stopped || days <= 0 || survey.end_date !== null) return null
  if (survey.start_date === null) return `After ${plural(days, 'day')}`
  const end = Date.parse(survey.start_date) + days * DAY
  return end < Date.now() ? 'Soon' : formatDate(new Date(end), timezone)
}

function Glance({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const draft = toDraft(survey)
  const languages = languagesOf(draft)
  const rows: [string, ReactNode][] = [
    ['Status', survey.archived ? 'Archived' : STATUS[statusOf(survey)]],
    ['Mode', TYPES[survey.type]],
    ['Schedule', survey.type === 'external_survey' ? null : describeSchedule(draft)],
    ['Closes by itself', closing(survey, team.timezone)],
    ['Audience', conditionsOf(draft, survey.linked_flag).length > 0 ? 'With conditions' : 'Everybody'],
    ['Started', survey.start_date && formatDateTime(survey.start_date, team.timezone)],
    ['Ended', survey.end_date && formatDateTime(survey.end_date, team.timezone)],
    ['Limit', survey.responses_limit === null ? null : plural(survey.responses_limit, 'response')],
    [
      'Spread',
      survey.response_sampling_limit === null
        ? null
        : `${formatNumber(survey.response_sampling_limit)} every ${plural(survey.response_sampling_interval ?? 1, survey.response_sampling_interval_type ?? 'week')}`,
    ],
    ['Languages', languages.length === 0 ? null : [draft.base_language, ...languages].map(languageName).join(', ')],
  ]
  return (
    <div className="flex flex-col gap-3">
      <dl className="flex flex-col gap-1.5">
        {rows
          .filter(([, value]) => value !== null)
          .map(([name, value]) => (
            <div key={name} className="flex justify-between gap-3">
              <dt className="shrink-0 text-muted">{name}</dt>
              <dd className="min-w-0 text-right wrap-anywhere">{value}</dd>
            </div>
          ))}
      </dl>
      {survey.type === 'external_survey' && <CopyField value={publicUrl(survey.id)} label="Link of the survey" />}
      <CopyField value={survey.id} label="Survey ID" />
    </div>
  )
}
