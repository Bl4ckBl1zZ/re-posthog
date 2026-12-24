import { useNavigate } from '@tanstack/react-router'
import { Copy, Ellipsis, Filter, LineChart, X } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import { Menu, MenuItem } from '@/components/menu'
import { isComplete } from '@/components/property-filter'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { newInsightLink } from '@/features/insights/links'
import { copyText } from '@/lib/clipboard'

import { type AnswerFilter, OWN_ANSWER, type ResultFilter } from './api'
import { isChoice, type Question, QUESTION_TYPES, ratingsOf, type Survey } from './model'
import type { SurveySearch } from './routes'

/** All that the results are filtered by. Without dates it is everything since the launch. */
export function filterOf({ from, to, filters = [], answers = [], archived = false }: SurveySearch): ResultFilter {
  const properties = filters.filter(isComplete)
  return {
    date_from: from ?? 'all',
    date_to: to ?? null,
    ...(properties.length > 0 && { properties }),
    ...(answers.length > 0 && { answers }),
    ...(archived && { archived }),
  }
}

/** Filters without the one of this question, and with another in its place. */
export function withAnswer(answers: readonly AnswerFilter[] | undefined, id: string, next: AnswerFilter | null): AnswerFilter[] | undefined {
  const all = [...(answers ?? []).filter(({ question_id }) => question_id !== id), ...(next ? [next] : [])]
  return all.length > 0 ? all : undefined
}

export const isFiltered = ({ from, to, filters, answers }: SurveySearch) => [from, to, filters, answers].some((one) => one !== undefined)

export const CLEARED = { from: undefined, to: undefined, filters: undefined, answers: undefined, archived: undefined } satisfies SurveySearch

interface ResultsFiltersProps {
  survey: Survey
  search: SurveySearch
  onChange: (change: SurveySearch) => void
  open: boolean
  onOpenChange: (open: boolean) => void
  /** Buttons at the right. */
  actions?: ReactNode
}

export function ResultsFilters({ survey, search, onChange, open, onOpenChange, actions }: ResultsFiltersProps) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const id = useId()
  const { date_from, date_to } = filterOf(search)
  const count = (search.filters?.length ?? 0) + (search.answers?.length ?? 0)
  const asked = (survey.questions ?? []).filter(({ id: question, type }) => question !== undefined && type !== 'link')
  const openInsight = () => {
    const property = { type: 'event', key: '$survey_id', operator: 'exact', value: [survey.id] }
    const query = {
      kind: 'TrendsQuery',
      dateRange: { date_from: search.from ?? survey.start_date?.slice(0, 10) ?? '-30d', date_to: search.to ?? null },
      series: ['survey sent', 'survey shown', 'survey dismissed'].map((event) => ({ kind: 'EventsNode', event, name: event })),
      properties: [property, ...(search.filters ?? []).filter(isComplete)],
    }
    void navigate({ href: newInsightLink(team.id, query, { name: survey.name }) })
  }
  return (
    <div className="flex flex-col gap-4">
      <div role="group" aria-label="Filters of the results" className="flex flex-wrap items-center gap-2">
        <DateRangePicker
          value={{ date_from, date_to }}
          onChange={({ date_from: from, date_to: to }) => onChange({ from: from === 'all' ? undefined : (from ?? undefined), to: to ?? undefined })}
        />
        <Button icon={<Filter size={14} aria-hidden />} aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => onOpenChange(!open)}>
          Filters
          {count > 0 && <Badge tone="info">{count}</Badge>}
        </Button>
        {(isFiltered(search) || search.archived) && (
          <Button variant="ghost" onClick={() => onChange(CLEARED)}>
            Clear filters
          </Button>
        )}
        <span className="flex-1" />
        {actions}
        <Menu align="end" trigger={<IconButton label="More about the results" icon={<Ellipsis size={16} aria-hidden />} />}>
          <MenuItem icon={<LineChart size={14} aria-hidden />} onSelect={openInsight}>
            View insights
          </MenuItem>
        </Menu>
      </div>
      {open && (
        <section id={id} aria-label="Filters of the survey" className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
          <div className="flex items-center justify-between gap-2">
            <h2 className="font-semibold">Filters</h2>
            <IconButton size="sm" label="Close filters" icon={<X size={14} aria-hidden />} onClick={() => onOpenChange(false)} />
          </div>
          <div className="flex flex-col gap-2">
            <h3 className="text-xs font-semibold text-muted">Properties</h3>
            <FilterBar
              groups={['event_properties', 'person_properties', 'feature_flags', 'cohorts', 'sql']}
              eventNames={['survey sent']}
              filters={search.filters ?? []}
              onChange={(filters) => onChange({ filters: filters.length > 0 ? filters : undefined })}
            />
          </div>
          <Switch label="Show responses that are left out" checked={search.archived ?? false} onChange={(archived) => onChange({ archived: archived || undefined })} />
          {asked.length > 0 && (
            <div className="flex flex-col gap-3">
              <h3 className="text-xs font-semibold text-muted">Answers</h3>
              {asked.map((question, index) => (
                <div key={question.id} className="flex flex-col gap-3">
                  {index > 0 && (
                    <div aria-hidden className="flex items-center gap-2 text-xs text-muted before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
                      and
                    </div>
                  )}
                  <QuestionFilter
                    question={question}
                    filter={search.answers?.find(({ question_id }) => question_id === question.id)}
                    onChange={(next) => onChange({ answers: withAnswer(search.answers, question.id ?? '', next) })}
                  />
                </div>
              ))}
            </div>
          )}
        </section>
      )}
    </div>
  )
}

const OPERATORS = {
  icontains: 'contains',
  not_icontains: 'does not contain',
  exact: 'is',
  is_not: 'is not',
  gte: 'is at least',
  lte: 'is at most',
  regex: 'matches the pattern',
  not_regex: 'does not match the pattern',
  is_set: 'was answered',
  is_not_set: 'was not answered',
}
type Operator = keyof typeof OPERATORS

const BY_TYPE = {
  text: ['icontains', 'not_icontains', 'regex', 'not_regex', 'exact', 'is_not', 'is_set', 'is_not_set'],
  rating: ['exact', 'is_not', 'gte', 'lte', 'is_set', 'is_not_set'],
  choice: ['exact', 'is_not', 'icontains', 'not_icontains', 'regex', 'not_regex', 'is_set', 'is_not_set'],
} satisfies Record<string, Operator[]>

const NO_VALUE: Operator[] = ['is_set', 'is_not_set']

interface QuestionFilterProps {
  question: Question
  filter: AnswerFilter | undefined
  onChange: (filter: AnswerFilter | null) => void
}

/** One condition on the answers to a question. The page only hears of it when it is finished. */
function QuestionFilter({ question, filter, onChange }: QuestionFilterProps) {
  const kind = question.type === 'rating' ? 'rating' : isChoice(question) ? 'choice' : 'text'
  const [chosen, setChosen] = useState<Operator>(BY_TYPE[kind][0]!)
  const operator = (filter?.operator as Operator | undefined) ?? chosen
  const value = [filter?.value ?? []].flat().map(String)
  // From a list of values only where all of them are known.
  const options =
    operator !== 'exact' && operator !== 'is_not' && kind !== 'rating'
      ? []
      : kind === 'rating'
        ? ratingsOf(question).map((rating) => ({ value: String(rating), label: String(rating) }))
        : kind === 'choice'
          ? choicesOf(question)
          : []
  const id = question.id ?? ''
  const send = (next: Operator, values: string[]) => {
    const wanted = values.filter((one) => one !== '')
    if (NO_VALUE.includes(next)) onChange({ question_id: id, operator: next })
    else if (wanted.length > 0) onChange({ question_id: id, operator: next, value: wanted })
    else if (filter) onChange(null)
  }
  const pick = (next: Operator) => {
    setChosen(next)
    // A choice that was picked is still a text to look for, but a text is no choice.
    send(next, value)
  }
  return (
    <div role="group" aria-label={question.question} className="grid items-center gap-x-3 gap-y-2 md:grid-cols-6">
      <div className="min-w-0 md:col-span-3">
        <p className="font-medium wrap-anywhere">{question.question}</p>
        <p className="flex flex-wrap items-center gap-x-3 text-xs text-muted">
          {QUESTION_TYPES.find(({ value: type }) => type === question.type)?.label}
          <CopyKey id={id} />
        </p>
      </div>
      <Select
        aria-label="Condition"
        options={BY_TYPE[kind].map((one) => ({ value: one, label: OPERATORS[one] }))}
        value={operator}
        onChange={pick}
      />
      <div className="flex min-w-0 items-center gap-1 md:col-span-2">
        {NO_VALUE.includes(operator) ? (
          <span className="flex-1" />
        ) : options.length > 0 ? (
          <Combobox aria-label="Answer" options={options} value={value[0] ?? null} onChange={(next) => send(operator, [next])} placeholder="Choose an answer" />
        ) : (
          <TextValue value={value[0] ?? ''} onChange={(text) => send(operator, [text])} />
        )}
        {filter && <IconButton size="sm" label="Remove this filter" icon={<X size={14} aria-hidden />} onClick={() => onChange(null)} />}
      </div>
    </div>
  )
}

function choicesOf({ choices = [], hasOpenChoice = false }: Question) {
  const known = hasOpenChoice ? choices.slice(0, -1) : choices
  return [...known.map((choice) => ({ value: choice, label: choice })), ...(hasOpenChoice ? [{ value: OWN_ANSWER, label: 'Own answer' }] : [])]
}

/** Only counts when it is done: Enter, or leaving the box. */
function TextValue({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const [text, setText] = useState(value)
  const [seen, setSeen] = useState(value)
  if (value !== seen) {
    setSeen(value)
    setText(value)
  }
  const done = () => {
    if (text.trim() !== value) onChange(text.trim())
  }
  return (
    <Input
      aria-label="Answer"
      placeholder="Text to look for"
      value={text}
      onValueChange={setText}
      onBlur={done}
      onKeyDown={(event) => {
        if (event.key === 'Enter') done()
      }}
    />
  )
}

/** The property that has the answers to a question, for insights and SQL. */
export function CopyKey({ id }: { id: string }) {
  return (
    <button
      type="button"
      className="inline-flex items-center gap-1 rounded-sm hover:text-text"
      onClick={() =>
        void copyText(`$survey_response_${id}`).then(
          () => toast.success('Name of the property copied'),
          () => toast.error('Could not copy'),
        )
      }
    >
      <Copy size={12} aria-hidden />
      Copy name of the property
    </button>
  )
}
