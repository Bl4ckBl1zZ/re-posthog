import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { environmentQuery, updateEnvironment } from '@/features/settings/api'

import { toDefaults } from './model'

/** What the project wants new flags to start with. Until it has loaded, there are none. */
export function useFlagDefaults(teamId: number) {
  const environment = useQuery(environmentQuery(teamId))
  return { isPending: environment.isPending, error: environment.error, settings: environment.data?.settings, defaults: toDefaults(environment.data?.settings ?? {}) }
}

/** Changes settings of the project by name. The others stay. */
export function useSettingsChange(teamId: number) {
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (settings: Record<string, unknown>) => updateEnvironment(teamId, { settings }),
    onSuccess: (next) => queryClient.setQueryData(environmentQuery(teamId).queryKey, next),
  })
}
