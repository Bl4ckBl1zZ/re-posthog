import { useQueries } from '@tanstack/react-query'
import { Link, linkOptions } from '@tanstack/react-router'
import { ArrowRight, Plus } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { Author } from '@/components/author'
import { Banner } from '@/components/banner'
import { LinkButton } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { type Experiment, experimentQuery } from '@/features/experiments/api'
import { durationText, remainingText } from '@/features/experiments/remaining'
import { StatusBadge } from '@/features/experiments/status'

import type { FeatureFlag } from './api'
import { variantsOf } from './model'

/** The experiments that this flag splits people for. */
export function FlagExperiments({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  const linked = flag.experiment_set_metadata
  const experiments = useQueries({ queries: linked.map(({ id }) => experimentQuery(team.id, id)) })
  const error = experiments.find((one) => one.error)?.error ?? null
  const rows = experiments.every((one) => one.data) ? experiments.map((one) => one.data as Experiment) : undefined
  const create = !flag.deleted && variantsOf(flag.filters).length > 1 && (
    <LinkButton
      variant="primary"
      icon={<Plus size={14} aria-hidden />}
      to="/project/$teamId/experiments/new"
      params={{ teamId: team.id }}
      search={{ flag: flag.key }}
    >
      Create experiment
    </LinkButton>
  )
  if (linked.length === 0) {
    return (
      <EmptyState title="No experiments use this feature flag yet" action={create}>
        {create ? 'Measure what the variants of this flag change.' : 'An experiment needs a flag with at least two variants.'}
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col gap-4">
      <Banner>
        Showing experiments associated with this feature flag.{' '}
        <Link className="inline-flex items-center gap-1 text-accent underline" to="/project/$teamId/experiments" params={{ teamId: team.id }} search={{}}>
          See all experiments <ArrowRight size={14} aria-hidden />
        </Link>
      </Banner>
      <Panel flush>
        <DataTable
          label="Experiments"
          rows={rows}
          rowKey={({ id }) => id}
          error={error}
          onRetry={() => experiments.forEach((one) => void one.refetch())}
          rowLink={({ id }) =>
            linkOptions({ to: '/project/$teamId/experiments/$experimentId', params: { teamId: team.id, experimentId: String(id) }, search: {} })
          }
          columns={[
            {
              id: 'name',
              header: 'Name',
              cell: ({ name, description }) => (
                <span className="flex flex-col">
                  {name}
                  {description && <span className="line-clamp-1 text-xs font-normal text-muted">{description}</span>}
                </span>
              ),
            },
            { id: 'by', header: 'Created by', belowOnPhone: true, cell: ({ created_by }) => <Author of={created_by} /> },
            { id: 'created', header: 'Created', align: 'right', belowOnPhone: true, cell: (one) => <TimeAgo value={one.created_at} /> },
            { id: 'started', header: 'Started', align: 'right', belowOnPhone: true, cell: (one) => (one.start_date === null ? null : <TimeAgo value={one.start_date} />) },
            { id: 'duration', header: 'Duration', belowOnPhone: true, cell: durationText },
            { id: 'remaining', header: 'Remaining', belowOnPhone: true, cell: remainingText },
            { id: 'status', header: 'Status', cell: ({ status }) => <StatusBadge status={status} /> },
          ]}
        />
      </Panel>
    </div>
  )
}
