import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field } from '@/components/field'
import { Panel } from '@/components/page'
import { ErrorState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { acrossQuery, copyFlag, type FeatureFlag, type FlagThere } from './api'
import { useOtherProjects } from './bulk'
import { describeRollout } from './model'
import { ProjectSwitch } from './projects-grid'

/** The flag with the same key in the other projects of the organisation, and the way to bring it there. */
export function FlagProjects({ flag }: { flag: FeatureFlag }) {
  const teamId = useTeamId()
  const across = useQuery(acrossQuery(teamId, [flag.key]))
  const { others } = useOtherProjects()
  const nameOf = (id: number) => across.data?.projects.find((project) => project.id === id)?.name ?? `Project ${id}`
  if (across.error) return <ErrorState error={across.error} onRetry={() => void across.refetch()} />
  const rows = across.data?.flags.toSorted((a, b) => Number(b.team_id === teamId) - Number(a.team_id === teamId))
  return (
    <div className="flex flex-col gap-4">
      {!flag.deleted && others.length > 0 && <CopyFlag flag={flag} there={across.data?.flags ?? []} />}
      {others.length === 0 && <Banner>Your organization has only one project. With another one, you can copy the flag there.</Banner>}
      <Panel flush>
        <DataTable
          label="This flag in all projects"
          rows={rows}
          rowKey={({ team_id: id }) => id}
          empty={<p className="px-4 py-6 text-muted">This feature flag is not being used in any other project.</p>}
          columns={[
            {
              id: 'project',
              header: 'Project',
              cell: (one) =>
                one.team_id === teamId ? (
                  <span className="font-medium">
                    {nameOf(one.team_id)} <span className="font-normal text-muted">(current)</span>
                  </span>
                ) : (
                  <Link
                    className="font-medium text-accent hover:underline"
                    to="/project/$teamId/feature_flags/$flagId"
                    params={{ teamId: one.team_id, flagId: String(one.id) }}
                    search={{}}
                  >
                    {nameOf(one.team_id)}
                  </Link>
                ),
            },
            { id: 'by', header: 'Created by', belowOnPhone: true, cell: ({ created_by }) => <Author of={created_by} /> },
            { id: 'created', header: 'Created', align: 'right', belowOnPhone: true, cell: (one) => <TimeAgo value={one.created_at} /> },
            { id: 'rollout', header: 'Release conditions', belowOnPhone: true, cell: (one) => describeRollout(one) },
            { id: 'status', header: 'Status', cell: (one) => <ProjectSwitch flag={one} project={nameOf(one.team_id)} /> },
          ]}
        />
      </Panel>
      {rows?.length === 1 && others.length > 0 && <p className="text-muted">This feature flag is not being used in any other project.</p>}
    </div>
  )
}

function CopyFlag({ flag, there }: { flag: FeatureFlag; there: FlagThere[] }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const { others, nameOf } = useOtherProjects()
  const [target, setTarget] = useState<string | null>(null)
  const [withSchedule, setWithSchedule] = useState(false)
  const [withNeeds, setWithNeeds] = useState(true)
  const [off, setOff] = useState(false)
  const needs = (flag.filters?.groups ?? []).some(({ properties }) => properties.some(({ type }) => type === 'flag'))
  const exists = there.some(({ team_id: id }) => id === Number(target))
  const verb = exists ? 'Update' : 'Copy'
  const copy = useMutation({
    mutationFn: () =>
      copyFlag(teamId, flag.id, {
        target_project_ids: [Number(target)],
        disable_copied_flag: off,
        copy_schedule: withSchedule,
        ...(needs && { copy_dependencies: withNeeds }),
      }),
    onSuccess: async ({ success, failed }) => {
      await queryClient.invalidateQueries({ queryKey: ['flags'] })
      if (failed.length === 0 && success.every((item) => item.flag_dependency_warnings.length === 0)) {
        toast.success(`Feature flag ${exists ? 'updated' : 'copied'} successfully!`)
      }
    },
  })
  return (
    <section aria-label="Feature flag copy" className="flex flex-col gap-3 rounded-lg border border-line bg-surface p-4">
      <div>
        <h2 className="text-base font-semibold">Feature flag copy</h2>
        <p className="text-muted">Copy your flag and its configuration to another project.</p>
      </div>
      {copy.error && <Banner tone="danger">{copy.error.message}</Banner>}
      {copy.data?.failed.map(({ project_id: id, error_message: message }) => (
        <Banner key={id} tone="danger">
          {nameOf(id)}: {message}
        </Banner>
      ))}
      {copy.data?.success
        .filter((item) => item.flag_dependency_warnings.length > 0)
        .map(({ team_id: id, flag_dependency_warnings: warnings }) => (
          <Banner key={id} tone="warning">
            {nameOf(id)}: copied and disabled. {warnings.join(' ')}
          </Banner>
        ))}
      <div className="flex flex-wrap items-end gap-x-4 gap-y-3">
        <div className="flex flex-col gap-1">
          <span className="font-medium">Key</span>
          <code className="flex h-8 items-center">{flag.key}</code>
        </div>
        <span aria-hidden className="flex h-8 items-center text-muted">
          →
        </span>
        <div className="w-full max-w-72">
          <Field label="Destination project">
            <Combobox aria-label="Destination project" placeholder="Select a project" options={others} value={target} onChange={setTarget} />
          </Field>
        </div>
        <Button
          variant="primary"
          loading={copy.isPending}
          disabledReason={target === null ? 'Select destination project' : !flag.can_edit ? 'You may not edit this flag' : undefined}
          onClick={() => copy.mutate()}
        >
          {verb}
        </Button>
      </div>
      <div className="flex flex-wrap gap-x-6 gap-y-2">
        <Checkbox label="Copy schedules" checked={withSchedule} onChange={setWithSchedule} />
        {needs && <Checkbox label="Copy dependencies" hint="Also the flags that its conditions ask for, if they are not there yet." checked={withNeeds} onChange={setWithNeeds} />}
        <Checkbox label="Copy as disabled" checked={off} onChange={setOff} />
      </div>
    </section>
  )
}
