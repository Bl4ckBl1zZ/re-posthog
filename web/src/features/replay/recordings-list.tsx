import { lazy, Suspense, useState } from 'react'

import { ErrorBoundary } from '@/components/error-boundary'
import type { PropertyFilter } from '@/components/property-filter'
import { LoadingState } from '@/components/states'

import type { EventFilter, Filters } from './filters'

const Watch = lazy(() => import('./watch').then((module) => ({ default: module.Watch })))

interface About {
  /** The UUID or a distinct ID. */
  person?: string
  cohort?: number
  flag?: string
  /** Of the flag. */
  variant?: string
  /** Id of an issue in the errors. */
  issue?: string
  group?: { type: number; key: string }
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

/** The recordings that have to do with one thing. */
export function filtersFor({ person, cohort, flag, variant, issue, group }: About): Filters {
  const properties: PropertyFilter[] = []
  const events: EventFilter[] = []
  if (cohort !== undefined) properties.push({ type: 'cohort', key: 'id', operator: 'in', value: cohort })
  if (flag !== undefined) {
    // Libraries note the answer of each flag with every event.
    const key = `$feature/${flag}`
    if (variant !== undefined) properties.push({ type: 'event', key, operator: 'exact', value: [variant] })
    else {
      const isOn: PropertyFilter[] = [
        { type: 'event', key, operator: 'is_set' },
        { type: 'event', key, operator: 'is_not', value: ['false'] },
      ]
      events.push({ properties: isOn })
    }
  }
  if (issue !== undefined) properties.push({ type: 'event', key: '$exception_issue_id', operator: 'exact', value: [issue] })
  if (group !== undefined) properties.push({ type: 'event_metadata', key: `$group_${group.type}`, operator: 'exact', value: [group.key] })
  return {
    from: '-30d',
    // Whoever looks at one thing wants to see all of it.
    min: 0,
    withoutTests: false,
    ...(person !== undefined && (UUID.test(person) ? { person } : { distinct_id: person })),
    ...(properties.length > 0 && { properties }),
    ...(events.length > 0 && { event_filters: events }),
  }
}

/** List and player for one person, cohort, flag, issue or group. */
export function RecordingsFor({ filter }: { filter: About }) {
  return <Inner key={JSON.stringify(filter)} filter={filter} />
}

function Inner({ filter }: { filter: About }) {
  const [base] = useState(() => filtersFor(filter))
  const [filters, setFilters] = useState(base)
  const [selected, setSelected] = useState<string | undefined>()
  return (
    <ErrorBoundary>
      <Suspense fallback={<LoadingState label="Loading recordings…" />}>
        <Watch embedded base={base} filters={filters} onFilters={setFilters} selected={selected} onSelect={setSelected} />
      </Suspense>
    </ErrorBoundary>
  )
}
