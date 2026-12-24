import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { toast } from '@/components/toast'

import { surveySettingsQuery, switchSurveys } from './api'

/** Turns surveys on or off for the whole project. */
export function useSwitchSurveys() {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (on: boolean) => switchSurveys(team.id, on),
    onSuccess: async (_, on) => {
      await queryClient.invalidateQueries({ queryKey: surveySettingsQuery(team.id).queryKey })
      toast.success(on ? 'Surveys are on' : 'Surveys are off')
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
}

/** Without this setting, posthog-js never asks for surveys. */
export function TurnOn() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(surveySettingsQuery(team.id))
  const change = useSwitchSurveys()
  if (settings.data?.isOn !== false) return null
  return (
    <Banner tone="warning">
      <div className="flex flex-wrap items-center gap-3">
        <span>
          Surveys are turned off in this project, so nobody sees one.
          {!isProjectAdmin && ' An admin of the project can turn them on.'}
        </span>
        {isProjectAdmin && (
          <Button size="sm" loading={change.isPending} onClick={() => change.mutate(true)}>
            Turn on surveys
          </Button>
        )}
      </div>
    </Banner>
  )
}
