import { useState } from 'react'

import { Panel } from '../page'
import type { FilterGroups } from '../property-filter/groups'
import { FilterGroupsEditor } from '../property-filter/groups-editor'
import type { BreakdownFilter } from './breakdown'
import { BreakdownPicker } from './breakdown-picker'
import { type Entity, EventPicker } from './event-picker'
import type { SeriesNode } from './series'
import { SeriesEditor } from './series-editor'

const SERIES: SeriesNode[] = [
  { kind: 'EventsNode', event: '$pageview', custom_name: 'Visits' },
  {
    kind: 'EventsNode',
    event: 'order placed',
    math: 'avg',
    math_property: 'amount',
    math_property_type: 'numerical_event_properties',
    properties: [{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }],
  },
  { kind: 'ActionsNode', id: 31, name: 'Checkout started', math: 'hogql', math_hogql: 'uniq(properties.cart)' },
  { kind: 'DataWarehouseNode', name: 'Refunds in the data warehouse', table_name: 'refunds' },
]
const STEPS: SeriesNode[] = [
  { kind: 'EventsNode', event: 'product viewed' },
  { kind: 'EventsNode', event: 'order placed' },
]
const GROUPS: FilterGroups = {
  type: 'OR',
  values: [
    {
      type: 'AND',
      values: [
        { type: 'person', key: 'plan', operator: 'exact', value: ['team'] },
        { type: 'person', key: 'seats', operator: 'gt', value: 5 },
      ],
    },
    { type: 'OR', values: [{ type: 'cohort', key: 'id', operator: 'in', value: 11, cohort_name: 'Paying customers' }] },
  ],
}

export default function Example() {
  const [series, setSeries] = useState(SERIES)
  const [steps, setSteps] = useState(STEPS)
  const [event, setEvent] = useState<Entity | null>(null)
  const [groups, setGroups] = useState(GROUPS)
  const [breakdown, setBreakdown] = useState<BreakdownFilter>({
    breakdowns: [
      { property: '$browser', type: 'event' },
      { property: 'industry', type: 'group', group_type_index: 0 },
    ],
  })
  const [cohorts, setCohorts] = useState<BreakdownFilter>({ breakdown: ['all', 11], breakdown_type: 'cohort' })
  return (
    <>
      <Panel title="Series">
        <SeriesEditor teamId={1} series={series} onChange={setSeries} />
        <output data-testid="series" className="hidden">{JSON.stringify(series)}</output>
      </Panel>
      <Panel title="Steps">
        <SeriesEditor teamId={1} series={steps} onChange={setSteps} math="funnel" numbered min={2} addLabel="Add step" />
      </Panel>
      <Panel title="Filter groups">
        <FilterGroupsEditor teamId={1} groups={groups} onChange={setGroups} />
      </Panel>
      <Panel title="Breakdowns">
        <div className="flex flex-col gap-6">
          <BreakdownPicker teamId={1} value={breakdown} onChange={setBreakdown} />
          <BreakdownPicker teamId={1} value={cohorts} onChange={setCohorts} />
        </div>
      </Panel>
      <Panel title="One event">
        <div className="max-w-64">
          <EventPicker teamId={1} value={event} onChange={setEvent} onlyNamed />
        </div>
      </Panel>
    </>
  )
}
