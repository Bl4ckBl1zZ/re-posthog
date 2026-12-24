import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions, useNavigate } from '@tanstack/react-router'
import { Plus, Rocket } from 'lucide-react'
import { useEffect, useState } from 'react'

import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { Tooltip } from '@/components/tooltip'
import { countsQuery } from '@/features/surveys/api'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { type EarlyAccessFeature, earlyKey, earlyPath, type Stage } from './api'
import { AssigneeSelect } from './assignee'
import { StageTag, useEarlyChange } from './early-parts'

const route = getRouteApi('/signed-in/project/$teamId/early_access_features')

const ORDER: Record<Stage, number> = { draft: 0, concept: 1, alpha: 2, beta: 3, 'general-availability': 4, archived: 5 }

/** The survey that collects who waits for the feature, as the payload names it. */
const waitlistOf = ({ payload }: EarlyAccessFeature): string | null => (typeof payload['survey_id'] === 'string' ? payload['survey_id'] : null)

export function EarlyAccessPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const goto = useNavigate()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  useEffect(() => {
    const next = settled === '' ? undefined : settled
    // Not again for the same one, or it would take back what was remembered.
    void navigate({ search: (before) => (before.search === next ? before : { ...before, search: next }), replace: true })
  }, [settled, navigate])
  useListMemory({
    key: 'early-access',
    search,
    navigate: (next) => {
      setText(next.search ?? '')
      void navigate({ search: next, replace: true })
    },
    keep: ['search'],
  })
  useShortcut('mod+n', 'New early access feature', () => void goto({ to: '/project/$teamId/early_access_features/new', params: { teamId } }), {
    group: 'Early access features',
  })
  const query = { search: search.search }
  const features = usePages<EarlyAccessFeature>([...earlyKey(teamId), query], earlyPath(teamId), query)
  const hasWaitlists = (features.rows ?? []).some((feature) => waitlistOf(feature) !== null)
  const counts = useQuery({ ...countsQuery(teamId), enabled: hasWaitlists })
  const assign = useEarlyChange('Assignee changed')
  const create = (
    <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/early_access_features/new" params={{ teamId }}>
      New feature
    </LinkButton>
  )
  return (
    <>
      <SceneHeader
        name="Early access features"
        description="Allow your users to individually enable or disable features that are in public beta."
        actions={create}
      />
      <div className="flex flex-col gap-3">
        <div role="search" className="w-full max-w-72">
          <Input
            type="search"
            aria-label="Search early access features"
            placeholder="Search early access features..."
            value={text}
            onValueChange={setText}
          />
        </div>
        <Panel flush>
          <DataTable
            label="Early access features"
            rows={features.rows}
            rowKey={({ id }) => id}
            error={features.error}
            onRetry={features.refetch}
            more={features.more}
            rowLink={({ id }) =>
              linkOptions({ to: '/project/$teamId/early_access_features/$featureId', params: { teamId, featureId: id }, search: {} })
            }
            empty={
              search.search ? (
                <p className="px-4 py-6 text-muted">No early access features match your search</p>
              ) : (
                <EmptyState icon={<Rocket size={20} aria-hidden />} title="Create your first early access feature" action={create}>
                  Let people try features before everybody has them. They join and leave by themselves.
                </EmptyState>
              )
            }
            columns={[
              {
                id: 'name',
                header: 'Name',
                sortValue: ({ name }) => name.toLowerCase(),
                cell: ({ name, description }) => (
                  <span className="flex flex-col">
                    <span className="font-medium">{name}</span>
                    {description && <span className="line-clamp-2 text-xs font-normal text-muted">{description}</span>}
                  </span>
                ),
              },
              { id: 'stage', header: 'Stage', sortValue: ({ stage }) => ORDER[stage], cell: ({ stage }) => <StageTag stage={stage} /> },
              {
                id: 'waitlist',
                header: 'Waitlist',
                belowOnPhone: true,
                sortValue: (feature) => {
                  const survey = waitlistOf(feature)
                  return survey === null ? -1 : (counts.data?.[survey] ?? 0)
                },
                cell: (feature) => {
                  const survey = waitlistOf(feature)
                  if (survey === null || !counts.data) {
                    return (
                      <Tooltip content={survey === null ? 'No survey collects a waitlist for this feature' : 'The sign-ups are loading'}>
                        <span tabIndex={0} className="text-muted">
                          –
                        </span>
                      </Tooltip>
                    )
                  }
                  const count = counts.data[survey] ?? 0
                  return (
                    <Link
                      className="relative z-1 text-accent underline"
                      to="/project/$teamId/surveys/$surveyId"
                      params={{ teamId, surveyId: survey }}
                      search={{}}
                      aria-label={`${count} waitlist signups for ${feature.name}`}
                    >
                      {formatNumber(count)}
                    </Link>
                  )
                },
              },
              {
                id: 'assignee',
                header: 'Assignee',
                belowOnPhone: true,
                cell: (feature) => (
                  // Above the link of the row.
                  <span className="relative z-1 inline-block">
                    <AssigneeSelect
                      inline
                      label={`Assignee of ${feature.name}`}
                      value={feature.assignee?.id ?? null}
                      disabled={assign.isPending}
                      onChange={(id) => assign.mutate({ id: feature.id, change: { assignee: id === null ? null : { type: 'user', id } } })}
                    />
                  </span>
                ),
              },
              {
                id: 'created',
                header: 'Created',
                belowOnPhone: true,
                sortValue: (feature) => feature.created_at,
                cell: (feature) => <TimeAgo value={feature.created_at} />,
              },
            ]}
          />
        </Panel>
      </div>
    </>
  )
}
