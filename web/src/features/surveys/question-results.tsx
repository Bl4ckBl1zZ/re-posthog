import { useQuery } from '@tanstack/react-query'
import { ExternalLink, ThumbsDown, ThumbsUp } from 'lucide-react'
import { useMemo, useState } from 'react'

import { type QueryNode, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { BarChart, TimeSeriesChart, type TrendResult } from '@/charts'
import { AppLink } from '@/components/app-link'
import { Button } from '@/components/button'
import { Popover } from '@/components/popover'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { newInsightLink } from '@/features/insights/links'
import { ValueIcon } from '@/components/value-icon'
import { countryNameOf } from '@/components/value-icons'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber, plural } from '@/lib/format'

import { type AnswerFilter, OWN_ANSWER, type QuestionStats, responsesQuery, type ResultFilter, type SurveyResponse } from './api'
import { isChoice, type Question, QUESTION_TYPES, ratingsOf, type Survey } from './model'
import { CopyKey } from './results-filters'

const OWN_LABEL = 'Own answer'
const NAMES: Record<string, string> = { [OWN_ANSWER]: OWN_LABEL, 'link clicked': 'Link clicked' }
/** Colours of the bars of a net promoter score. */
const GROUPS = [
  { key: 'detractors', label: 'Detractors (0 to 6)', color: 'var(--color-danger)', class: 'bg-danger' },
  { key: 'passives', label: 'Passives (7 to 8)', color: 'var(--color-warning)', class: 'bg-warning' },
  { key: 'promoters', label: 'Promoters (9 to 10)', color: 'var(--color-success)', class: 'bg-success' },
] as const
const groupOf = (rating: number) => GROUPS[rating >= 9 ? 2 : rating >= 7 ? 1 : 0]

/** The answers in the order of the question, also those that nobody gave. `breakdown_value` is the answer as filters take it. */
export function toBars({ distribution, question_type: type, nps }: QuestionStats, question?: Question): TrendResult[] {
  const known = !question ? [] : type === 'rating' ? ratingsOf(question).map(String) : (question.choices ?? []).slice(0, question.hasOpenChoice ? -1 : undefined)
  const others = Object.keys(distribution).filter((answer) => !known.includes(answer))
  const bars = [...known, ...others].map((answer) => ({ answer, count: distribution[answer] ?? 0 }))
  if (type !== 'rating') bars.sort((a, b) => b.count - a.count)
  return bars.map(({ answer, count }) => ({
    label: NAMES[answer] ?? answer,
    breakdown_value: answer,
    count,
    aggregated_value: count,
    data: [],
    days: [],
    order: 0,
    // The name, as charts otherwise show the value.
    look: { label: NAMES[answer] ?? answer, ...(nps && { color: groupOf(Number(answer)).color }) },
  }))
}

interface QuestionResultProps {
  survey: Survey
  question: Question
  index: number
  /** Missing if the server knows nothing about it, such as before the first answer. */
  stats: QuestionStats | undefined
  /** Responses that got here or not. The others skipped the question. */
  responses: number
  filter: ResultFilter
  /** The filter on this question, if there is one. */
  chosen: AnswerFilter | undefined
  onChoose: (filter: AnswerFilter | null) => void
}

/** What people answered to one question, with its kind and the number of answers above it. */
export function QuestionResult({ survey, question, index, stats, responses, filter, chosen, onChoose }: QuestionResultProps) {
  const count = stats?.response_count ?? 0
  const skipped = Math.max(0, responses - count)
  const kind = QUESTION_TYPES.find(({ value }) => value === question.type)?.label ?? question.type
  const facts = [
    question.type === 'rating' && question.scale === 2 ? 'Thumbs up or down' : question.type === 'rating' ? `${kind}, ${ratingsOf(question)[0]} to ${ratingsOf(question).at(-1)}` : kind,
    count > 0 && plural(count, 'answer'),
    skipped > 0 && `${formatNumber(skipped)} skipped`,
  ].filter((fact) => fact !== false)
  return (
    <section aria-label={question.question} className="flex flex-col gap-3 border-b border-line pb-6">
      <header className="flex flex-col gap-1">
        <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
          {facts.map((fact) => (
            <span key={fact}>{fact}</span>
          ))}
          {question.id !== undefined && <CopyKey id={question.id} />}
        </p>
        <h2 className="text-lg font-semibold wrap-anywhere">
          {index + 1}. {question.question}
        </h2>
      </header>
      {!stats || count === 0 ? (
        <p className="rounded-lg border border-dashed border-line px-4 py-8 text-center text-muted">Nobody has answered this question yet.</p>
      ) : question.type === 'open' ? (
        <OpenAnswers survey={survey} stats={stats} filter={filter} />
      ) : question.type === 'rating' && question.scale === 2 ? (
        <Thumbs stats={stats} />
      ) : (
        <Chart survey={survey} question={question} index={index} stats={stats} filter={filter} chosen={chosen} onChoose={onChoose} />
      )}
    </section>
  )
}

function Thumbs({ stats: { distribution } }: { stats: QuestionStats }) {
  const [up, down] = [distribution['1'] ?? 0, distribution['2'] ?? 0]
  const sides = [
    { label: 'Positive', count: up, icon: <ThumbsUp size={18} aria-hidden />, text: 'text-success', bar: 'bg-success' },
    { label: 'Negative', count: down, icon: <ThumbsDown size={18} aria-hidden />, text: 'text-warning', bar: 'bg-warning' },
  ]
  return (
    <dl className="flex flex-wrap gap-3">
      {sides.map(({ label, count, icon, text, bar }) => {
        const share = up + down === 0 ? 0 : (count / (up + down)) * 100
        return (
          <div key={label} className="min-w-40 flex-1 rounded-lg border border-line bg-surface p-4">
            <dt className="flex items-center gap-2 text-xs text-muted">
              <span className={text}>{icon}</span>
              {label}
            </dt>
            <dd className="mt-1">
              <span className="text-2xl font-semibold tabular-nums">{share.toFixed(1)}%</span> <span className="text-muted">({formatNumber(count)})</span>
              <span aria-hidden className="mt-3 block h-1.5 overflow-hidden rounded-full bg-sunken">
                <span className={cx('block h-full rounded-full', bar)} style={{ width: `${share}%` }} />
              </span>
            </dd>
          </div>
        )
      })}
    </dl>
  )
}

interface ChartProps extends Omit<QuestionResultProps, 'stats' | 'responses'> {
  stats: QuestionStats
}

/** Bars, which filter all results by their answer when they are clicked. */
function Chart({ survey, question, index, stats, filter, chosen, onChoose }: ChartProps) {
  const { nps, average } = stats
  const isRating = question.type === 'rating'
  const id = question.id ?? ''
  const only = chosen?.operator === 'exact' ? [chosen.value ?? []].flat().map(String) : []
  const picked = only.length === 1 ? only[0] : undefined
  const bars = useMemo(() => toBars(stats, question), [stats, question])
  const missing = isRating ? bars.filter(({ count }) => count === 0).map(({ label }) => label) : []
  const pick = (answer: string) => onChoose(answer === picked ? null : { question_id: id, operator: 'exact', value: [answer] })
  return (
    <>
      <div className="flex flex-col gap-1">
        <div className="max-h-150 overflow-y-auto rounded-lg border border-line bg-surface p-4">
          <BarChart
            title={question.question}
            results={bars}
            legend={false}
            orientation={isRating ? 'vertical' : 'horizontal'}
            {...(isRating && { height: 200 })}
            {...(question.type !== 'link' && id !== '' && { onPointClick: ({ result }) => pick(String(result.breakdown_value)) })}
          />
        </div>
        {isRating && (question.lowerBoundLabel || question.upperBoundLabel) && (
          <p className="flex justify-between gap-4 px-4 text-xs text-muted">
            <span>{question.lowerBoundLabel}</span>
            <span>{question.upperBoundLabel}</span>
          </p>
        )}
        {question.type !== 'link' && (
          <p className="text-center text-xs text-muted">
            {picked === undefined ? (
              `Click a ${isRating ? 'rating' : 'choice'} to see only the responses with it.`
            ) : (
              <>
                Only responses with “{NAMES[picked] ?? picked}” are shown.{' '}
                <button type="button" className="rounded-sm text-accent hover:underline" onClick={() => onChoose(null)}>
                  Clear filter
                </button>
              </>
            )}
          </p>
        )}
        {missing.length > 0 && picked === undefined && <p className="text-center text-xs text-muted">Nobody chose {missing.join(', ')}.</p>}
      </div>
      {nps && <Score nps={nps} />}
      {isRating && !nps && average !== null && (
        <p>
          Average <strong className="font-semibold">{average.toFixed(1)}</strong> <span className="text-muted">of {ratingsOf(question).at(-1)}</span>
        </p>
      )}
      {isRating && id !== '' && <OverTime survey={survey} question={question} index={index} isScore={nps !== null} filter={filter} />}
      {isChoice(question) && question.hasOpenChoice && (stats.distribution[OWN_ANSWER] ?? 0) > 0 && (
        <OwnAnswers survey={survey} question={question} count={stats.distribution[OWN_ANSWER] ?? 0} filter={filter} />
      )}
    </>
  )
}

function Score({ nps }: { nps: NonNullable<QuestionStats['nps']> }) {
  const total = nps.promoters + nps.passives + nps.detractors
  return (
    <div className="flex flex-col gap-2">
      <dl className="flex flex-col-reverse">
        <dt className="text-muted">Net promoter score: the share of promoters without the share of detractors</dt>
        <dd className="text-4xl font-semibold tabular-nums">{nps.score}</dd>
      </dl>
      <StackedBar parts={GROUPS.map(({ key, label, class: color }) => ({ label, count: nps[key], color }))} total={total} />
    </div>
  )
}

/** Shares of a whole, with their numbers below. */
export function StackedBar({ parts, total }: { parts: { label: string; count: number; color: string }[]; total: number }) {
  if (total === 0) return null
  const share = (count: number) => (count / total) * 100
  return (
    <div className="flex flex-col gap-2">
      <div aria-hidden className="flex h-3 gap-px overflow-hidden rounded-full bg-sunken">
        {parts.map(({ label, count, color }) => count > 0 && <span key={label} className={color} style={{ width: `${share(count)}%` }} />)}
      </div>
      <dl className="flex flex-wrap gap-x-5 gap-y-1 text-xs">
        {parts.map(({ label, count, color }) => (
          <div key={label} className="flex items-center gap-1.5">
            <dt className="flex items-center gap-1.5 text-muted">
              <span aria-hidden className={cx('size-2 rounded-full', color)} />
              {label}
            </dt>
            <dd className="tabular-nums">
              {formatNumber(count)} ({share(count).toFixed(1)}%)
            </dd>
          </div>
        ))}
      </dl>
    </div>
  )
}

const INTERVALS = [
  { value: 'day', label: 'day' },
  { value: 'week', label: 'week' },
  { value: 'month', label: 'month' },
] as const
type Step = (typeof INTERVALS)[number]['value']

const DAY = 86_400_000
/** So that a chart has some points, but not hundreds. */
function stepOf(from: string): Step {
  const days = (Date.now() - Date.parse(from)) / DAY
  return days > 180 ? 'month' : days > 45 ? 'week' : 'day'
}

const LETTERS = 'ABCDEFGHIJK'

/** The score or the average in each period. A query with one series for each group of answers, and a formula over them. */
export function trendOf({ survey, question, index, isScore, filter }: OverTimeProps, interval: Step, compare: boolean): QueryNode {
  const ratings = ratingsOf(question)
  const groups = isScore
    ? [
        { name: 'Promoters', ratings: ratings.filter((rating) => rating >= 9) },
        { name: 'Passives', ratings: ratings.filter((rating) => rating === 7 || rating === 8) },
        { name: 'Detractors', ratings: ratings.filter((rating) => rating <= 6) },
      ]
    : ratings.map((rating) => ({ name: `Rating ${rating}`, ratings: [rating] }))
  const all = groups.map((_, place) => LETTERS[place]).join(' + ')
  const answer = `getSurveyResponse(${index}, '${(question.id ?? '').replaceAll(/['\\]/g, '')}')`
  return {
    kind: 'TrendsQuery',
    interval,
    dateRange: {
      date_from: filter.date_from !== null && filter.date_from !== 'all' ? filter.date_from : (survey.start_date ?? survey.created_at).slice(0, 10),
      date_to: filter.date_to ?? survey.end_date?.slice(0, 10) ?? null,
    },
    series: groups.map(({ name, ratings: wanted }) => ({
      kind: 'EventsNode',
      event: 'survey sent',
      custom_name: name,
      properties: [{ type: 'hogql', key: `${answer} IN (${wanted.map((rating) => `'${rating}'`).join(', ')})` }],
    })),
    properties: [{ type: 'event', key: '$survey_id', operator: 'exact', value: [survey.id] }, ...(filter.properties ?? [])],
    trendsFilter: {
      display: isScore ? 'ActionsBar' : 'ActionsLineGraph',
      formulaNodes: [
        {
          custom_name: isScore ? 'Net promoter score' : 'Average rating',
          formula: isScore ? `(A - C) / (${all}) * 100` : `(${ratings.map((rating, place) => `${rating} * ${LETTERS[place]}`).join(' + ')}) / (${all})`,
        },
      ],
    },
    ...(compare && { compareFilter: { compare: true } }),
  }
}

interface OverTimeProps {
  survey: Survey
  question: Question
  index: number
  isScore: boolean
  filter: ResultFilter
}

function OverTime(props: OverTimeProps) {
  const [open, setOpen] = useState(false)
  return (
    <details className="rounded-lg border border-line bg-surface" onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="cursor-pointer px-4 py-2 font-medium">{props.isScore ? 'Score over time' : 'Average over time'}</summary>
      {/* Only asked for when somebody wants to see it. */}
      {open && <Trend {...props} />}
    </details>
  )
}

function Trend(props: OverTimeProps) {
  const { team } = useCurrentProject()
  const { survey, question, isScore } = props
  const [step, setStep] = useState<Step>(() => stepOf(survey.start_date ?? survey.created_at))
  const [compare, setCompare] = useState(false)
  const query = trendOf(props, step, compare)
  const run = useQueryRun<TrendResult[]>(team.id, { query })
  const title = isScore ? 'Net promoter score over time' : 'Average rating over time'
  return (
    <div className="flex flex-col gap-3 border-t border-line p-4">
      <div className="flex flex-wrap items-center gap-3">
        <span className="flex items-center gap-2 text-muted">
          by <Select inline aria-label="Period" options={INTERVALS} value={step} onChange={setStep} />
        </span>
        <Switch label="Compare with the time before" checked={compare} onChange={setCompare} />
        <span className="flex-1" />
        <AppLink href={newInsightLink(team.id, query, { name: `${title}: ${question.question}` })} className="inline-flex items-center gap-1.5 rounded-sm text-accent hover:underline">
          <ExternalLink size={14} aria-hidden />
          Open as new insight
        </AppLink>
      </div>
      <QueryView run={run} minHeight="15rem">
        {({ results }) => (
          <TimeSeriesChart title={title} results={results} interval={step} timezone={team.timezone} height={240} display={isScore ? 'bar' : 'line'} />
        )}
      </QueryView>
    </div>
  )
}

const FIRST = 24
const MORE = 100
/** As many as the server gives at once. */
const MOST = 500

/** The latest answers as texts, with who gave them. */
function OpenAnswers({ survey, stats, filter }: { survey: Survey; stats: QuestionStats; filter: ResultFilter }) {
  return <AnswerList survey={survey} filter={filter} id={stats.question_id} count={stats.response_count} textOf={(answer) => [answer].flat().join(', ')} />
}

/** What people typed next to the choices. */
function OwnAnswers({ survey, question, count, filter }: { survey: Survey; question: Question; count: number; filter: ResultFilter }) {
  const id = question.id ?? ''
  const known = question.choices ?? []
  // Another filter on this question stays, as both must fit.
  const own: ResultFilter = { ...filter, answers: [...(filter.answers ?? []), { question_id: id, operator: 'exact', value: [OWN_ANSWER] }] }
  return (
    <div className="flex flex-col gap-2">
      <h3 className="text-xs font-semibold text-muted">Own answers</h3>
      <AnswerList survey={survey} filter={own} id={id} count={count} textOf={(answer) => [answer].flat().filter((one) => !known.includes(one)).join(', ')} />
    </div>
  )
}

interface AnswerListProps {
  survey: Survey
  filter: ResultFilter
  /** Of the question. */
  id: string
  count: number
  textOf: (answer: string | string[]) => string
}

function AnswerList({ survey, filter, id, count, textOf }: AnswerListProps) {
  const { team } = useCurrentProject()
  const [limit, setLimit] = useState(FIRST)
  const answers = useQuery({
    ...responsesQuery(team.id, survey.id, { ...filter, question_id: id, limit }),
    placeholderData: (before) => before,
  })
  if (answers.error) return <ErrorState error={answers.error} onRetry={() => void answers.refetch()} />
  if (!answers.data) return <LoadingState label="Loading answers…" />
  const { results, has_more: hasMore } = answers.data
  return (
    <div className="flex flex-col gap-2">
      <ul className="grid max-h-130 gap-2 overflow-y-auto rounded-lg border border-line bg-surface p-2 md:grid-cols-2">
        {results.map((response) => (
          <li key={response.uuid} className="min-w-0">
            <AnswerCard response={response} text={textOf(response.answers[0]?.answer ?? '')} />
          </li>
        ))}
      </ul>
      <p className="flex flex-wrap items-center gap-3 text-xs text-muted">
        {hasMore ? `The latest ${formatNumber(results.length)} of ${formatNumber(count)}` : 'All answers'}
        {hasMore && limit < MOST && (
          <Button size="sm" loading={answers.isPlaceholderData} onClick={() => setLimit((now) => Math.min(MOST, now === FIRST ? MORE : now + MORE))}>
            Show more
          </Button>
        )}
      </p>
    </div>
  )
}

/** Longer ones are cut, and open when they are clicked. */
const LONG = 160

function AnswerCard({ response, text }: { response: SurveyResponse; text: string }) {
  const { team } = useCurrentProject()
  const country = response.extra.geoip_country_code
  const from = (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
      <span className="min-w-0 flex-1">
        <PersonName person={{ distinctId: response.distinct_id, id: response.person_id }} />
      </span>
      {country && <ValueIcon kind="country" value={country} label={response.extra.geoip_country_name ?? countryNameOf(country)} />}
      {response.session_id !== null && <RecordingButton sessionId={response.session_id} at={response.submitted_at} />}
      <span className="tabular-nums">{formatDateTime(response.submitted_at, team.timezone)}</span>
    </div>
  )
  return (
    <div className="flex h-full flex-col justify-between gap-2 rounded-md bg-sunken px-3 py-2">
      {text.length > LONG ? (
        <Popover
          label="Whole answer"
          trigger={
            <button type="button" className="line-clamp-2 rounded-sm text-left wrap-anywhere hover:underline">
              {text}
            </button>
          }
        >
          <p className="max-h-80 max-w-md overflow-y-auto p-3 leading-relaxed wrap-anywhere whitespace-pre-wrap">{text}</p>
        </Popover>
      ) : (
        <p className="wrap-anywhere whitespace-pre-wrap">{text}</p>
      )}
      {from}
    </div>
  )
}
