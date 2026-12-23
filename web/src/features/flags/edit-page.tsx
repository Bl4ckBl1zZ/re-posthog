import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { PageHeader } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'

import { createFlag, type FlagChange, flagKey, flagsKey, updateFlag, useFlag } from './api'
import { FlagEditor } from './flag-form'
import { type FlagForm, HIDDEN, newForm, toForm } from './model'

const newRoute = getRouteApi('/signed-in/project/$teamId/feature_flags/new')
const editRoute = getRouteApi('/signed-in/project/$teamId/feature_flags/$flagId/edit')

export function BackToFlags() {
  return (
    <Link to="/project/$teamId/feature_flags" params={{ teamId: useTeamId() }}>
      Feature flags
    </Link>
  )
}

export function NewFlagPage() {
  const { from } = newRoute.useSearch()
  return (
    <>
      <PageHeader title={from === undefined ? 'New feature flag' : 'Duplicate a feature flag'} back={<BackToFlags />} />
      {from === undefined ? <NewFlagForm initial={newForm()} /> : <Duplicate key={from} id={from} />}
    </>
  )
}

function Duplicate({ id }: { id: number }) {
  const source = useFlag(useTeamId(), id)
  if (source.error) return <ErrorState error={source.error} onRetry={() => void source.refetch()} />
  if (!source.data) return <LoadingState />
  const form = toForm(source.data)
  const payload = form.payload === HIDDEN ? '' : form.payload
  // Turning a copy on is a decision of its own.
  return <NewFlagForm initial={{ ...form, key: `${form.key}-copy`, active: false, enrollment: false, payload }} />
}

function NewFlagForm({ initial }: { initial: FlagForm }) {
  const teamId = useTeamId()
  const navigate = newRoute.useNavigate()
  const queryClient = useQueryClient()
  const create = useMutation({
    mutationFn: (change: FlagChange) => createFlag(teamId, change),
    onSuccess: (flag) => {
      queryClient.setQueryData(flagKey(teamId, flag.id), flag)
      void queryClient.invalidateQueries({ queryKey: flagsKey(teamId) })
      toast.success('Flag created')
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
      onSave={create.mutate}
      pending={create.isPending}
      error={create.error}
      saved={create.isSuccess}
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
    <>
      <PageHeader title={`Edit ${flag.data.key}`} back={<BackToFlags />} />
      <FlagEditor
        teamId={teamId}
        initial={toForm(flag.data)}
        flag={flag.data}
        onSave={save.mutate}
        pending={save.isPending}
        error={save.error}
        saved={save.isSuccess}
        cancel={
          <LinkButton to="/project/$teamId/feature_flags/$flagId" params={{ teamId, flagId }}>
            Cancel
          </LinkButton>
        }
      />
    </>
  )
}
