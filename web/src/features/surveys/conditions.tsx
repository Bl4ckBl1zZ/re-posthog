import { Link } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { useCurrentProject } from '@/app/session'
import { describeFilter } from '@/components/property-filter'
import { plural } from '@/lib/format'
import { eventLabel, propertyLabel } from '@/lib/labels'

import { type Draft, type EventTrigger, type FlagOfSurvey, TRIGGER_OPERATORS } from './model'

const URL_WORDS: Record<string, string> = {
  icontains: 'contains',
  not_icontains: 'does not contain',
  exact: 'is',
  is_not: 'is not',
  regex: 'matches the pattern',
  not_regex: 'does not match the pattern',
}

const describeTrigger = ({ name, propertyFilters }: EventTrigger): string => {
  const filters = Object.entries(propertyFilters ?? {}).map(([key, { operator, values }]) => {
    const words = TRIGGER_OPERATORS.find(({ value }) => value === operator)?.label ?? operator
    return `${propertyLabel(key, 'event')} ${words} ${values.join(' or ')}`
  })
  return filters.length === 0 ? eventLabel(name) : `${eventLabel(name)} (${filters.join(' and ')})`
}

export function describeSchedule(draft: Pick<Draft, 'schedule' | 'iteration_count' | 'iteration_frequency_days' | 'repeat_until_stopped'>): string {
  if (draft.schedule === 'always') return 'Every time the conditions fit'
  if (draft.schedule === 'once') return 'Once for each person'
  const every = `Every ${plural(draft.iteration_frequency_days ?? 0, 'day')}`
  return draft.repeat_until_stopped ? `${every}, until it is stopped` : `${every}, ${plural(draft.iteration_count ?? 0, 'time')}`
}

type Linked = Pick<FlagOfSurvey, 'id' | 'key'> | null

/** What must fit before the survey shows, each with a name. Empty if everybody sees it. */
export function conditionsOf(draft: Draft, flag: Linked): [name: string, value: ReactNode][] {
  const { conditions, appearance, targeting } = draft
  const rows: [string, ReactNode][] = []
  if (draft.type === 'external_survey') return rows
  if (conditions.url) {
    rows.push(['Page address', `${URL_WORDS[conditions.urlMatchType ?? 'icontains'] ?? conditions.urlMatchType} ${conditions.url}`])
  }
  if (conditions.selector) rows.push(['Element', <code key="selector">{conditions.selector}</code>])
  if (conditions.deviceTypes && conditions.deviceTypes.length > 0) rows.push(['Devices', conditions.deviceTypes.join(', ')])
  if (draft.linked_flag_id !== null) {
    const variant = conditions.linkedFlagVariant
    rows.push([
      'Feature flag',
      <FlagLink key="flag" flag={flag?.id === draft.linked_flag_id ? flag : { id: draft.linked_flag_id, key: `Flag ${draft.linked_flag_id}` }} variant={variant} />,
    ])
  }
  const triggers = [
    ...(conditions.events?.values ?? []).map(describeTrigger),
    ...(conditions.actions?.values ?? []).map(({ id, name }) => name ?? `Action ${id}`),
  ]
  if (triggers.length > 0) {
    rows.push(['After', `${triggers.join(' or ')}${conditions.events?.repeatedActivation ? ', every time' : ''}`])
  }
  const delay = appearance.surveyPopupDelaySeconds
  if (typeof delay === 'number' && delay > 0) rows.push(['Wait', plural(delay, 'second')])
  const cancels = conditions.cancelEvents?.values ?? []
  if (cancels.length > 0) rows.push(['Not after', cancels.map(describeTrigger).join(' or ')])
  if (conditions.seenSurveyWaitPeriodInDays) {
    rows.push(['Not if they saw a survey', `in the last ${plural(conditions.seenSurveyWaitPeriodInDays, 'day')}`])
  }
  const people = targeting?.groups.map(({ properties = [], rollout_percentage: percentage }) => {
    const filters = properties.map(describeFilter).join(' and ') || 'Everybody'
    return (percentage ?? 100) === 100 ? filters : `${filters}, ${percentage}% of them`
  })
  if (people && people.length > 0) rows.push(['People', people.join(', or ')])
  return rows
}

function FlagLink({ flag, variant }: { flag: Pick<FlagOfSurvey, 'id' | 'key'>; variant: string | undefined }) {
  const { team } = useCurrentProject()
  return (
    <>
      <Link
        to="/project/$teamId/feature_flags/$flagId"
        params={{ teamId: team.id, flagId: String(flag.id) }}
        className="rounded-sm text-accent wrap-anywhere hover:underline"
      >
        {flag.key}
      </Link>
      {variant && variant !== 'any' && ` is ${variant}`}
    </>
  )
}

/** Who sees the survey and when, as a list. */
export function ConditionList({ draft, flag }: { draft: Draft; flag: Linked }) {
  const rows = conditionsOf(draft, flag)
  return (
    <div className="flex flex-col gap-2">
      <p className="text-muted">
        {draft.type === 'external_survey'
          ? 'Anybody with the link can answer.'
          : draft.type === 'api'
            ? 'Your own code decides who sees it. These conditions come with the survey:'
            : rows.length === 0
              ? 'Everybody sees it, on every page.'
              : 'People see it when all of this fits:'}
      </p>
      {rows.length > 0 && (
        <dl aria-label="Display conditions" className="grid gap-x-4 gap-y-1.5 sm:grid-cols-[9rem_minmax(0,1fr)]">
          {rows.map(([name, value]) => (
            <div key={name} className="sm:col-span-2 sm:grid sm:grid-cols-subgrid">
              <dt className="text-muted">{name}</dt>
              <dd className="wrap-anywhere">{value}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  )
}
