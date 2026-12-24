import { keepPreviousData, queryOptions, useQuery } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Sparkline } from '@/charts'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { cx } from '@/lib/cx'
import { formatNumber, plural } from '@/lib/format'

import { droppedQuery, environmentQuery, type EnvironmentSettings, type FilterTrial, tryEventFilter } from './api'
import { AskDialog } from './ask-dialog'
import {
  conditionsOf,
  type FilterForm,
  type FilterMode,
  type FilterNode,
  isPassed,
  MAX_CONDITIONS,
  MAX_DEPTH,
  modeToSave,
  problemOf,
  pruned,
  readForm,
  type TestCase,
  toSettings,
  toText,
} from './event-filter'
import { FilterEditor } from './event-filter-editor'
import { useEnvironmentSave } from './save'
import { Segmented } from './segmented'

const DAYS = 30
/** So long after the last key the events are counted again. */
const PAUSE = 600

const MODES: Record<FilterMode, { label: string; title: string; about: string; frame: string }> = {
  disabled: { label: 'Disabled', title: 'Filter is disabled', about: 'All events are stored.', frame: 'border-line' },
  dry_run: {
    label: 'Dry run',
    title: 'Filter is in dry run',
    about: 'All events are stored. The numbers below say what the filter would drop. Use this to check it before it goes live.',
    frame: 'border-warning',
  },
  live: { label: 'Live', title: 'Filter is active', about: 'Events that fit are dropped when they arrive.', frame: 'border-success' },
}
const MODE_OPTIONS = (Object.keys(MODES) as FilterMode[]).map((value) => ({ value, label: MODES[value].label }))

const trialQuery = (teamId: number, filter: FilterNode | null) =>
  queryOptions({
    queryKey: ['event-filter-trial', teamId, filter],
    // Not asked while there is no filter.
    queryFn: ({ signal }) => tryEventFilter(teamId, filter as FilterNode, signal),
    enabled: filter !== null,
    staleTime: 60_000,
  })

export function EventFilterPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  return (
    <>
      <PageHeader title="Event ingestion filtering" description="Drop events when they arrive, by their name or distinct ID." />
      {settings.isPending && <LoadingState />}
      {settings.isError && !settings.data && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && <FilterPage key={team.id} environment={settings.data} disabled={!isProjectAdmin} />}
    </>
  )
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

function FilterPage({ environment, disabled }: { environment: EnvironmentSettings; disabled: boolean }) {
  const saved = readForm(environment.settings)
  const { save } = useEnvironmentSave({ message: 'Event filter saved', quiet: true })
  const [edited, setEdited] = useState<FilterForm | null>(null)
  const [marks, setMarks] = useState(false)
  const [isAsked, setIsAsked] = useState(false)
  const [showsText, setShowsText] = useState(false)
  const form = edited ?? saved
  const edit = (next: Partial<FilterForm>) => setEdited({ ...form, ...next })
  const isDirty = edited !== null && !same(edited, saved)
  const problem = problemOf(form)
  const failing = form.tests.filter((test) => !isPassed(form.tree, test)).length
  const filter = problem === undefined ? pruned(form.tree) : null

  const send = () => {
    const next = { ...form, mode: modeToSave(form) }
    save.mutate(
      { settings: toSettings(next) },
      {
        onSuccess: () => {
          setEdited(null)
          setIsAsked(false)
          setMarks(false)
          if (next.mode !== form.mode) toast.error('The filter is in dry run', 'Not all test cases pass, so it did not go live.')
        },
      },
    )
  }
  const submit = () => {
    if (problem !== undefined) return setMarks(true)
    // Whatever becomes live from now on loses events, which nothing brings back.
    const loses = modeToSave(form) === 'live' && !(saved.mode === 'live' && same(pruned(form.tree), pruned(saved.tree)))
    if (!loses) return send()
    save.reset()
    setIsAsked(true)
  }

  return (
    <div className="flex flex-col gap-4">
      <UnsavedGuard when={isDirty} />
      {disabled && <Banner>Only administrators can change the filter.</Banner>}
      <Banner>
        <p>
          This is the cheapest way to get rid of events that nobody needs: they are gone before anything else looks at them. Destinations do
          not get them, and they are in no chart. Nothing brings them back.
        </p>
      </Banner>
      <section
        aria-label="State of the filter"
        className={cx('flex flex-wrap items-center justify-between gap-3 rounded-md border bg-surface p-3', MODES[form.mode].frame)}
      >
        <div className="min-w-0 flex-1 basis-64">
          <h2 className="font-semibold">{MODES[form.mode].title}</h2>
          <p className="text-muted">{MODES[form.mode].about}</p>
          {form.mode !== saved.mode && <p className="mt-1 text-xs text-muted">Counts once you have saved it.</p>}
          {form.mode === 'live' && failing > 0 && <p className="mt-1 text-xs text-danger">Test cases fail, so it will be saved as a dry run</p>}
        </div>
        <Segmented
          label="State"
          options={MODE_OPTIONS}
          value={form.mode}
          onChange={(mode) => edit({ mode })}
          disabled={disabled ? ['disabled', 'dry_run', 'live'] : failing > 0 ? ['live'] : []}
        />
      </section>

      <Numbers filter={filter} isLive={saved.mode === 'live'} />

      <section aria-labelledby="filter-title" className="flex flex-col gap-2">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1 basis-64">
            <h2 id="filter-title" className="font-semibold">
              Drop events matching
            </h2>
            <p className="max-w-3xl text-muted">
              Drag conditions and groups to change their order, or to move them to another group. At most {MAX_CONDITIONS} conditions and{' '}
              {MAX_DEPTH} levels. Groups without conditions are left out when you save.
            </p>
          </div>
          <Button size="sm" onClick={() => setShowsText(true)}>
            Show as text
          </Button>
        </div>
        <FilterEditor tree={form.tree} onChange={(tree) => edit({ tree })} disabled={disabled} marks={marks} />
        {marks && problem !== undefined && <Banner tone="danger">{problem}.</Banner>}
      </section>
      <Dialog open={showsText} onOpenChange={setShowsText} title="Filter as text" description="Events that fit this are dropped.">
        <pre className="max-h-96 overflow-auto rounded-md border border-line bg-sunken p-3 font-mono text-xs whitespace-pre-wrap">
          {conditionsOf(form.tree).length === 0 ? '(no conditions)' : toText(form.tree)}
        </pre>
      </Dialog>

      <hr className="border-line" />
      <TestCases form={form} failing={failing} onChange={(tests) => edit({ tests })} disabled={disabled} />
      <hr className="border-line" />

      {failing > 0 && form.mode === 'live' && (
        <Banner tone="warning">
          Some test cases fail. The filter cannot go live until all of them pass. You can save it, but as a dry run.
        </Banner>
      )}
      {save.error && !isAsked && <Banner tone="danger">{save.error.message}</Banner>}
      {!disabled && (
        <div>
          <Button variant="primary" onClick={submit} loading={save.isPending} disabledReason={isDirty || save.isPending ? undefined : 'No changes to save'}>
            Save
          </Button>
        </div>
      )}
      {isAsked && filter && <AskLive filter={filter} wasLive={saved.mode === 'live'} onClose={() => setIsAsked(false)} onConfirm={send} pending={save.isPending} error={save.error} />}
    </div>
  )
}

/** A moment after the last change. */
function useSettled<T>(value: T): T {
  const [settled, setSettled] = useState(value)
  const text = JSON.stringify(value)
  useEffect(() => {
    const timer = setTimeout(() => setSettled(JSON.parse(text) as T), PAUSE)
    return () => clearTimeout(timer)
  }, [text])
  return settled
}

const share = ({ total, dropped }: FilterTrial) => {
  if (total === 0) return '0%'
  const percent = (dropped / total) * 100
  return percent > 0 && percent < 0.1 ? 'under 0.1%' : `${formatNumber(Math.round(percent * 10) / 10)}%`
}

function Tile({ title, about, children }: { title: string; about: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="min-w-0 flex-1 basis-64 rounded-md border border-line bg-surface p-3">
      <h3 className="font-semibold">{title}</h3>
      <p className="mb-2 text-xs text-muted">{about}</p>
      {children}
    </section>
  )
}

function Numbers({ filter, isLive }: { filter: FilterNode | null; isLive: boolean }) {
  const { team } = useCurrentProject()
  const dropped = useQuery(droppedQuery(team.id, DAYS))
  const settled = useSettled(filter)
  const trial = useQuery({ ...trialQuery(team.id, settled), placeholderData: keepPreviousData })
  return (
    <div className="flex flex-wrap gap-3">
      <Tile title="Dropped" about={`Events that the filter has dropped in the last ${DAYS} days`}>
        {dropped.data ? (
          <div className="flex items-end justify-between gap-3">
            <span className="text-2xl font-semibold tabular-nums">{formatNumber(dropped.data.count)}</span>
            <Sparkline title="Dropped events, by day" data={dropped.data.per_day} width={160} height={32} incomplete />
          </div>
        ) : (
          <p className="text-muted">{dropped.error ? dropped.error.message : 'Loading…'}</p>
        )}
      </Tile>
      <Tile
        title="Would be dropped"
        about={`Of the events of the last 24 hours, with the filter as it stands below${isLive ? '. Those that it dropped already are not in here' : ''}`}
      >
        {filter === null ? (
          <p className="text-muted">Finish the conditions to see a number.</p>
        ) : trial.error ? (
          <p className="text-danger">{trial.error.message}</p>
        ) : trial.data ? (
          <TrialNumbers trial={trial.data} isOld={trial.isPlaceholderData || settled === null || !same(settled, filter)} />
        ) : (
          <p className="text-muted">Counting…</p>
        )}
      </Tile>
    </div>
  )
}

function TrialNumbers({ trial, isOld = false }: { trial: FilterTrial; isOld?: boolean }) {
  return (
    <div className={cx('flex flex-col gap-2', isOld && 'opacity-50')} aria-busy={isOld}>
      <p>
        <span className="text-2xl font-semibold tabular-nums">{formatNumber(trial.dropped)}</span>{' '}
        <span className="text-muted">
          of {plural(trial.total, 'event')} ({share(trial)})
        </span>
      </p>
      {trial.events.length > 0 && (
        <ul aria-label="Names of these events" className="flex flex-col gap-0.5 text-xs">
          {trial.events.map(({ event, total, dropped }) => (
            <li key={event} className="flex justify-between gap-3">
              <span className="min-w-0 truncate font-mono" title={event}>
                {event}
              </span>
              <span className="shrink-0 text-muted tabular-nums">
                {formatNumber(dropped)} of {formatNumber(total)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

interface AskLiveProps {
  filter: FilterNode
  wasLive: boolean
  onClose: () => void
  onConfirm: () => void
  pending: boolean
  error: Error | null
}

/** Says what it costs before events are lost. */
function AskLive({ filter, wasLive, onClose, onConfirm, pending, error }: AskLiveProps) {
  const { team } = useCurrentProject()
  const trial = useQuery(trialQuery(team.id, filter))
  const isAll = trial.data !== undefined && trial.data.total > 0 && trial.data.dropped === trial.data.total
  return (
    <AskDialog
      open
      onClose={onClose}
      title={wasLive ? 'Change what is dropped?' : 'Turn the filter on?'}
      confirmLabel="Drop these events"
      onConfirm={onConfirm}
      pending={pending}
      waiting={trial.isPending}
      error={error}
    >
      <div className="flex flex-col gap-3">
        <p>From now on, events that fit the filter are dropped when they arrive. They are gone for good, also if you turn the filter off later.</p>
        {trial.isPending && <p className="text-muted">Counting the events of the last 24 hours…</p>}
        {trial.error && (
          <Banner tone="warning">
            <p>It is not known how many events this would drop: {trial.error.message}</p>
            <Button size="sm" onClick={() => void trial.refetch()}>
              Count again
            </Button>
          </Banner>
        )}
        {trial.data && (
          <>
            <p>In the last 24 hours it would have dropped:</p>
            <TrialNumbers trial={trial.data} />
            {isAll && <Banner tone="danger">These are all events that arrived.</Banner>}
            {wasLive && <p className="text-xs text-muted">Events that the filter dropped before this change are not in the numbers.</p>}
          </>
        )}
      </div>
    </AskDialog>
  )
}

const EXPECTED = [
  { value: 'drop', label: 'Should drop' },
  { value: 'ingest', label: 'Should ingest' },
] as const

interface TestCasesProps {
  form: FilterForm
  failing: number
  onChange: (tests: TestCase[]) => void
  disabled: boolean
}

function TestCases({ form: { tree, tests }, failing, onChange, disabled }: TestCasesProps) {
  return (
    <section aria-labelledby="tests-title" className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-3">
        <h2 id="tests-title" className="font-semibold">
          Test cases
        </h2>
        {tests.length > 0 && (
          <Badge tone={failing === 0 ? 'success' : 'danger'}>
            {failing === 0 ? (tests.length === 1 ? 'The test passes' : `All ${tests.length} tests pass`) : `${failing} of ${tests.length} failing`}
          </Badge>
        )}
      </div>
      <p className="max-w-3xl text-muted">
        Add events to check your filter with. Each says whether it should be dropped or stored. The filter cannot go live until all of them pass.
      </p>
      {tests.length > 0 && (
        <ul aria-label="Test cases" className="flex flex-col gap-2">
          {tests.map((test, index) => {
            const passes = isPassed(tree, test)
            const edit = (next: Partial<TestCase>) => onChange(tests.with(index, { ...test, ...next }))
            return (
              <li key={index} className={cx('rounded-md border bg-surface p-3', passes ? 'border-line' : 'border-danger')}>
                <div className="mb-2 flex items-center gap-2">
                  <Select inline aria-label="What should happen" options={EXPECTED} value={test.expected_result} onChange={(expected_result) => edit({ expected_result })} disabled={disabled} />
                  <Badge tone={passes ? 'success' : 'danger'}>
                    {passes ? 'Pass' : `Fail (would ${test.expected_result === 'drop' ? 'ingest' : 'drop'})`}
                  </Badge>
                  {!disabled && (
                    <span className="ml-auto">
                      <IconButton
                        size="sm"
                        label={`Remove test case ${index + 1}`}
                        icon={<Trash2 size={14} aria-hidden />}
                        onClick={() => onChange(tests.toSpliced(index, 1))}
                      />
                    </span>
                  )}
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <TextField mono label="Event" placeholder="$pageview" value={test.event_name} onValueChange={(event_name) => edit({ event_name })} disabled={disabled} />
                  <TextField mono label="Distinct ID" placeholder="user-123" value={test.distinct_id} onValueChange={(distinct_id) => edit({ distinct_id })} disabled={disabled} />
                </div>
              </li>
            )
          })}
        </ul>
      )}
      {!disabled && (
        <div>
          <Button
            size="sm"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => onChange([...tests, { event_name: '', distinct_id: '', expected_result: 'drop' }])}
          >
            Add test case
          </Button>
        </div>
      )}
    </section>
  )
}
