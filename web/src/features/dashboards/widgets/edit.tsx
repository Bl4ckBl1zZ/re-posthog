import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox, type ComboboxOption, MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select, type SelectOption } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { Switch } from '@/components/switch'
import { STATUS_LABELS, useAssignees } from '@/features/errors/parts'
import { experimentsQuery } from '@/features/experiments/api'
import { LEVELS, servicesQuery, viewsQuery } from '@/features/logs/api'
import { playlistsQuery } from '@/features/replay/api'
import { surveysQuery } from '@/features/surveys/api'
import type { Settings } from '@/lib/stored-settings'

import type { TileWidget } from '../api'
import { widgetOf } from '../names'
import {
  readEvents,
  readExperimentResults,
  readExperiments,
  readIssues,
  readLogs,
  readRecordings,
  readSurvey,
  type TestUsers,
} from './settings'

type Config = Record<string, unknown>
/** `undefined` takes a setting away, so that the usual value counts. */
type Change = (settings: Config) => void

interface PartProps {
  teamId: number
  config: Config
  change: Change
}

// --- Fields that several kinds have ----------------------------------------------------------

/** The value stays in the list if it is an unusual one, such as from PostHog. */
function withCurrent<T extends string>(options: readonly SelectOption<T>[], value: T): readonly SelectOption<T>[] {
  return options.some((option) => option.value === value) ? options : [...options, { value, label: value }]
}

const TIMES = [
  { value: '-1h', label: 'Last hour' },
  { value: '-24h', label: 'Last 24 hours' },
  { value: '-7d', label: 'Last 7 days' },
  { value: '-14d', label: 'Last 14 days' },
  { value: '-30d', label: 'Last 30 days' },
  { value: '-90d', label: 'Last 90 days' },
]

function Time({ value, change, extra = [] }: { value: string; change: Change; extra?: SelectOption<string>[] }) {
  return (
    <Field label="Time" hint="The dates of the dashboard do not change it.">
      <Select value={value} options={withCurrent([...TIMES, ...extra], value)} onChange={(date_from) => change({ dateRange: { date_from } })} />
    </Field>
  )
}

function Limit({ value, change, all = [5, 10, 25, 50, 100] }: { value: number; change: Change; all?: number[] }) {
  const options = all.map((count) => ({ value: String(count), label: String(count) }))
  return (
    <Field label="Rows">
      <Select value={String(value)} options={withCurrent(options, String(value))} onChange={(limit) => change({ limit: Number(limit) })} />
    </Field>
  )
}

interface OrderProps {
  value: string
  descending: boolean
  options: readonly SelectOption<string>[]
  change: Change
}

function Order({ value, descending, options, change }: OrderProps) {
  return (
    <>
      <Field label="Sort by">
        <Select value={value} options={withCurrent(options, value)} onChange={(orderBy) => change({ orderBy })} />
      </Field>
      <Field label="Direction">
        <Select
          value={descending ? 'DESC' : 'ASC'}
          options={[
            { value: 'DESC', label: 'Descending' },
            { value: 'ASC', label: 'Ascending' },
          ]}
          onChange={(orderDirection) => change({ orderDirection })}
        />
      </Field>
    </>
  )
}

function TestAccounts({ value, change }: { value: TestUsers; change: Change }) {
  return (
    <Field label="Internal and test users">
      <Select
        value={value === undefined ? 'usual' : value ? 'without' : 'with'}
        options={[
          { value: 'usual', label: 'As the project has it' },
          { value: 'without', label: 'Leave out' },
          { value: 'with', label: 'Show too' },
        ]}
        onChange={(next) => change({ filterTestAccounts: next === 'usual' ? undefined : next === 'without' })}
      />
    </Field>
  )
}

interface FiltersProps {
  teamId: number
  first: readonly PropertyFilter[]
  types: readonly ('event' | 'person')[]
  onChange: (complete: PropertyFilter[]) => void
}

/** Rows that are not finished stay here and are not stored. */
function Filters({ teamId, first, types, onChange }: FiltersProps) {
  const [rows, setRows] = useState<PropertyFilter[]>([...first])
  return (
    <div role="group" aria-label="Filters" className="flex flex-col gap-1 sm:col-span-2">
      <span className="font-medium">Filters</span>
      <PropertyFilterEditor
        teamId={teamId}
        filters={rows}
        types={types}
        onChange={(next) => {
          setRows(next)
          onChange(next.filter(isComplete))
        }}
      />
    </div>
  )
}

/** Conditions on events in the form of PostHog's widgets. One value is stored without a list. */
function toWidgetFilters(filters: readonly PropertyFilter[]): Config | undefined {
  if (filters.length === 0) return undefined
  const entries = filters.map(({ key, operator, value }, index) => {
    const filterId = `${key}-${index}`
    const plain: unknown = Array.isArray(value) && value.length === 1 ? value[0] : value
    return [filterId, { filterId, propertyName: key, optionId: filterId, operator, value: plain ?? null }] as const
  })
  return Object.fromEntries(entries)
}

interface ChoiceProps {
  label: string
  hint?: string
  value: string | undefined
  options: readonly ComboboxOption[] | undefined
  failed: boolean
  /** The choice of none. Without it there has to be one. */
  none?: string
  onChange: (value: string | undefined) => void
}

const NONE = ''
function Choice({ label, hint, value, options, failed, none, onChange }: ChoiceProps) {
  const all = [...(none !== undefined ? [{ value: NONE, label: none }] : []), ...(options ?? [])]
  return (
    <Field label={label} {...(hint !== undefined && { hint })}>
      <Combobox
        value={value ?? (none !== undefined ? NONE : null)}
        options={all}
        valueLabel={options ? 'Does not exist any more' : 'Loading…'}
        loading={options === undefined && !failed}
        empty={failed ? 'The list could not be loaded.' : 'Nothing found.'}
        onChange={(next) => onChange(next === NONE ? undefined : next)}
      />
    </Field>
  )
}

const Wide = ({ children }: { children: ReactNode }) => <div className="sm:col-span-2">{children}</div>

// --- Each kind -------------------------------------------------------------------------------

function RecordingsPart({ teamId, config, change }: PartProps) {
  const { search, withoutTests, savedFilter } = readRecordings(config).value
  const playlists = useQuery(playlistsQuery(teamId))
  const options = playlists.data?.map(({ short_id, name }) => ({ value: short_id, label: name || 'Untitled' }))
  const { from = '-7d', order = 'start_time', direction } = search.filters
  return (
    <>
      <Choice
        label="Only from the playlist"
        none="All recordings"
        value={search.playlist}
        options={options}
        failed={playlists.isError}
        onChange={(collectionId) => change({ collectionId })}
      />
      <Choice
        label="Filters of the playlist"
        none="None, those below"
        hint="They replace the time and the filters here."
        value={savedFilter}
        options={options}
        failed={playlists.isError}
        onChange={(savedFilterId) => change({ savedFilterId })}
      />
      {savedFilter === undefined && (
        <>
          <Time value={from} change={change} />
          <TestAccounts value={withoutTests} change={change} />
          <Filters teamId={teamId} first={search.properties ?? []} types={['event']} onChange={(next) => change({ widgetFilters: toWidgetFilters(next) })} />
        </>
      )}
      <Order
        value={order}
        descending={direction !== 'asc'}
        change={change}
        options={[
          { value: 'start_time', label: 'Start' },
          { value: 'activity_score', label: 'Activity' },
          { value: 'duration', label: 'Length' },
          { value: 'click_count', label: 'Clicks' },
          { value: 'console_error_count', label: 'Errors in the console' },
        ]}
      />
      <Limit value={search.limit ?? 10} change={change} />
    </>
  )
}

function IssuesPart({ teamId, config, change }: PartProps) {
  const { query, limit, withoutTests } = readIssues(config).value
  const { options } = useAssignees()
  return (
    <>
      <Field label="Status">
        <Select
          value={query.status ?? 'all'}
          options={[...Object.entries(STATUS_LABELS).map(([value, label]) => ({ value, label })), { value: 'all', label: 'All' }]}
          onChange={(status) => change({ status })}
        />
      </Field>
      <Choice
        label="Assignee"
        none="Anybody or nobody"
        value={query.assignee === null ? undefined : String(query.assignee)}
        options={options}
        failed={false}
        onChange={(id) => change({ assignee: id === undefined ? undefined : { type: 'user', id: Number(id) } })}
      />
      <Time value={query.date_range.date_from ?? '-7d'} change={change} />
      <TestAccounts value={withoutTests} change={change} />
      <Filters teamId={teamId} first={query.filters} types={['event']} onChange={(next) => change({ widgetFilters: toWidgetFilters(next) })} />
      <Order
        value={query.order_by}
        descending={!query.ascending}
        change={change}
        options={[
          { value: 'occurrences', label: 'Exceptions' },
          { value: 'users', label: 'Users' },
          { value: 'sessions', label: 'Sessions' },
          { value: 'severity', label: 'Severity' },
          { value: 'last_seen', label: 'Last seen' },
          { value: 'first_seen', label: 'First seen' },
        ]}
      />
      <Limit value={limit} change={change} />
    </>
  )
}

function EventsPart({ teamId, config, change }: PartProps) {
  const { filters, limit, withoutTests } = readEvents(config).value
  return (
    <>
      <Field label="Event">
        <EventPicker
          teamId={teamId}
          onlyEvents
          aria-label="Event"
          value={{ type: 'event', event: filters.event }}
          onChange={(entity) => entity.type === 'event' && change({ eventName: entity.event ?? undefined })}
        />
      </Field>
      <Time value={filters.range.date_from ?? '-24h'} change={change} />
      <Filters
        teamId={teamId}
        first={filters.properties}
        types={['event', 'person']}
        onChange={(next) => change({ properties: next.length > 0 ? next : undefined, widgetFilters: undefined })}
      />
      <TestAccounts value={withoutTests} change={change} />
      <Limit value={limit} change={change} />
    </>
  )
}

function ExperimentsPart({ config, change }: PartProps) {
  const { status = 'all', created_by_id, order = '-created_at', limit = 10 } = readExperiments(config).value
  const { options } = useAssignees()
  return (
    <>
      <Field label="Status">
        <Select
          value={status}
          options={[
            { value: 'all', label: 'All' },
            { value: 'draft', label: 'Draft' },
            { value: 'running', label: 'Running' },
            { value: 'paused', label: 'Paused' },
            { value: 'stopped', label: 'Stopped' },
          ]}
          onChange={(next) => change({ status: next })}
        />
      </Field>
      <Choice
        label="Made by"
        none="Anybody"
        value={created_by_id === undefined ? undefined : String(created_by_id)}
        options={options}
        failed={false}
        onChange={(id) => change({ createdBy: id === undefined ? undefined : Number(id) })}
      />
      <Order
        value={order.replace('-', '')}
        descending={order.startsWith('-')}
        change={change}
        options={[
          { value: 'created_at', label: 'Created' },
          { value: 'start_date', label: 'Started' },
          { value: 'name', label: 'Name' },
        ]}
      />
      <Limit value={limit} change={change} />
    </>
  )
}

function ExperimentPart({ teamId, config, change }: PartProps) {
  const id = readExperimentResults(config).value
  const experiments = useQuery(experimentsQuery(teamId, { archived: false }))
  return (
    <Wide>
      <Choice
        label="Experiment"
        value={id === undefined ? undefined : String(id)}
        options={experiments.data?.results.map((one) => ({ value: String(one.id), label: one.name, description: one.feature_flag_key }))}
        failed={experiments.isError}
        onChange={(next) => change({ experimentId: next === undefined ? undefined : Number(next) })}
      />
    </Wide>
  )
}

function SurveyPart({ teamId, config, change }: PartProps) {
  const { id, from, limit } = readSurvey(config).value
  const surveys = useQuery(surveysQuery(teamId, '', false))
  return (
    <>
      <Wide>
        <Choice
          label="Survey"
          value={id}
          options={surveys.data?.map((survey) => ({ value: survey.id, label: survey.name }))}
          failed={surveys.isError}
          onChange={(surveyId) => change({ surveyId })}
        />
      </Wide>
      <Time value={from ?? 'all'} extra={[{ value: 'all', label: 'All of it' }]} change={(next) => change((next.dateRange as Config).date_from === 'all' ? { dateRange: undefined } : next)} />
      <Limit value={limit} change={change} />
    </>
  )
}

function LogsPart({ teamId, config, change }: PartProps) {
  const { filter, limit, wrap, isLocal, savedView } = readLogs(config).value
  const views = useQuery(viewsQuery(teamId))
  const services = useQuery(servicesQuery(teamId, { dateRange: { date_from: '-7d', date_to: null } }))
  return (
    <>
      <Wide>
        <Choice
          label="Saved view"
          none="None, the filters below"
          hint="Its filters and its time replace those here."
          value={savedView}
          options={views.data?.results.map(({ short_id, name }) => ({ value: short_id, label: name }))}
          failed={views.isError}
          onChange={(savedViewId) => change({ savedViewId })}
        />
      </Wide>
      {savedView === undefined && (
        <>
          <Field label="Levels">
            <MultiCombobox
              placeholder="All"
              aria-label="Levels"
              values={filter.severityLevels ?? []}
              options={LEVELS.map((level) => ({ value: level, label: level }))}
              onChange={(severityLevels) => change({ severityLevels })}
            />
          </Field>
          <Field label="Services">
            <MultiCombobox
              placeholder="All"
              aria-label="Services"
              allowCustom
              values={filter.serviceNames ?? []}
              options={(services.data?.results ?? []).filter(({ value }) => value !== '').map(({ value }) => ({ value, label: value }))}
              loading={services.isPending}
              onChange={(serviceNames) => change({ serviceNames })}
            />
          </Field>
          <Time value={filter.dateRange.date_from ?? '-1h'} change={change} />
        </>
      )}
      <Field label="First">
        <Select
          value={filter.orderBy ?? 'latest'}
          options={[
            { value: 'latest', label: 'The newest' },
            { value: 'earliest', label: 'The oldest' },
          ]}
          onChange={(orderBy) => change({ orderBy })}
        />
      </Field>
      <Limit value={limit} change={change} all={[10, 25, 50, 100, 200]} />
      <Field label="Times in">
        <Select
          value={isLocal ? 'local' : 'UTC'}
          options={[
            { value: 'UTC', label: 'UTC' },
            { value: 'local', label: 'The time zone of the reader' },
          ]}
          onChange={(timezone) => change({ timezone })}
        />
      </Field>
      <Wide>
        <Switch label="Show long lines in full" checked={wrap} onChange={(wrapLines) => change({ wrapLines })} />
      </Wide>
    </>
  )
}

interface Kind {
  description: string
  /** The part of the app that it is about. */
  product: string
  read: (config: Config) => Settings<unknown>
  Part: (props: PartProps) => ReactNode
}

const KINDS: Record<string, Kind> = {
  session_replay_list: { description: 'Recordings of sessions', product: 'Session replay', read: readRecordings, Part: RecordingsPart },
  error_tracking_list: { description: 'Issues of error tracking', product: 'Errors', read: readIssues, Part: IssuesPart },
  activity_events_list: { description: 'Single events with their persons', product: 'Events', read: readEvents, Part: EventsPart },
  experiments_list: { description: 'Experiments and their state', product: 'Experiments', read: readExperiments, Part: ExperimentsPart },
  experiment_results: { description: 'The metrics of one experiment', product: 'Experiments', read: readExperimentResults, Part: ExperimentPart },
  survey_results: { description: 'Numbers and answers of one survey', product: 'Surveys', read: readSurvey, Part: SurveyPart },
  logs_list: { description: 'Lines of the logs', product: 'Logs', read: readLogs, Part: LogsPart },
}

// --- The dialog --------------------------------------------------------------------------------

export interface WidgetDialogProps {
  open: boolean
  onClose: () => void
  widget: TileWidget
  pending: boolean
  error: Error | null
  onSave: (widget: TileWidget) => void
}

const without = (config: Config, keys: ReadonlySet<string>) => Object.fromEntries(Object.entries(config).filter(([key]) => !keys.has(key)))

export function WidgetDialog({ open, onClose, widget, pending, error, onSave }: WidgetDialogProps) {
  const teamId = useTeamId()
  const type = widget.widget_type
  const [config, setConfig] = useState<Config>(widget.config ?? {})
  const kind = KINDS[type]
  if (!kind) return null
  const { Part, read } = kind
  const { unknown } = read(config)
  // Of `dateRange.date_to` the whole range: what is left of it would mean something else.
  const unknownKeys = new Set(unknown.map((name) => name.split('.')[0] ?? name))
  const change: Change = (settings) =>
    setConfig((before) => Object.fromEntries(Object.entries({ ...before, ...settings }).filter(([, value]) => value !== undefined)))
  return (
    <Dialog size="lg" open={open} onOpenChange={(next) => !next && onClose()} title={`Settings of ${widgetOf(widget).name}`}>
      <Form<{ name: string }>
        error={error}
        onSubmit={({ name }) => onSave({ widget_type: type, name: name.trim(), description: widget.description, config })}
      >
        <TextField label="Name" name="name" maxLength={400} defaultValue={widget.name} placeholder={widgetOf({ widget_type: type, name: '' }).name} />
        {unknown.length > 0 && (
          <Banner tone="warning">
            <div className="flex flex-wrap items-center gap-2">
              <span className="flex-1 basis-60">This server cannot apply {unknown.join(', ')}, so the widget shows nothing. The fields here have the usual values instead.</span>
              <Button size="sm" onClick={() => setConfig(without(config, unknownKeys))}>
                Remove {unknown.length === 1 ? 'it' : 'them'}
              </Button>
            </div>
          </Banner>
        )}
        <div key={type} className="grid gap-3 sm:grid-cols-2">
          <Part teamId={teamId} config={config} change={change} />
        </div>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

interface AddWidgetsDialogProps {
  onClose: () => void
  pending: boolean
  error: Error | null
  onSave: (widgets: TileWidget[]) => void
}

/** Puts one or several lists on a dashboard. What they show is set on each of them later. */
export function AddWidgetsDialog({ onClose, pending, error, onSave }: AddWidgetsDialogProps) {
  const [product, setProduct] = useState<string | null>(null)
  const [chosen, setChosen] = useState<readonly string[]>([])
  const all = Object.entries(KINDS)
  const products = [...new Set(all.map(([, kind]) => kind.product))]
  const chip = (label: string, value: string | null) => (
    <button
      key={label}
      type="button"
      aria-pressed={product === value}
      onClick={() => setProduct(value)}
      className="h-7 rounded-full border border-control px-3 text-xs font-medium hover:bg-sunken aria-pressed:border-accent aria-pressed:bg-accent-soft aria-pressed:text-accent"
    >
      {label}
    </button>
  )
  return (
    <Dialog open size="lg" onOpenChange={(next) => !next && onClose()} title="Add widgets" description="Lists from other parts of the app, next to your insights.">
      <div className="flex flex-col gap-4">
        {error && <Banner tone="danger">{error.message}</Banner>}
        <div role="group" aria-label="Part of the app" className="flex flex-wrap gap-1.5">
          {chip('All', null)}
          {products.map((name) => chip(name, name))}
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          {all
            .filter(([, kind]) => product === null || kind.product === product)
            .map(([type, kind]) => {
              const { name } = widgetOf({ widget_type: type, name: '' })
              const isChosen = chosen.includes(type)
              return (
                <button
                  key={type}
                  type="button"
                  role="checkbox"
                  aria-checked={isChosen}
                  aria-label={name}
                  onClick={() => setChosen(isChosen ? chosen.filter((other) => other !== type) : [...chosen, type])}
                  className="flex flex-col gap-1 rounded-lg border border-line bg-surface p-3 text-left transition-colors hover:border-accent aria-checked:border-accent aria-checked:bg-accent-soft"
                >
                  <span className="text-xs text-muted">{kind.product}</span>
                  <span className="font-medium">{name}</span>
                  <span className="text-muted">{kind.description}</span>
                </button>
              )
            })}
        </div>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={chosen.length === 0}
            loading={pending}
            onClick={() => onSave(chosen.map((widget_type) => ({ widget_type, name: '', description: '', config: {} })))}
          >
            {chosen.length > 1 ? `Add ${chosen.length} widgets` : 'Add widget'}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
