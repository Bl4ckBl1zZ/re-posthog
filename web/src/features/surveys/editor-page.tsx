import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { isBoolean, useStored } from '@/lib/stored'
import { useEdits } from '@/lib/use-edits'

import { createSurvey, surveyQuery, surveySettingsQuery, surveysKey, surveysQuery, updateSurvey } from './api'
import { FullEditor } from './full-editor'
import { Launched } from './launched'
import { type Draft, type Survey, toBody, toDraft, withoutEmpty } from './model'
import type { Editor, EditorSearch, Step } from './routes'
import { LaunchDialog } from './survey-actions'
import { TemplatePicker } from './template-picker'
import { BLANK, draftOf, freeName, TEMPLATES } from './templates'
import { Wizard } from './wizard'

/** Whether somebody last used the guide or the full editor. */
function useEditorChoice(search: EditorSearch): [Editor, (next: Editor) => void] {
  const [isFull, setFull] = useStored('surveys.full-editor', isBoolean, false)
  return [search.editor ?? (isFull ? 'full' : 'guided'), (next) => setFull(next === 'full')]
}

/** Only for those who get this flag, or this variant of it. */
const forFlag = (draft: Draft, flag: number, variant: string | undefined): Draft => ({
  ...draft,
  linked_flag_id: flag,
  conditions: { ...draft.conditions, ...(variant !== undefined && { linkedFlagVariant: variant }) },
})

const newRoute = getRouteApi('/signed-in/project/$teamId/surveys/new')

export function NewSurveyPage() {
  const teamId = useTeamId()
  const search = newRoute.useSearch()
  const navigate = newRoute.useNavigate()
  const [editor, rememberEditor] = useEditorChoice(search)
  const settings = useQuery(surveySettingsQuery(teamId))
  const others = useQuery(surveysQuery(teamId, '', false))
  const template = search.template === BLANK.id ? BLANK : TEMPLATES.find(({ id }) => id === search.template)
  if (!template) {
    return (
      <TemplatePicker
        editor={editor}
        onEditor={(next) => {
          rememberEditor(next)
          void navigate({ search: (before) => ({ ...before, editor: next }), replace: true })
        }}
        onPick={(id) => void navigate({ search: (before) => ({ ...before, template: id, editor, step: undefined }) })}
      />
    )
  }
  // The look of new surveys. Without an answer the usual one does it as well.
  if (settings.isPending || others.isPending) return <LoadingState />
  const usual = draftOf(template, settings.data?.look)
  // A hosted page is for everybody who has its address.
  const draft = search.flag !== undefined && usual.type !== 'external_survey' ? forFlag(usual, search.flag, search.variant) : usual
  const name = freeName(draft.name, (others.data ?? []).map((survey) => survey.name))
  return (
    <SurveyEditor
      key={template.id}
      initial={{ ...draft, name }}
      saved={null}
      editor={editor}
      step={search.step ?? 'questions'}
      onEditor={(next) => {
        rememberEditor(next)
        void navigate({ search: (before) => ({ ...before, editor: next }), replace: true })
      }}
      onStep={(step) => void navigate({ search: (before) => ({ ...before, step }), replace: true })}
      onBack={() => void navigate({ search: (before) => ({ ...before, template: undefined, editor, step: undefined }) })}
    />
  )
}

const editRoute = getRouteApi('/signed-in/project/$teamId/surveys/$surveyId/edit')

export function EditSurveyPage() {
  const teamId = useTeamId()
  const { surveyId } = editRoute.useParams()
  const search = editRoute.useSearch()
  const navigate = editRoute.useNavigate()
  const [editor, rememberEditor] = useEditorChoice(search)
  const survey = useQuery(surveyQuery(teamId, surveyId))
  if (!survey.data) {
    return survey.error ? <ErrorState isPage error={survey.error} onRetry={() => void survey.refetch()} /> : <LoadingState />
  }
  return (
    <SurveyEditor
      key={surveyId}
      initial={toDraft(survey.data)}
      saved={survey.data}
      editor={editor}
      step={search.step ?? 'questions'}
      onEditor={(next) => {
        rememberEditor(next)
        void navigate({ search: (before) => ({ ...before, editor: next }), replace: true })
      }}
      onStep={(step) => void navigate({ search: (before) => ({ ...before, step }), replace: true })}
      onBack={() => void navigate({ to: '/project/$teamId/surveys/$surveyId', params: { teamId, surveyId } })}
    />
  )
}

/** What both editors get: the same edits, so that one can go from one to the other. */
export interface EditorProps {
  draft: Draft
  onEdit: (change: Partial<Draft>) => void
  /** Null until it is saved for the first time. */
  survey: Survey | null
  isDirty: boolean
  isSaving: boolean
  error: Error | null
  onSave: () => void
  /** Saves it and asks before it starts. */
  onLaunch: () => void
  onEditor: (editor: Editor) => void
  onBack: () => void
}

interface SurveyEditorProps {
  initial: Draft
  saved: Survey | null
  editor: Editor
  step: Step
  onEditor: (editor: Editor) => void
  onStep: (step: Step) => void
  onBack: () => void
}

/** Without a survey, it makes a new one. */
function SurveyEditor({ initial, saved, editor, step, onEditor, onStep, onBack }: SurveyEditorProps) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  // A new one exists as soon as it is saved, also when somebody then does not launch it.
  const [made, setMade] = useState<Survey | null>(null)
  const survey = made ?? saved
  const { values, changed, isDirty, edit, onSaved } = useEdits<Draft>(made ? toDraft(made) : initial)
  const [launching, setLaunching] = useState<Survey | null>(null)
  const [launched, setLaunched] = useState<Survey | null>(null)
  const save = useMutation({
    mutationFn: async ({ sent }: { sent: Partial<Draft>; launch: boolean }) => {
      const body = toBody(withoutEmpty(sent))
      if (!survey) return createSurvey(teamId, body)
      // Nothing to save, but it can still be launched.
      return Object.keys(sent).length === 0 ? survey : updateSurvey(teamId, survey.id, body)
    },
    onSuccess: async (result, { sent, launch }) => {
      queryClient.setQueryData(surveyQuery(teamId, result.id).queryKey, result)
      onSaved(sent)
      setMade(result)
      if (launch) {
        setLaunching(result)
      } else {
        toast.success(survey ? 'Survey saved' : 'Survey created')
        await navigate({ to: '/project/$teamId/surveys/$surveyId', params: { teamId, surveyId: result.id }, ignoreBlocker: true })
      }
      await queryClient.invalidateQueries({ queryKey: surveysKey(teamId) })
    },
  })
  const send = (launch: boolean) => save.mutate({ sent: survey ? changed : values, launch })
  if (launched) return <Launched survey={launched} />
  const props: EditorProps = {
    draft: values,
    onEdit: edit,
    survey,
    isDirty,
    isSaving: save.isPending,
    error: save.error,
    onSave: () => send(false),
    onLaunch: () => send(true),
    onEditor,
    onBack,
  }
  return (
    <>
      <UnsavedGuard when={isDirty && !save.isPending} />
      {editor === 'full' ? <FullEditor {...props} /> : <Wizard {...props} step={step} onStep={onStep} />}
      {launching && (
        <LaunchDialog
          survey={launching}
          onClose={() => setLaunching(null)}
          onDone={() => setLaunched(launching)}
        />
      )}
    </>
  )
}
