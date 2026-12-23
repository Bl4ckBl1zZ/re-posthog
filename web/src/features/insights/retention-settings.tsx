import { PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'

import { AggregationSetting, type EditorProps, Goals, NumberBox, Section, Setting } from './parts'
import { type RetentionEntity, type RetentionFilter, without } from './query'

const TYPES = [
  { value: 'retention_first_time', label: 'for the first time in the dates' },
  { value: 'retention_first_ever_occurrence', label: 'for the first time ever' },
  { value: 'retention_recurring', label: 'again and again' },
]
const PERIODS = ['Hour', 'Day', 'Week', 'Month'].map((value) => ({ value, label: `${value.toLowerCase()}s` }))
const REFERENCES = [
  { value: 'total', label: 'Share of the whole group' },
  { value: 'previous', label: 'Share of the period before' },
]
const MEANS = [
  { value: 'simple', label: 'Every group counts the same' },
  { value: 'weighted', label: 'Large groups count more' },
]
const VIEWS = [
  { value: 'ActionsTable', label: 'Table' },
  { value: 'ActionsLineGraph', label: 'Lines' },
]

const toEntity = (entity: RetentionEntity | undefined): Entity =>
  entity?.type === 'actions'
    ? { type: 'action', id: Number(entity.id), name: entity.name ?? `Action ${entity.id}` }
    : { type: 'event', event: entity?.id === null || entity?.id === undefined ? null : String(entity.id) }

function EntityEditor({ teamId, label, entity, onChange }: { teamId: number; label: string; entity: RetentionEntity | undefined; onChange: (entity: RetentionEntity) => void }) {
  const filters = entity?.properties ?? []
  return (
    <div role="group" aria-label={label} className="flex flex-col gap-2">
      <EventPicker
        teamId={teamId}
        aria-label={label}
        value={toEntity(entity)}
        onChange={(next) =>
          onChange({
            ...(filters.length > 0 && { properties: filters }),
            ...(next.type === 'action'
              ? { id: next.id, name: next.name, type: 'actions' }
              : { id: next.event, name: next.event, type: 'events' }),
          })
        }
      />
      <PropertyFilterEditor teamId={teamId} filters={filters} onChange={(properties) => onChange(without({ ...entity, properties: properties.length > 0 ? properties : undefined }))} />
    </div>
  )
}

export function RetentionSettings(props: EditorProps) {
  const { teamId, query, onChange } = props
  const filter = query.retentionFilter ?? {}
  const change = (next: Partial<RetentionFilter>) => onChange({ ...query, retentionFilter: without({ ...filter, ...next }) })
  const display = filter.display === 'ActionsLineGraph' ? 'ActionsLineGraph' : 'ActionsTable'
  return (
    <>
      <Section title="People who did">
        <EntityEditor teamId={teamId} label="First event" entity={filter.targetEntity} onChange={(targetEntity) => change({ targetEntity })} />
        <Select aria-label="When people count" options={TYPES} value={filter.retentionType ?? 'retention_first_time'} onChange={(retentionType) => change({ retentionType })} />
      </Section>
      <Section title="And came back to do">
        <EntityEditor teamId={teamId} label="Event of coming back" entity={filter.returningEntity} onChange={(returningEntity) => change({ returningEntity })} />
      </Section>
      <Section title="Counting">
        <Setting label="Look at">
          <NumberBox label="Number of periods" min={1} max={100} value={filter.totalIntervals ?? 8} onChange={(totalIntervals) => change({ totalIntervals })} />
          <Select inline aria-label="Length of a period" options={PERIODS} value={filter.period ?? 'Day'} onChange={(period) => change({ period })} />
        </Setting>
        <AggregationSetting {...props} />
        <Setting label="Percentages">
          <Select inline aria-label="What percentages mean" options={REFERENCES} value={filter.retentionReference ?? 'total'} onChange={(retentionReference) => change({ retentionReference })} />
        </Setting>
        <Setting label="Average">
          <Select inline aria-label="Average" options={MEANS} value={filter.meanRetentionCalculation === 'weighted' ? 'weighted' : 'simple'} onChange={(meanRetentionCalculation) => change({ meanRetentionCalculation })} />
        </Setting>
        <Setting label="View">
          <Select inline aria-label="View of retention" options={VIEWS} value={display} onChange={(value) => change({ display: value === 'ActionsTable' ? undefined : value })} />
        </Setting>
        {display === 'ActionsLineGraph' && <Goals goals={filter.goalLines ?? []} onChange={(goals) => change({ goalLines: goals.length > 0 ? goals : undefined })} />}
      </Section>
    </>
  )
}
