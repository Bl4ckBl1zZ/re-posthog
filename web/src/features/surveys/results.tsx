import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { Archive, ArchiveRestore, Download } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { PersonName } from '@/features/persons/person-card'
import { PropertiesTable } from '@/features/persons/properties-table'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { formatDateTime, formatNumber } from '@/lib/format'
import { isBoolean, useStored } from '@/lib/stored'

import { archiveResponse, exportUrl, responsesQuery, statsQuery, type SurveyResponse, type SurveyStats, surveysKey } from './api'
import type { Survey } from './model'
import { QuestionResult, StackedBar } from './question-results'
import { CLEARED, filterOf, isFiltered, ResultsFilters, withAnswer } from './results-filters'
import type { SurveySearch } from './routes'

export { toBars } from './question-results'

interface ResultsProps {
  survey: Survey
  search: SurveySearch
  onChange: (change: SurveySearch) => void
  /** Whether the box with the filters is open. Both tabs share it. */
  open: boolean
  onOpenChange: (open: boolean) => void
}

const DAY = 86_400_000

/** All days from the first to the last, with zeros for those without events. */
export function toSeries(days: SurveyStats['days']): TrendResult[] {
  const [first, last] = [days[0], days.at(-1)]
  if (!first || !last) return []
  const byDay = new Map(days.map((day) => [day.day, day]))
  const all: string[] = []
  for (let time = Date.parse(first.day); time <= Date.parse(last.day); time += DAY) {
    all.push(new Date(time).toISOString().slice(0, 10))
  }
  const kinds = [['shown', 'Shown'], ['sent', 'Responses'], ['dismissed', 'Dismissed']] as const
  return kinds.map(([kind, label], order) => {
    const data = all.map((day) => byDay.get(day)?.[kind] ?? 0)
    return { label, order, days: all, data, count: data.reduce((sum, value) => sum + value, 0) }
  })
}

function useStats(survey: Survey, search: SurveySearch) {
  const { team } = useCurrentProject()
  return useQuery({ ...statsQuery(team.id, survey.id, filterOf(search)), placeholderData: keepPreviousData })
}

/** The numbers of the survey, and what people said to each question. */
export function Results({ survey, search, onChange, open, onOpenChange, onResponses }: ResultsProps & { onResponses: () => void }) {
  const { team } = useCurrentProject()
  const stats = useStats(survey, search)
  const filter = filterOf(search)
  const responses = stats.data?.stats['survey sent'].total_count ?? 0
  return (
    <div className="mx-auto flex w-full max-w-300 flex-col gap-6">
      <ResultsFilters
        survey={survey}
        search={search}
        onChange={onChange}
        open={open}
        onOpenChange={onOpenChange}
        actions={
          <Button icon={<Download size={14} aria-hidden />} {...(responses === 0 && { disabledReason: 'No responses to export yet.' })} onClick={() => download(exportUrl(team.id, survey.id, filter))}>
            Export responses
          </Button>
        }
      />
      {stats.error ? (
        <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />
      ) : !stats.data ? (
        <LoadingState label="Loading results…" />
      ) : (
        <div aria-busy={stats.isPlaceholderData} className={stats.isPlaceholderData ? 'flex flex-col gap-8 opacity-75' : 'flex flex-col gap-8'}>
          <Performance stats={stats.data} isFiltered={search.answers !== undefined} />
          {responses === 0 ? (
            <NoResponses survey={survey} search={search} onClear={() => onChange(CLEARED)} />
          ) : (
            <>
              <div className="flex flex-col gap-6">
                {(survey.questions ?? []).map((question, index) => (
                  <QuestionResult
                    key={question.id ?? index}
                    survey={survey}
                    question={question}
                    index={index}
                    stats={stats.data.per_question_stats.find(({ question_index: place }) => place === index)}
                    responses={responses}
                    filter={filter}
                    chosen={search.answers?.find(({ question_id: id }) => id === question.id)}
                    onChoose={(next) => onChange({ answers: withAnswer(search.answers, question.id ?? '', next) })}
                  />
                ))}
              </div>
              <div>
                <Button variant="ghost" onClick={onResponses}>
                  See all responses
                </Button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  )
}

const download = (address: string) => {
  const link = document.createElement('a')
  link.href = address
  link.download = ''
  link.click()
}

const TIPS = [
  ['One question first', 'Every further question loses some people. Ask the one that matters most.'],
  ['The right moment', 'Ask after something went well, such as a purchase or a finished setup.'],
  ['Say why', 'One sentence about what you do with the answers gets you more of them.'],
] as const

function NoResponses({ survey, search, onClear }: { survey: Survey; search: SurveySearch; onClear: () => void }) {
  if (isFiltered(search)) {
    return (
      <EmptyState title="No responses fit these filters" action={<Button onClick={onClear}>Clear current filters</Button>}>
        Try a longer time, or take a filter away.
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col items-center gap-4">
      <EmptyState title={survey.end_date === null ? 'The survey is live. Nobody has answered yet.' : 'Nobody answered this survey'}>
        {survey.end_date === null && 'Answers are here a few seconds after people give them.'}
      </EmptyState>
      {survey.end_date === null && (
        <ul aria-label="Tips" className="grid w-full max-w-2xl gap-2 md:grid-cols-3">
          {TIPS.map(([title, text]) => (
            <li key={title} className="rounded-lg border border-line p-3">
              <p className="font-medium">{title}</p>
              <p className="mt-1 text-xs text-muted">{text}</p>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

/** How many saw it and answered, as one line of numbers and one bar. */
function Performance({ stats: { stats, rates, days }, isFiltered }: { stats: SurveyStats; isFiltered: boolean }) {
  const { team } = useCurrentProject()
  const [once, setOnce] = useStored('survey-count-once', isBoolean, true)
  const [open, setOpen] = useState(false)
  const series = useMemo(() => toSeries(days), [days])
  const count = (name: keyof typeof stats) => (once ? stats[name].unique_persons : stats[name].total_count)
  const [shown, sent, dismissed] = [count('survey shown'), count('survey sent'), count('survey dismissed')]
  const rate = once ? rates.unique_users_response_rate : rates.response_rate
  const unit = once ? 'different people' : 'times'
  const numbers = [
    { label: 'Shown', value: formatNumber(shown), help: `${formatNumber(shown)} ${unit}` },
    { label: isFiltered ? 'Responses (filtered)' : 'Responses', value: formatNumber(sent), help: once ? 'Different people who answered' : 'All answers, also several of one person' },
    { label: 'Response rate', value: `${formatNumber(rate)}%`, help: `${formatNumber(sent)} of ${formatNumber(shown)}` },
  ]
  return (
    <section aria-label="Performance" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-x-8 gap-y-3">
        <dl className="flex flex-1 flex-wrap items-baseline gap-x-8 gap-y-3">
          {numbers.map(({ label, value, help }) => (
            <div key={label} className="flex items-baseline gap-2">
              <dt className="text-muted">{label}</dt>
              <dd>
                <Tooltip content={help}>
                  <span tabIndex={0} className="rounded-sm text-xl font-semibold tabular-nums">
                    {value}
                  </span>
                </Tooltip>
              </dd>
            </div>
          ))}
        </dl>
        {stats['survey shown'].total_count > 0 && <Switch label="Count each person once" checked={once} onChange={setOnce} />}
      </div>
      <StackedBar
        // Somebody can answer without that it was counted as shown, such as over the API.
        total={Math.max(shown, sent + dismissed)}
        parts={[
          { label: 'Answered', count: sent, color: 'bg-success' },
          { label: 'Dismissed', count: dismissed, color: 'bg-warning' },
          { label: 'Not answered', count: Math.max(0, shown - sent - dismissed), color: 'bg-control' },
        ]}
      />
      {series.length > 0 && (
        <details className="rounded-lg border border-line bg-surface" onToggle={(event) => setOpen(event.currentTarget.open)}>
          <summary className="cursor-pointer px-4 py-2 font-medium">By day</summary>
          {open && (
            <div className="border-t border-line p-4">
              <TimeSeriesChart title="Survey events by day" results={series} interval="day" timezone={team.timezone} height={220} />
            </div>
          )}
        </details>
      )}
    </section>
  )
}

export function Tile({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="rounded-lg border border-line bg-surface px-4 py-3">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="text-2xl font-semibold tabular-nums">{children}</dd>
    </div>
  )
}

// --- Responses -----------------------------------------------------------------------

const STEP = 100
const MOST = 500

/** Each response as a row, which opens to all that is known about it. */
export function Responses({ survey, search, onChange, open, onOpenChange }: ResultsProps) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const [limit, setLimit] = useState(STEP)
  const stats = useStats(survey, search)
  const filter = filterOf(search)
  const responses = useQuery({ ...responsesQuery(team.id, survey.id, { ...filter, limit }), placeholderData: keepPreviousData })
  const archive = useMutation({
    mutationFn: ({ uuid, archived }: SurveyResponse) => archiveResponse(team.id, survey.id, uuid, !archived),
    onSuccess: async (_, { archived }) => {
      await queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
      toast.success(archived ? 'Response counts again' : 'Response left out of the results')
    },
    onError: (error: Error) => toast.error('This did not work', error.message),
  })
  const columns: Column<SurveyResponse>[] = [
    ...(survey.questions ?? [])
      .map((question, index) => ({ question, index }))
      .filter(({ question }) => question.type !== 'link')
      .map(({ question, index }, place): Column<SurveyResponse> => ({
        id: `question ${index}`,
        header: question.question,
        ...(place > 0 && { belowOnPhone: true }),
        cell: (row) => <span className="line-clamp-3 wrap-anywhere">{answerOf(row, index) ?? '–'}</span>,
      })),
    {
      id: 'person',
      header: 'Person',
      belowOnPhone: true,
      cell: (row) => <PersonName person={{ distinctId: row.distinct_id, id: row.person_id }} />,
    },
    {
      id: 'time',
      header: 'Time',
      belowOnPhone: true,
      cell: (row) => (
        <span className="flex flex-wrap items-center gap-1.5 tabular-nums">
          {formatDateTime(row.submitted_at, team.timezone)}
          {!row.completed && <Badge>Not finished</Badge>}
          {row.archived && <Badge tone="warning">Left out</Badge>}
        </span>
      ),
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (row) => (
        <IconButton
          label={row.archived ? 'Count it again' : 'Leave out of the results'}
          icon={row.archived ? <ArchiveRestore size={14} aria-hidden /> : <Archive size={14} aria-hidden />}
          onClick={() => archive.mutate(row)}
        />
      ),
    },
  ]
  return (
    <div className="flex flex-col gap-6">
      <ResultsFilters
        survey={survey}
        search={search}
        onChange={onChange}
        open={open}
        onOpenChange={onOpenChange}
        actions={
          <Button icon={<Download size={14} aria-hidden />} {...(responses.data?.results.length === 0 && { disabledReason: 'No responses to export yet.' })} onClick={() => download(exportUrl(team.id, survey.id, filter))}>
            Export responses
          </Button>
        }
      />
      {stats.data && <Performance stats={stats.data} isFiltered={search.answers !== undefined} />}
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Responses"
          columns={columns}
          rows={responses.data?.results}
          rowKey={(row) => row.uuid}
          error={responses.error}
          onRetry={() => void responses.refetch()}
          expand={(row) => <WholeResponse survey={survey} response={row} />}
          empty={<NoResponses survey={survey} search={search} onClear={() => onChange(CLEARED)} />}
          more={{
            hasMore: responses.data?.has_more === true && limit < MOST,
            isLoading: responses.isPlaceholderData,
            error: null,
            load: () => setLimit((now) => now + STEP),
          }}
        />
      </div>
      {responses.data?.has_more === true && limit >= MOST && (
        <p className="text-muted">These are the newest {MOST}. Choose a time or a filter to see others, or export them all.</p>
      )}
    </div>
  )
}

function answerOf(response: SurveyResponse, index: number): string | undefined {
  const answer = response.answers.find((item) => item.question_index === index)?.answer
  return answer === undefined ? undefined : [answer].flat().join(', ')
}

const EXTRA: Record<string, string> = {
  device_type: '$device_type',
  browser: '$browser',
  os: '$os',
  geoip_country_code: '$geoip_country_code',
  geoip_country_name: '$geoip_country_name',
  geoip_city_name: '$geoip_city_name',
  current_url: '$current_url',
  iteration: '$survey_iteration',
  language: '$survey_language',
}

/** All answers in full, who gave them and where. */
function WholeResponse({ survey, response }: { survey: Survey; response: SurveyResponse }) {
  const known = Object.entries(response.extra).filter(([, value]) => value !== null)
  const properties = Object.fromEntries(known.map(([name, value]) => [EXTRA[name] ?? name, value]))
  return (
    <div className="flex flex-col gap-4 p-4">
      <dl className="flex flex-col gap-3">
        {(survey.questions ?? []).map((question, index) => {
          const answer = answerOf(response, index)
          return (
            <div key={question.id ?? index}>
              <dt className="text-xs text-muted">
                {index + 1}. {question.question}
              </dt>
              <dd className="wrap-anywhere whitespace-pre-wrap">{answer ?? <span className="text-muted">Not answered</span>}</dd>
            </div>
          )
        })}
      </dl>
      <div>
        <RecordingButton sessionId={response.session_id ?? undefined} at={response.submitted_at} />
      </div>
      <PropertiesTable
        label="Properties of the response"
        kind="event"
        embedded
        properties={{
          ...properties,
          distinct_id: response.distinct_id,
          ...(response.session_id !== null && { $session_id: response.session_id }),
          uuid: response.uuid,
        }}
      />
    </div>
  )
}
