import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ArrowLeft } from 'lucide-react'

import { useMutation } from '@/api/mutation'
import { useMe, useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { LinkButton } from '@/components/button'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'

import { copyFlag, createFlag, type FlagChange, flagKey, flagsKey, updateFlag, useFlag } from './api'
import { useOtherProjects } from './bulk'
import { FlagEditor } from './flag-form'
import { type FlagForm, HIDDEN, startForm, TEMPLATES, toForm } from './model'
import { useFlagDefaults } from './project-settings'

const newRoute = getRouteApi('/signed-in/project/$teamId/feature_flags/new')
const editRoute = getRouteApi('/signed-in/project/$teamId/feature_flags/$flagId/edit')

export function BackToFlags() {
  return (
    <BackLink to="/project/$teamId/feature_flags" memoryKey="flags">
      Feature flags
    </BackLink>
  )
}

export function NewFlagPage() {
  const { from, template } = newRoute.useSearch()
  const teamId = useTeamId()
  const me = useMe()
  const { defaults, isPending } = useFlagDefaults(teamId)
  if (from !== undefined) return <Duplicate key={from} id={from} />
  // Later the form would not follow the defaults any more. Without them, a flag can still be made.
  if (isPending) return <LoadingState />
  const start = startForm(defaults)
  const chosen = TEMPLATES.find(({ id }) => id === template)
  return <NewFlagForm key={template ?? ''} initial={chosen ? chosen.apply(start, { email: me.email }) : start} />
}

function Duplicate({ id }: { id: number }) {
  const source = useFlag(useTeamId(), id)
  if (source.error) return <ErrorState error={source.error} onRetry={() => void source.refetch()} />
  if (!source.data) return <LoadingState />
  const form = toForm(source.data)
  const payload = form.payload === HIDDEN ? '' : form.payload
  // The key is up to whoever makes the copy. All else is as it was, also whether it is on.
  return <NewFlagForm initial={{ ...form, key: '', enrollment: false, payload }} />
}

function NewFlagForm({ initial }: { initial: FlagForm }) {
  const teamId = useTeamId()
  const navigate = newRoute.useNavigate()
  const queryClient = useQueryClient()
  const { nameOf } = useOtherProjects()
  const create = useMutation({
    mutationFn: async ({ change, alsoIn }: { change: FlagChange; alsoIn: number[] }) => {
      const flag = await createFlag(teamId, change)
      if (alsoIn.length === 0) return { flag, missing: [] }
      const body = { target_project_ids: alsoIn, disable_copied_flag: false, copy_schedule: false }
      // The flag is there now, so a failure elsewhere must not look as if nothing was made.
      const missing = await copyFlag(teamId, flag.id, body).then(
        ({ success, failed }) => [
          ...failed.map(({ project_id: id, error_message: message }) => `${nameOf(id)}: ${message}`),
          ...success.flatMap(({ team_id: id, flag_dependency_warnings: warnings }) => warnings.map((warning) => `${nameOf(id)}: ${warning}`)),
        ],
        (error: unknown) => [error instanceof Error ? error.message : 'The other projects could not be reached.'],
      )
      return { flag, missing }
    },
    onSuccess: ({ flag, missing }, { alsoIn }) => {
      queryClient.setQueryData(flagKey(teamId, flag.id), flag)
      void queryClient.invalidateQueries({ queryKey: ['flags'] })
      if (missing.length > 0) toast.error('Created here, but not everywhere', missing.join('\n'))
      else toast.success(alsoIn.length > 0 ? `Flag created in ${alsoIn.length + 1} projects` : 'Flag created')
      void navigate({
        to: '/project/$teamId/feature_flags/$flagId',
        params: { teamId, flagId: String(flag.id) },
        search: {},
        ignoreBlocker: true,
      })
    },
  })
  return (
    <FlagEditor
      teamId={teamId}
      initial={initial}
      back={
        <LinkButton size="sm" variant="ghost" icon={<ArrowLeft size={14} aria-hidden />} to="/project/$teamId/feature_flags/templates" params={{ teamId }}>
          Templates
        </LinkButton>
      }
      onSave={(change, alsoIn) => create.mutate({ change, alsoIn })}
      pending={create.isPending}
      error={create.error}
      saved={create.isSuccess}
      showAdvanced={initial.tags.length > 0}
      cancel={
        <LinkButton to="/project/$teamId/feature_flags" params={{ teamId }}>
          Cancel
        </LinkButton>
      }
    />
  )
}

export function EditFlagPage() {
  const teamId = useTeamId()
  const { flagId } = editRoute.useParams()
  const navigate = editRoute.useNavigate()
  const queryClient = useQueryClient()
  const id = Number(flagId)
  const flag = useFlag(teamId, id)
  const save = useMutation({
    mutationFn: (change: FlagChange) => updateFlag(teamId, id, change),
    onSuccess: (next) => {
      queryClient.setQueryData(flagKey(teamId, id), next)
      void queryClient.invalidateQueries({ queryKey: flagsKey(teamId) })
      toast.success('Flag saved')
      void navigate({
        to: '/project/$teamId/feature_flags/$flagId',
        params: { teamId, flagId },
        search: {},
        ignoreBlocker: true,
      })
    },
  })
  if (flag.error && !flag.data) return <ErrorState isPage error={flag.error} onRetry={() => void flag.refetch()} />
  if (!flag.data) return <LoadingState />
  return (
    <FlagEditor
      teamId={teamId}
      initial={toForm(flag.data)}
      flag={flag.data}
      back={<BackToFlags />}
      onSave={(change) => save.mutate(change)}
      pending={save.isPending}
      error={save.error}
      saved={save.isSuccess}
      cancel={
        <LinkButton to="/project/$teamId/feature_flags/$flagId" params={{ teamId, flagId }}>
          Cancel
        </LinkButton>
      }
    />
  )
}
