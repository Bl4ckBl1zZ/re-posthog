import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useEdits } from '@/lib/use-edits'

import { createSurvey, surveyQuery, surveysKey, updateSurvey } from './api'
import { AppearanceEditor, DetailsEditor, LimitsEditor, TranslationsEditor } from './editor-parts'
import { type Draft, type Survey, type Template, TEMPLATES, toBody, toDraft, withoutEmpty } from './model'
import { SurveyPreview } from './preview'
import { QuestionsEditor } from './question-editor'
import { TargetingEditor } from './targeting-editor'

export function NewSurveyPage() {
  const teamId = useTeamId()
  const [template, setTemplate] = useState<Template | null>(null)
  if (template) return <SurveyEditor key={template.id} initial={template.draft} survey={null} />
  return (
    <>
      <PageHeader title="New survey" description="Pick something to start with. You can change all of it." back={<BackToList teamId={teamId} />} />
      <ul className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {TEMPLATES.map((item) => (
          <li key={item.id}>
            <button
              type="button"
              onClick={() => setTemplate(item)}
              className="flex h-full w-full flex-col gap-1 rounded-lg border border-line bg-surface p-4 text-left hover:border-accent"
            >
              <span className="text-base font-semibold">{item.title}</span>
              <span className="text-muted">{item.description}</span>
            </button>
          </li>
        ))}
      </ul>
    </>
  )
}

const route = getRouteApi('/signed-in/project/$teamId/surveys/$surveyId/edit')

export function EditSurveyPage() {
  const teamId = useTeamId()
  const { surveyId } = route.useParams()
  const survey = useQuery(surveyQuery(teamId, surveyId))
  if (survey.data) return <SurveyEditor key={surveyId} initial={toDraft(survey.data)} survey={survey.data} />
  if (survey.error) return <ErrorState isPage error={survey.error} onRetry={() => void survey.refetch()} />
  return <LoadingState />
}

function BackToList({ teamId }: { teamId: number }): ReactNode {
  return (
    <Link to="/project/$teamId/surveys" params={{ teamId }} className="hover:text-text">
      Surveys
    </Link>
  )
}

/** Without a survey, it makes a new one. */
function SurveyEditor({ initial, survey }: { initial: Draft; survey: Survey | null }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const { values, changed, isDirty, edit, onSaved } = useEdits<Draft>(initial)
  const [question, setQuestion] = useState(0)
  const [language, setLanguage] = useState<string | null>(null)
  const save = useMutation({
    mutationFn: (sent: Partial<Draft>) => {
      const body = toBody(withoutEmpty(sent))
      return survey ? updateSurvey(teamId, survey.id, body) : createSurvey(teamId, body)
    },
    onSuccess: async (saved, sent) => {
      queryClient.setQueryData(surveyQuery(teamId, saved.id).queryKey, saved)
      onSaved(sent)
      toast.success(survey ? 'Survey saved' : 'Survey created')
      await navigate({
        to: '/project/$teamId/surveys/$surveyId',
        params: { teamId, surveyId: saved.id },
        ignoreBlocker: true,
      })
      await queryClient.invalidateQueries({ queryKey: surveysKey(teamId) })
    },
  })
  const part = { draft: values, onEdit: edit }
  return (
    <Form onSubmit={() => save.mutate(survey ? changed : values)} error={save.error}>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <PageHeader
        title={survey ? `Edit ${survey.name}` : 'New survey'}
        back={<BackToList teamId={teamId} />}
        actions={
          <>
            {survey ? (
              <LinkButton to="/project/$teamId/surveys/$surveyId" params={{ teamId, surveyId: survey.id }}>
                Cancel
              </LinkButton>
            ) : (
              <LinkButton to="/project/$teamId/surveys" params={{ teamId }}>
                Cancel
              </LinkButton>
            )}
            <Button type="submit" variant="primary" loading={save.isPending} disabled={survey !== null && !isDirty}>
              {survey ? 'Save' : 'Save as draft'}
            </Button>
          </>
        }
      />
      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="flex min-w-0 flex-col gap-4">
          <Panel title="Survey">
            <DetailsEditor {...part} />
          </Panel>
          <Panel title="Questions">
            <QuestionsEditor
              questions={values.questions}
              onChange={(questions) => edit({ questions })}
              selected={question}
              onSelect={setQuestion}
            />
          </Panel>
          <Panel title="Appearance">
            <AppearanceEditor {...part} />
          </Panel>
          {values.type !== 'external_survey' && (
            <Panel title="Who sees it, and where" description="All of these must fit.">
              <TargetingEditor {...part} teamId={teamId} linkedFlag={survey?.linked_flag ?? null} />
            </Panel>
          )}
          <Panel title="How often, and until when">
            <LimitsEditor {...part} />
          </Panel>
          <Panel title="Translations">
            <TranslationsEditor {...part} language={language} onLanguageChange={setLanguage} />
          </Panel>
        </div>
        <div className="order-first lg:sticky lg:top-4 lg:order-none">
          <SurveyPreview survey={values} language={language} index={question} onIndexChange={setQuestion} />
        </div>
      </div>
    </Form>
  )
}
