import { CircleStop, CornerDownRight } from 'lucide-react'

import { cx } from '@/lib/cx'

import { answersOf, type Draft, hasIntro, type Question, type Target } from './model'

/** Where a question leads: names of the answers, or none for all, with the place of the next one. */
function waysOf(questions: readonly Question[], index: number): { answers: string[]; target: number | 'end' }[] {
  const question = questions[index]
  const next = index + 1 < questions.length ? index + 1 : 'end'
  const branching = question?.branching
  if (!question || !branching || branching.type === 'next_question') return [{ answers: [], target: next }]
  if (branching.type === 'end') return [{ answers: [], target: 'end' }]
  if (branching.type === 'specific_question') return [{ answers: [], target: branching.index }]
  const placeOf = (target: Target | undefined) => (target === undefined || target === 'next_question' ? next : target)
  const ways = new Map<number | 'end', string[]>()
  for (const [key, name] of answersOf(question)) {
    const target = placeOf(branching.responseValues[key])
    ways.set(target, [...(ways.get(target) ?? []), name])
  }
  return [...ways].map(([target, answers]) => ({ target, answers: ways.size === 1 ? [] : answers }))
}

/** Questions that no way leads to. */
export function unreachable(questions: readonly Question[]): number[] {
  const seen = new Set<number>()
  const visit = (index: number) => {
    if (seen.has(index) || index >= questions.length) return
    seen.add(index)
    for (const { target } of waysOf(questions, index)) if (target !== 'end') visit(target)
  }
  visit(0)
  return questions.flatMap((_, index) => (seen.has(index) ? [] : [index]))
}

/** All questions from the first to the end, with where each answer leads. */
export function SurveyFlow({ draft, onSelect }: { draft: Pick<Draft, 'questions' | 'appearance'>; onSelect: (index: number) => void }) {
  const { questions, appearance } = draft
  const lost = unreachable(questions)
  const nameOf = (target: number | 'end') => (target === 'end' ? 'The end' : `${target + 1}. ${questions[target]?.question || 'New question'}`)
  const step = 'max-w-md rounded-md border px-3 py-2'
  return (
    <ol aria-label="Flow of the survey" className="flex flex-col gap-1">
      {hasIntro(appearance) && <li className={cx(step, 'border-dashed border-line text-muted')}>Intro</li>}
      {questions.map((question, index) => (
        <li key={index} className="flex flex-col gap-1">
          <button
            type="button"
            onClick={() => onSelect(index)}
            className={cx(step, 'bg-surface text-left font-medium wrap-anywhere hover:border-control', lost.includes(index) ? 'border-warning' : 'border-line')}
          >
            {nameOf(index)}
            {lost.includes(index) && <span className="block text-xs font-normal text-warning">Nothing leads here</span>}
          </button>
          <ul className="flex flex-col gap-0.5 pl-4 text-xs">
            {waysOf(questions, index).map(({ answers, target }) => (
              <li key={String(target)} className="flex items-start gap-1.5">
                <CornerDownRight size={14} className="shrink-0 text-muted" aria-hidden />
                <span className="min-w-0 wrap-anywhere">
                  {answers.length > 0 && <span className="text-muted">{answers.join(', ')}: </span>}
                  {nameOf(target)}
                </span>
              </li>
            ))}
          </ul>
        </li>
      ))}
      <li className={cx(step, 'flex items-center gap-2 border-dashed border-line text-muted')}>
        <CircleStop size={14} aria-hidden />
        {appearance.displayThankYouMessage === false ? 'The end' : 'The end, with thanks'}
      </li>
    </ol>
  )
}
