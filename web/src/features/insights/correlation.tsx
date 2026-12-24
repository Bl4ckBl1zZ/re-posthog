import { Ban } from 'lucide-react'
import { useState } from 'react'

import { type QueryNode, useQueryRun } from '@/api/query'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field } from '@/components/field'
import { usePropertyDefinitions } from '@/components/property-filter/api'
import { QueryView } from '@/components/query-view'
import { useEventChoices } from '@/components/series/api'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { formatNumber } from '@/lib/format'
import { WithIcon } from '@/components/value-icon'
import { eventLabel, propertyLabel } from '@/lib/labels'
import { useSettled } from '@/lib/use-settled'

import type { Actors } from './actors'
import type { InsightQuery } from './query'

export interface Found {
  /** An event, or a property with `value`. */
  name: string
  /** Empty for people without the property. */
  value?: string
  success_count: number
  failure_count: number
  odds_ratio: number
  correlation_type: 'success' | 'failure'
}

export interface Correlations {
  events: Found[]
  success_total: number
  failure_total: number
  /** One side is more than ten times larger. */
  skewed: boolean
  /** Properties with so many values that they say nothing. */
  too_many_values: string[]
}

type What = 'events' | 'properties'

/** What someone has chosen, kept in this browser for each project: PostHog has no place for it either. */
interface Choice {
  withoutEvents: string[]
  personProperties: string[]
  groupProperties: string[]
}

const FIRST: Choice = {
  // SDKs send these by themselves, at any time.
  withoutEvents: ['$feature_flag_called', '$set', '$web_vitals'],
  personProperties: ['$browser', '$os', '$geoip_country_code', '$initial_referring_domain'],
  groupProperties: [],
}
const MAX_PROPERTIES = 20

const keyOf = (teamId: number) => `funnel-correlation:${teamId}`
const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.every((item) => typeof item === 'string')

function readChoice(teamId: number): Choice {
  try {
    const kept = JSON.parse(localStorage.getItem(keyOf(teamId)) ?? '{}') as Partial<Record<keyof Choice, unknown>>
    const list = (name: keyof Choice) => (isTexts(kept[name]) ? kept[name] : FIRST[name])
    return { withoutEvents: list('withoutEvents'), personProperties: list('personProperties'), groupProperties: list('groupProperties') }
  } catch {
    return FIRST
  }
}

/** The people, or groups, behind one count. */
export function correlationActors(query: QueryNode, { name, value }: Found, converted: boolean): Actors {
  const what =
    value === undefined
      ? { funnelCorrelationPersonEntity: { kind: 'EventsNode', event: name } }
      : { funnelCorrelationPropertyValues: [{ key: name, value, type: 'person', operator: 'exact' }] }
  return {
    title: `${converted ? 'Came through' : 'Got lost'} · ${label({ name, ...(value !== undefined && { value }) })}`,
    source: { kind: 'FunnelCorrelationActorsQuery', source: query, funnelCorrelationPersonConverted: converted, ...what },
  }
}

const label = ({ name, value }: Pick<Found, 'name' | 'value'>) => (value === undefined ? eventLabel(name) : `${propertyLabel(name)}: ${value || 'not set'}`)

/** 3 for odds that are three times higher or three times lower. */
const strength = ({ odds_ratio: odds }: Found) => (odds < 1 ? 1 / odds : odds)

interface CorrelationProps {
  teamId: number
  query: InsightQuery
  onPick: (actors: Actors) => void
}

/** Which events and properties go with coming through a funnel. It reads a lot, so it waits for a click. */
export function Correlation(props: CorrelationProps) {
  const [isOpen, setOpen] = useState(false)
  return (
    <section aria-label="Correlation" className="mt-4 border-t border-line pt-4">
      {isOpen ? (
        <Opened {...props} />
      ) : (
        <div className="flex flex-wrap items-center gap-3">
          <Button size="sm" onClick={() => setOpen(true)}>
            What goes with success or failure?
          </Button>
          <span className="text-xs text-muted">Compares who came through this funnel with who got lost.</span>
        </div>
      )}
    </section>
  )
}

function Opened({ teamId, query, onPick }: CorrelationProps) {
  const [what, setWhat] = useState<What>('events')
  const [choice, setChoice] = useState(() => readChoice(teamId))
  const change = (next: Partial<Choice>) => {
    const all = { ...choice, ...next }
    setChoice(all)
    try {
      localStorage.setItem(keyOf(teamId), JSON.stringify(all))
    } catch {
      // It still holds until the page is closed.
    }
  }
  const group = query.aggregation_group_type_index ?? null
  const by = query.funnelsFilter?.funnelAggregateByHogQL
  // Sessions and other values have no properties of their own.
  const hasProperties = group !== null || !by || by === 'person_id'
  const list = group === null ? 'personProperties' : 'groupProperties'
  const events = (
    <div className="flex flex-col gap-3">
      <EventsLeftOut teamId={teamId} values={choice.withoutEvents} onChange={(withoutEvents) => change({ withoutEvents })} />
      <Table
        teamId={teamId}
        query={{ kind: 'FunnelCorrelationQuery', source: query, funnelCorrelationType: 'events', funnelCorrelationExcludeEventNames: choice.withoutEvents }}
        onPick={onPick}
        onLeaveOut={({ name }) => change({ withoutEvents: [...choice.withoutEvents, name] })}
      />
    </div>
  )
  const names = choice[list]
  const properties = (
    <div className="flex flex-col gap-3">
      <PropertiesOf teamId={teamId} group={group} values={names} onChange={(next) => change({ [list]: next.slice(0, MAX_PROPERTIES) })} />
      <Table
        teamId={teamId}
        query={names.length === 0 ? null : { kind: 'FunnelCorrelationQuery', source: query, funnelCorrelationType: 'properties', funnelCorrelationNames: names }}
        onPick={onPick}
        onLeaveOut={({ name }) => change({ [list]: names.filter((item) => item !== name) })}
      />
    </div>
  )
  return (
    <div className="flex flex-col gap-2">
      <h2 className="font-medium">What goes with success or failure</h2>
      <p className="text-xs text-muted">
        Events count between the first and the last step, or until the time for the funnel is over. That something goes with success does not mean that it is the reason.
      </p>
      {hasProperties ? (
        <Tabs
          label="What is compared"
          value={what}
          onChange={setWhat}
          tabs={[
            { value: 'events', label: 'Events', content: events },
            { value: 'properties', label: group === null ? 'Properties of people' : 'Properties of groups', content: properties },
          ]}
        />
      ) : (
        events
      )}
    </div>
  )
}

interface ListProps {
  teamId: number
  values: string[]
  onChange: (values: string[]) => void
}

const toOption = (labelOf: (name: string) => string) => ({ name }: { name: string }) => ({ value: name, label: labelOf(name) })

function EventsLeftOut({ teamId, values, onChange }: ListProps) {
  const [search, setSearch] = useState('')
  const events = useEventChoices(teamId, useSettled(search.trim()))
  return (
    <Field label="Without these events" hint="The steps of the funnel are never in the list.">
      <MultiCombobox
        allowCustom
        aria-label="Without these events"
        placeholder="Events"
        options={(events.data ?? []).map(toOption(eventLabel))}
        loading={events.isFetching}
        onSearch={setSearch}
        values={values}
        onChange={onChange}
      />
    </Field>
  )
}

function PropertiesOf({ teamId, values, onChange, group }: ListProps & { group: number | null }) {
  const [search, setSearch] = useState('')
  const found = usePropertyDefinitions(teamId, group === null ? 'person' : 'group', useSettled(search.trim()), group, true)
  return (
    <Field label="Properties to compare" hint={`At most ${MAX_PROPERTIES}. Good ones have few different values.`}>
      <MultiCombobox
        allowCustom
        aria-label="Properties to compare"
        placeholder="Properties"
        options={(found.data ?? []).map(toOption(propertyLabel))}
        loading={found.isFetching}
        onSearch={setSearch}
        values={values}
        onChange={onChange}
      />
    </Field>
  )
}

interface TableProps {
  teamId: number
  query: QueryNode | null
  onPick: (actors: Actors) => void
  onLeaveOut: (found: Found) => void
}

function Table({ teamId, query, onPick, onLeaveOut }: TableProps) {
  const run = useQueryRun<Correlations>(teamId, query && { query })
  const count = (id: 'success_count' | 'failure_count', header: string): Column<Found> => ({
    id,
    header,
    align: 'right',
    sortValue: (row) => row[id],
    cell: (row) =>
      row[id] === 0 || !query ? (
        formatNumber(row[id])
      ) : (
        <button
          type="button"
          aria-label={`${formatNumber(row[id])}, ${header.toLowerCase()}, ${label(row)}`}
          className="text-accent hover:underline"
          onClick={() => onPick(correlationActors(query, row, id === 'success_count'))}
        >
          {formatNumber(row[id])}
        </button>
      ),
  })
  const columns: Column<Found>[] = [
    {
      id: 'name',
      header: 'With',
      sortValue: label,
      cell: (row) => (
        <span className="wrap-anywhere">
          <WithIcon property={row.name} value={row.value}>
            {label(row)}
          </WithIcon>
        </span>
      ),
    },
    {
      id: 'odds',
      header: 'Odds of coming through',
      sortValue: strength,
      cell: (row) => (
        <span title={`Odds ratio ${row.odds_ratio.toPrecision(3)}`}>
          {strength(row).toLocaleString(undefined, { maximumFractionDigits: 1 })}× {row.correlation_type === 'success' ? 'higher' : 'lower'}
        </span>
      ),
    },
    count('success_count', 'Came through'),
    count('failure_count', 'Got lost'),
    {
      id: 'without',
      header: 'Leave out',
      hideHeader: true,
      cell: (row) => <IconButton label={`Leave out ${row.value === undefined ? eventLabel(row.name) : propertyLabel(row.name)}`} icon={<Ban size={14} aria-hidden />} onClick={() => onLeaveOut(row)} />,
    },
  ]
  return (
    <QueryView run={run} minHeight="12rem" idle={<EmptyState title="No property chosen">Choose at least one property.</EmptyState>}>
      {({ results }) => <Result results={results} columns={columns} />}
    </QueryView>
  )
}

function Result({ results, columns }: { results: Correlations; columns: Column<Found>[] }) {
  const { events, success_total, failure_total, skewed, too_many_values } = results
  if (success_total === 0 || failure_total === 0) {
    return (
      <EmptyState title="Nothing to compare">
        {success_total + failure_total === 0 ? 'Nobody entered the funnel.' : success_total === 0 ? 'Nobody came through the funnel.' : 'Nobody got lost in the funnel.'}
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col gap-3">
      <p className="text-muted">
        {formatNumber(success_total)} came through, {formatNumber(failure_total)} got lost.
      </p>
      {skewed && <Banner tone="warning">One of the two is more than ten times larger than the other, so take these numbers with care.</Banner>}
      {too_many_values.length > 0 && <Banner tone="info">{too_many_values.join(', ')}: too many different values to compare.</Banner>}
      <DataTable
        label="Correlation"
        columns={columns}
        rows={events}
        rowKey={(row) => JSON.stringify([row.name, row.value])}
        defaultSort={{ column: 'odds', descending: true }}
        empty={<EmptyState title="Nothing stands out">What few people did is left out, as it can be an accident.</EmptyState>}
      />
    </div>
  )
}
