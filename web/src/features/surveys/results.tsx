import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { Archive, ArchiveRestore, Download } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { BarChart, TimeSeriesChart, type TrendResult } from '@/charts'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { formatDateTime, formatNumber, plural } from '@/lib/format'

import {
  archiveResponse,
  exportUrl,
  type QuestionStats,
  responsesQuery,
  type ResultFilter,
  statsQuery,
  type SurveyResponse,
  type SurveyStats,
  surveysKey,
} from './api'
import { answersOf, type Question, ratingsOf, type Survey } from './model'

interface ResultsProps {
  survey: Survey
  filter: ResultFilter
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

export function Results({ survey, filter }: ResultsProps) {
  const { team } = useCurrentProject()
  const stats = useQuery({ ...statsQuery(team.id, survey.id, filter), placeholderData: keepPreviousData })
  const series = useMemo(() => toSeries(stats.data?.days ?? []), [stats.data])
  if (stats.error) return <ErrorState error={stats.error} onRetry={() => void stats.refetch()} />
  if (!stats.data) return <LoadingState label="Loading results…" />
  const { stats: events, rates, per_question_stats: questions } = stats.data
  if (series.length === 0) {
    return (
      <EmptyState title="No results yet">
        {survey.start_date === null
          ? 'Launch the survey to get responses.'
          : 'Views and responses are here a few seconds after they happen.'}
      </EmptyState>
    )
  }
  const count = (name: keyof typeof events) => formatNumber(events[name].total_count)
  return (
    <div className="flex flex-col gap-4">
      <dl className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Tile label="Shown">{count('survey shown')}</Tile>
        <Tile label="Responses">{count('survey sent')}</Tile>
        <Tile label="Response rate">{rates.response_rate}%</Tile>
        <Tile label="Dismissed">{count('survey dismissed')}</Tile>
      </dl>
      <Panel title="By day">
        <TimeSeriesChart title="Survey events by day" results={series} interval="day" timezone={team.timezone} height={220} />
      </Panel>
      {questions.map((question) => (
        <Panel
          key={question.question_index}
          title={`${question.question_index + 1}. ${question.question_text}`}
          actions={<span className="text-muted">{plural(question.response_count, 'answer')}</span>}
        >
          {question.response_count === 0 ? (
            <p className="text-muted">No answers yet.</p>
          ) : question.question_type === 'open' ? (
            <LatestAnswers survey={survey} filter={filter} question={question} />
          ) : (
            <QuestionResult stats={question} question={survey.questions?.[question.question_index]} />
          )}
        </Panel>
      ))}
    </div>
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

/** The answers in the order of the question, also those that nobody gave. */
export function toBars({ distribution, question_type: type }: QuestionStats, question?: Question): TrendResult[] {
  const known = !question ? [] : type === 'rating' ? ratingsOf(question).map(String) : (question.choices ?? [])
  const others = Object.keys(distribution).filter((answer) => !known.includes(answer))
  const names: Record<string, string> = { '<other>': 'Own answer', 'link clicked': 'Link clicked' }
  const bars = [...known, ...others].map((answer) => ({ answer, count: distribution[answer] ?? 0 }))
  if (type !== 'rating') bars.sort((a, b) => b.count - a.count)
  return bars.map(({ answer, count }) => ({
    label: names[answer] ?? answer,
    breakdown_value: names[answer] ?? answer,
    count,
    aggregated_value: count,
    data: [],
    days: [],
    order: 0,
  }))
}

function QuestionResult({ stats, question }: { stats: QuestionStats; question: Question | undefined }) {
  const { nps, average } = stats
  const isRating = stats.question_type === 'rating'
  const bars = useMemo(() => toBars(stats, question), [stats, question])
  return (
    <div className="flex flex-col gap-4">
      {nps && (
        <dl className="grid grid-cols-2 gap-4 sm:grid-cols-4">
          <Tile label="Net promoter score">{nps.score}</Tile>
          <Tile label="Promoters (9 to 10)">{formatNumber(nps.promoters)}</Tile>
          <Tile label="Passives (7 to 8)">{formatNumber(nps.passives)}</Tile>
          <Tile label="Detractors (0 to 6)">{formatNumber(nps.detractors)}</Tile>
        </dl>
      )}
      {isRating && average !== null && (
        <p>
          Average <strong className="font-semibold">{average.toFixed(1)}</strong>
          {question && question.scale !== 2 && <span className="text-muted"> of {answersOf(question).at(-1)?.[1].split(' to ').at(-1)}</span>}
        </p>
      )}
      <BarChart
        title={stats.question_text}
        results={bars}
        legend={false}
        orientation={isRating ? 'vertical' : 'horizontal'}
        {...(isRating && { height: 200 })}
      />
    </div>
  )
}

function LatestAnswers({ survey, filter, question }: ResultsProps & { question: QuestionStats }) {
  const { team } = useCurrentProject()
  const answers = useQuery(
    responsesQuery(team.id, survey.id, {
      ...filter,
      question_id: question.question_id,
      exclude_archived: true,
      limit: 5,
    }),
  )
  if (answers.error) return <ErrorState error={answers.error} onRetry={() => void answers.refetch()} />
  if (!answers.data) return <LoadingState label="Loading answers…" />
  return (
    <ul className="flex flex-col gap-2">
      {answers.data.results.map((response) => (
        <li key={response.uuid} className="rounded-md bg-sunken px-3 py-2">
          <p className="wrap-anywhere whitespace-pre-wrap">{response.answers[0]?.answer}</p>
          <p className="mt-1 text-xs text-muted">{formatDateTime(response.submitted_at, team.timezone)}</p>
        </li>
      ))}
    </ul>
  )
}

const STEP = 100
const MOST = 500

export function Responses({ survey, filter }: ResultsProps) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const [limit, setLimit] = useState(STEP)
  const [showArchived, setShowArchived] = useState(false)
  const responses = useQuery({
    ...responsesQuery(team.id, survey.id, { ...filter, limit, exclude_archived: !showArchived }),
    placeholderData: keepPreviousData,
  })
  const archive = useMutation({
    mutationFn: ({ uuid, archived }: SurveyResponse) => archiveResponse(team.id, survey.id, uuid, !archived),
    onSuccess: async (_, { archived }) => {
      await queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
      toast.success(archived ? 'Response counts again' : 'Response left out of the results')
    },
    onError: (error: Error) => toast.error('This did not work', error.message),
  })
  const columns: Column<SurveyResponse>[] = [
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      cell: (row) => (
        <span className="flex flex-wrap items-center gap-1.5 tabular-nums">
          {formatDateTime(row.submitted_at, team.timezone)}
          {!row.completed && <Badge>Not finished</Badge>}
          {row.archived && <Badge tone="warning">Left out</Badge>}
        </span>
      ),
    },
    { id: 'person', header: 'Distinct ID', cell: (row) => <span className="font-mono text-xs wrap-anywhere">{row.distinct_id}</span>, belowOnPhone: true },
    ...(survey.questions ?? []).map((question, index): Column<SurveyResponse> => ({
      id: `question ${index}`,
      header: question.question,
      belowOnPhone: true,
      cell: (row) => {
        const answer = row.answers.find((item) => item.question_index === index)?.answer
        return <span className="wrap-anywhere whitespace-pre-wrap">{Array.isArray(answer) ? answer.join(', ') : (answer ?? '–')}</span>
      },
    })),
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
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Switch label="Show responses that are left out" checked={showArchived} onChange={setShowArchived} />
        <Button
          icon={<Download size={14} aria-hidden />}
          onClick={() => {
            const link = document.createElement('a')
            link.href = exportUrl(team.id, survey.id, filter)
            link.download = ''
            link.click()
          }}
        >
          Export CSV
        </Button>
      </div>
      <DataTable
        label="Responses"
        columns={columns}
        rows={responses.data?.results}
        rowKey={(row) => row.uuid}
        error={responses.error}
        onRetry={() => void responses.refetch()}
        empty={<EmptyState title="No responses">There are none in this time.</EmptyState>}
        more={{
          hasMore: responses.data?.has_more === true && limit < MOST,
          isLoading: responses.isPlaceholderData,
          error: null,
          load: () => setLimit((now) => now + STEP),
        }}
      />
      {responses.data?.has_more === true && limit >= MOST && (
        <p className="text-muted">These are the newest {MOST}. Export the others as CSV.</p>
      )}
    </div>
  )
}
