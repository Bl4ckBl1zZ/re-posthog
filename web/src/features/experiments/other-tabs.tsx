import { getRouteApi } from '@tanstack/react-router'
import { CirclePlay } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { CodeFor } from '@/features/flags/code'
import { Feedback } from '@/features/flags/feedback-tab'
import { surveyOfFlag } from '@/features/flags/links'
import { RecordingsFor } from '@/features/replay/recordings-list'

import { baselineOf, type Experiment, variantsOf } from './api'
import { WithFlag } from './variants-tab'

const route = getRouteApi('/signed-in/project/$teamId/experiments/$experimentId')

export function CodeTab({ experiment }: { experiment: Experiment }) {
  const keys = variantsOf(experiment).map(({ key }) => key)
  const [variant, setVariant] = useState(keys.find((key) => key !== baselineOf(experiment)) ?? keys[0] ?? 'test')
  const { filters, ensure_experience_continuity: persists } = experiment.feature_flag
  return (
    <Panel
      title="Implementation"
      description="Ask for the flag in your code, and show each person what belongs to their variant."
      actions={<Select inline aria-label="Variant in the code" options={keys.map((key) => ({ value: key, label: key }))} value={variant} onChange={setVariant} />}
    >
      <CodeFor
        flagKey={experiment.feature_flag_key}
        kind="variants"
        variants={keys}
        variant={variant}
        hasPayload={Object.keys(filters.payloads ?? {}).length > 0}
        groupType={filters.aggregation_group_type_index ?? null}
        persists={persists ?? false}
      />
    </Panel>
  )
}

const ALL = ''

/** What people did who saw a variant. */
export function RecordingsTab({ experiment }: { experiment: Experiment }) {
  const { variant } = route.useSearch()
  const navigate = route.useNavigate()
  const keys = variantsOf(experiment).map(({ key }) => key)
  if (experiment.start_date === null) {
    return (
      <EmptyState icon={<CirclePlay size={20} aria-hidden />} title="No recordings yet">
        Launch the experiment to see recordings of participants.
      </EmptyState>
    )
  }
  if ((experiment.feature_flag.filters.aggregation_group_type_index ?? null) !== null) {
    return (
      <EmptyState icon={<CirclePlay size={20} aria-hidden />} title="Not for groups">
        This experiment gives variants to groups, not to people, so there are no recordings of its participants.
      </EmptyState>
    )
  }
  const chosen = variant !== undefined && keys.includes(variant) ? variant : undefined
  return (
    <div className="flex flex-col gap-3">
      <span className="flex items-center gap-2">
        <span className="font-medium">Variant</span>
        <Select
          inline
          aria-label="Variant of the recordings"
          options={[{ value: ALL, label: 'All variants' }, ...keys.map((key) => ({ value: key, label: key }))]}
          value={chosen ?? ALL}
          onChange={(next) => void navigate({ search: (before) => ({ ...before, variant: next === ALL ? undefined : next }) })}
        />
      </span>
      <RecordingsFor filter={{ flag: experiment.feature_flag_key, ...(chosen !== undefined && { variant: chosen }) }} />
    </div>
  )
}

export function FeedbackTab({ experiment }: { experiment: Experiment }) {
  const teamId = useTeamId()
  return (
    <div className="flex flex-col gap-3">
      {experiment.status === 'draft' && <Banner>The experiment is a draft. A survey for its participants reaches nobody before the launch.</Banner>}
      <WithFlag experiment={experiment}>
        {(flag) => (
          <Feedback
            surveys={flag.surveys ?? []}
            title="Survey your experiment participants"
            about="Ask the people who saw a variant what they think of it."
            create={surveyOfFlag(teamId, flag.id)}
            of="this experiment"
          />
        )}
      </WithFlag>
    </div>
  )
}
