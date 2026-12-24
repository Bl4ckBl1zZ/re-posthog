import { useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { toast } from '@/components/toast'
import { type Me, meQuery, type Organization } from '@/features/auth/api'

import {
  type EnvironmentChange,
  environmentQuery,
  type EnvironmentSettings,
  type OrganizationChange,
  updateEnvironment,
  updateOrganization,
} from './api'

interface Options {
  /** What the message says when it is saved. */
  message?: string
  /** Shows the error itself, so there is no message for it. */
  quiet?: boolean
}

const PROJECT_ONLY = 'Only administrators of the project can change this.'
const ORGANIZATION_ONLY = 'Only administrators of the organisation can change this.'

function withChange(before: EnvironmentSettings, change: EnvironmentChange): EnvironmentSettings {
  const { settings, ...rest } = change
  return { ...before, ...(rest as Partial<EnvironmentSettings>), settings: { ...before.settings, ...settings } }
}

/**
 * Saves settings of the environment as soon as they change. The page shows the new value at once, and the
 * old one again if the server refuses it. Changes go out one after the other, each with nothing but itself,
 * so that neither two quick clicks nor two people undo each other.
 */
export function useEnvironmentSave({ message = 'Project settings saved', quiet = false }: Options = {}) {
  const { team, isProjectAdmin } = useCurrentProject()
  const client = useQueryClient()
  const { queryKey } = environmentQuery(team.id)
  const key = ['save-environment', team.id]
  const isLast = () => client.isMutating({ mutationKey: key }) === 1
  const save = useMutation({
    mutationKey: key,
    scope: { id: key.join(' ') },
    mutationFn: (change: EnvironmentChange) => updateEnvironment(team.id, change),
    onMutate: async (change) => {
      await client.cancelQueries({ queryKey })
      const before = client.getQueryData<EnvironmentSettings>(queryKey)
      if (before) client.setQueryData(queryKey, withChange(before, change))
    },
    onSuccess: (next) => {
      // The answer to an earlier change does not know of those that still wait.
      if (isLast()) client.setQueryData(queryKey, next)
      toast.success(message)
    },
    onError: (error) => {
      if (!quiet) toast.error('This was not saved', error.message)
    },
    onSettled: (_, error) => {
      if (error) void client.invalidateQueries({ queryKey })
      void client.invalidateQueries({ queryKey: meQuery.queryKey })
    },
  })
  return { save, disabled: !isProjectAdmin, disabledReason: isProjectAdmin ? undefined : PROJECT_ONLY }
}

/** The same for settings of the organisation. */
export function useOrganizationSave({ message = 'Organisation settings saved', quiet = false }: Options = {}) {
  const { organization, isAdmin } = useCurrentProject()
  const client = useQueryClient()
  const key = ['save-organization', organization.id]
  const save = useMutation({
    mutationKey: key,
    scope: { id: key.join(' ') },
    mutationFn: (change: OrganizationChange) => updateOrganization(organization.id, change),
    onMutate: async (change) => {
      await client.cancelQueries({ queryKey: meQuery.queryKey })
      const me = client.getQueryData<Me>(meQuery.queryKey)
      if (me?.organization?.id !== organization.id) return
      client.setQueryData<Me>(meQuery.queryKey, { ...me, organization: { ...me.organization, ...(change as Partial<Organization>) } })
    },
    onSuccess: () => void toast.success(message),
    onError: (error) => {
      if (!quiet) toast.error('This was not saved', error.message)
    },
    onSettled: () => client.invalidateQueries({ queryKey: meQuery.queryKey }),
  })
  return { save, disabled: !isAdmin, disabledReason: isAdmin ? undefined : ORGANIZATION_ONLY }
}
