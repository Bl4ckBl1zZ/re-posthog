import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'

import { saveUsualLook, surveySettingsQuery } from './api'
import { LookEditor } from './look-editor'
import type { Appearance } from './model'
import { type Stage, SurveyPreview } from './preview'
import { TEMPLATES, USUAL_LOOK } from './templates'
import { useSwitchSurveys } from './turn-on'

/** What counts for all surveys of the project. */
export function SurveySettings() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(surveySettingsQuery(team.id))
  const change = useSwitchSurveys()
  if (!settings.data) {
    return settings.error ? <ErrorState error={settings.error} onRetry={() => void settings.refetch()} /> : <LoadingState />
  }
  const { isOn, look, config } = settings.data
  return (
    <div className="flex flex-col gap-4">
      {!isProjectAdmin && <Banner>Only admins of the project can change these.</Banner>}
      <Panel title="Surveys on your site" description="Turned off, posthog-js asks for no survey, and nobody sees one. Pages with a link still work.">
        <Switch
          label="Show surveys"
          checked={isOn}
          disabled={!isProjectAdmin || change.isPending}
          onChange={(on) => change.mutate(on)}
        />
      </Panel>
      <Panel title="Look of new surveys" description="Every new survey starts with it. Those that are there stay as they are.">
        <UsualLook key={JSON.stringify(look)} saved={look} config={config} canEdit={isProjectAdmin} />
      </Panel>
    </div>
  )
}

function UsualLook({ saved, config, canEdit }: { saved: Appearance; config: Record<string, unknown>; canEdit: boolean }) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const [look, setLook] = useState<Appearance>({ ...USUAL_LOOK, ...saved })
  const [question, setQuestion] = useState<Stage>(0)
  const isChanged = JSON.stringify(look) !== JSON.stringify({ ...USUAL_LOOK, ...saved })
  const save = useMutation({
    mutationFn: () => saveUsualLook(team.id, config, look),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: surveySettingsQuery(team.id).queryKey })
      toast.success('Saved for new surveys')
    },
  })
  const example = TEMPLATES.find(({ id }) => id === 'csat') ?? TEMPLATES[0]!
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
      <UnsavedGuard when={isChanged && !save.isPending} />
      <fieldset disabled={!canEdit} className="flex min-w-0 flex-col gap-4">
        <LookEditor type="popover" appearance={look} onEdit={(change) => setLook((before) => ({ ...before, ...change }))} />
        {save.error && <Banner tone="danger">{save.error.message}</Banner>}
        <div>
          <Button variant="primary" disabled={!isChanged || !canEdit} loading={save.isPending} onClick={() => save.mutate()}>
            Save settings
          </Button>
        </div>
      </fieldset>
      <SurveyPreview survey={{ questions: example.questions, appearance: look, translations: {} }} language={null} index={question} onIndexChange={setQuestion} />
    </div>
  )
}
