import { ArrowDown, ArrowUp, Plus, Trash2, X } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { cx } from '@/lib/cx'

import {
  answersOf,
  type Branching,
  isChoice,
  moveQuestion,
  newQuestion,
  type Question,
  QUESTION_TYPES,
  removeQuestion,
  type Target,
} from './model'

interface QuestionsEditorProps {
  questions: Question[]
  onChange: (questions: Question[]) => void
  /** The open question. */
  selected: number
  onSelect: (index: number) => void
}

export function QuestionsEditor({ questions, onChange, selected, onSelect }: QuestionsEditorProps) {
  const move = (from: number, to: number) => {
    onChange(moveQuestion(questions, from, to))
    onSelect(to)
  }
  return (
    <div className="flex flex-col gap-3">
      <ol className="flex flex-col gap-3">
        {questions.map((question, index) => {
          const isOpen = index === selected
          const number = index + 1
          return (
            <li key={index} className={cx('rounded-md border', isOpen ? 'border-accent' : 'border-line')}>
              <div className="flex items-center gap-1 px-3 py-2">
                <button
                  type="button"
                  aria-expanded={isOpen}
                  onClick={() => onSelect(index)}
                  className="min-w-0 flex-1 truncate rounded-sm text-left font-medium"
                >
                  {number}. {question.question || 'New question'}
                </button>
                <IconButton
                  size="sm"
                  label={`Move question ${number} up`}
                  icon={<ArrowUp size={14} aria-hidden />}
                  disabled={index === 0}
                  onClick={() => move(index, index - 1)}
                />
                <IconButton
                  size="sm"
                  label={`Move question ${number} down`}
                  icon={<ArrowDown size={14} aria-hidden />}
                  disabled={index === questions.length - 1}
                  onClick={() => move(index, index + 1)}
                />
                <IconButton
                  size="sm"
                  label={`Remove question ${number}`}
                  icon={<Trash2 size={14} aria-hidden />}
                  disabled={questions.length === 1}
                  onClick={() => {
                    onChange(removeQuestion(questions, index))
                    onSelect(Math.max(0, index - 1))
                  }}
                />
              </div>
              {isOpen && (
                <div className="border-t border-line p-3">
                  <QuestionFields
                    questions={questions}
                    index={index}
                    onChange={(next) => onChange(questions.with(index, next))}
                  />
                </div>
              )}
            </li>
          )
        })}
      </ol>
      <div>
        <Button
          icon={<Plus size={14} aria-hidden />}
          onClick={() => {
            onChange([...questions, newQuestion('open')])
            onSelect(questions.length)
          }}
        >
          Add question
        </Button>
      </div>
    </div>
  )
}

interface QuestionFieldsProps {
  questions: Question[]
  index: number
  onChange: (question: Question) => void
}

const SCALES = { number: [5, 7, 10], emoji: [2, 3, 5] }
const SCALE_NAMES: Record<number, string> = { 2: 'Thumbs up or down', 3: '1 to 3', 5: '1 to 5', 7: '1 to 7', 10: '0 to 10' }

function QuestionFields({ questions, index, onChange }: QuestionFieldsProps) {
  const question = questions[index]!
  const edit = (change: Partial<Question>) => onChange({ ...question, ...change })
  const display = question.display ?? 'number'
  // Answers of another form have other branches.
  const branchesBy = question.branching?.type === 'response_based' ? { branching: null } : {}
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Type">
          <Select
            options={QUESTION_TYPES}
            value={question.type}
            onChange={(type) => onChange({ ...newQuestion(type, question) })}
          />
        </Field>
        <TextField
          label="Button"
          placeholder="Submit"
          value={question.buttonText ?? ''}
          onValueChange={(buttonText) => edit({ buttonText })}
        />
      </div>
      <TextField label="Question" value={question.question} onValueChange={(text) => edit({ question: text })} />
      <Field label="Description">
        <TextArea
          rows={2}
          value={question.description ?? ''}
          onChange={(event) => edit({ description: event.target.value })}
        />
      </Field>
      {question.type === 'link' && (
        <TextField
          label="Link"
          hint="Starts with https:// or mailto:. Leave it empty for a notice."
          value={question.link ?? ''}
          onValueChange={(link) => edit({ link })}
        />
      )}
      {question.type === 'rating' && (
        <>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="Shown as">
              <Select
                options={[
                  { value: 'number', label: 'Numbers' },
                  { value: 'emoji', label: 'Faces' },
                ]}
                value={display}
                onChange={(next) => {
                  const scale = SCALES[next].includes(question.scale ?? 5) ? (question.scale ?? 5) : 5
                  edit({ display: next, scale, ...(scale !== question.scale && branchesBy) })
                }}
              />
            </Field>
            <Field label="Scale">
              <Select
                options={SCALES[display].map((scale) => ({ value: String(scale), label: SCALE_NAMES[scale] ?? '' }))}
                value={String(question.scale ?? 5)}
                onChange={(scale) => edit({ scale: Number(scale), ...branchesBy })}
              />
            </Field>
            <TextField
              label="Label of the lowest"
              value={question.lowerBoundLabel ?? ''}
              onValueChange={(lowerBoundLabel) => edit({ lowerBoundLabel })}
            />
            <TextField
              label="Label of the highest"
              value={question.upperBoundLabel ?? ''}
              onValueChange={(upperBoundLabel) => edit({ upperBoundLabel })}
            />
          </div>
          {question.scale === 10 && (
            <Switch
              label="Net promoter score"
              hint="The results show promoters, passives and detractors."
              checked={question.isNpsQuestion !== false}
              onChange={(isNpsQuestion) => edit({ isNpsQuestion })}
            />
          )}
        </>
      )}
      {isChoice(question) && <ChoicesEditor question={question} onChange={onChange} />}
      <Switch label="Optional" checked={question.optional ?? false} onChange={(optional) => edit({ optional })} />
      <BranchingEditor questions={questions} index={index} onChange={(branching) => edit({ branching })} />
    </div>
  )
}

function ChoicesEditor({ question, onChange }: { question: Question; onChange: (question: Question) => void }) {
  const choices = question.choices ?? []
  const translations = (change: (choices: string[]) => string[]) =>
    question.translations && {
      translations: Object.fromEntries(
        Object.entries(question.translations).map(([code, texts]) => [
          code,
          texts.choices ? { ...texts, choices: change(texts.choices) } : texts,
        ]),
      ),
    }
  const remove = (removed: number) => {
    const { branching } = question
    const kept = (all: string[]) => all.toSpliced(removed, 1)
    onChange({
      ...question,
      choices: kept(choices),
      ...translations(kept),
      // The keys are the places of the choices.
      ...(branching?.type === 'response_based' && {
        branching: {
          ...branching,
          responseValues: Object.fromEntries(
            Object.entries(branching.responseValues).flatMap(([key, target]): [string, Target][] => {
              const place = Number(key)
              return place === removed ? [] : [[String(place > removed ? place - 1 : place), target]]
            }),
          ),
        },
      }),
    })
  }
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1 font-medium">Choices</legend>
      {choices.map((choice, index) => (
        <div key={index} className="flex gap-1.5">
          <Input
            aria-label={`Choice ${index + 1}`}
            value={choice}
            onValueChange={(text) => onChange({ ...question, choices: choices.with(index, text) })}
          />
          <IconButton
            label={`Remove choice ${index + 1}`}
            icon={<X size={14} aria-hidden />}
            disabled={choices.length === 1}
            onClick={() => remove(index)}
          />
        </div>
      ))}
      <div>
        <Button
          size="sm"
          variant="ghost"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => onChange({ ...question, choices: [...choices, ''], ...translations((all) => [...all, '']) })}
        >
          Add choice
        </Button>
      </div>
      <Switch
        label="People can write their own answer in the last choice"
        checked={question.hasOpenChoice ?? false}
        onChange={(hasOpenChoice) => onChange({ ...question, hasOpenChoice })}
      />
      <Switch
        label="Shuffle the choices"
        checked={question.shuffleOptions ?? false}
        onChange={(shuffleOptions) => onChange({ ...question, shuffleOptions })}
      />
    </fieldset>
  )
}

const toText = (target: Target) => String(target)
const toTarget = (text: string): Target => (text === 'end' || text === 'next_question' ? text : Number(text))

interface BranchingEditorProps {
  questions: Question[]
  index: number
  onChange: (branching: Branching | null) => void
}

function BranchingEditor({ questions, index, onChange }: BranchingEditorProps) {
  const question = questions[index]!
  const branching = question.branching ?? { type: 'next_question' }
  const answers = answersOf(question)
  const targets = [
    { value: 'next_question', label: 'Next question' },
    ...questions.flatMap(({ question: text }, place) =>
      place === index ? [] : [{ value: String(place), label: `${place + 1}. ${text || 'New question'}` }],
    ),
    { value: 'end', label: 'End of the survey' },
  ]
  const byAnswer = branching.type === 'response_based'
  const value = byAnswer
    ? 'answer'
    : branching.type === 'specific_question'
      ? String(branching.index)
      : branching.type
  return (
    <div className="flex flex-col gap-3">
      <Field label="Then go to">
        <Select
          options={answers.length > 0 ? [...targets, { value: 'answer', label: 'Depends on the answer' }] : targets}
          value={value}
          onChange={(next) => {
            if (next === 'answer') onChange({ type: 'response_based', responseValues: {} })
            else if (next === 'next_question') onChange(null)
            else if (next === 'end') onChange({ type: 'end' })
            else onChange({ type: 'specific_question', index: Number(next) })
          }}
        />
      </Field>
      {byAnswer && (
        <ul className="flex flex-col gap-2 border-l-2 border-line pl-3">
          {answers.map(([key, name]) => (
            <li key={key}>
              <Field label={`After “${name}”`}>
                <Select
                  options={targets}
                  value={toText(branching.responseValues[key] ?? 'next_question')}
                  onChange={(next) =>
                    onChange({
                      type: 'response_based',
                      responseValues: { ...branching.responseValues, [key]: toTarget(next) },
                    })
                  }
                />
              </Field>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
