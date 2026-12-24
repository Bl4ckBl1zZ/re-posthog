import { ArrowDown, ArrowUp, ClipboardPaste, Copy, GripVertical, Plus, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { CountField } from './count-field'
import {
  answersOf,
  type Branching,
  canSkipSubmit,
  isChoice,
  lengthOf,
  moveQuestion,
  newQuestion,
  type Question,
  QUESTION_TYPES,
  readChoices,
  removeQuestion,
  type Target,
  withLength,
} from './model'

interface QuestionsEditorProps {
  questions: Question[]
  onChange: (questions: Question[]) => void
  /** The open question. Null if something else is edited. */
  selected: number | null
  onSelect: (index: number) => void
}

export function QuestionsEditor({ questions, onChange, selected, onSelect }: QuestionsEditorProps) {
  /** By the grip: the row that moves, and the one below the pointer. */
  const [drag, setDrag] = useState<{ from: number; over: number } | null>(null)
  const move = (from: number, to: number) => {
    onChange(moveQuestion(questions, from, to))
    onSelect(to)
  }
  const add = (type: Question['type']) => {
    onChange([...questions, newQuestion(type)])
    onSelect(questions.length)
  }
  return (
    <div className="flex flex-col gap-3">
      <ol className="flex flex-col gap-3">
        {questions.map((question, index) => {
          const isOpen = index === selected
          const number = index + 1
          return (
            <li
              key={index}
              onDragOver={(event) => {
                if (!drag) return
                event.preventDefault()
                if (drag.over !== index) setDrag({ ...drag, over: index })
              }}
              onDrop={(event) => {
                if (!drag) return
                event.preventDefault()
                if (drag.from !== index) move(drag.from, index)
                setDrag(null)
              }}
              className={cx(
                'rounded-md border',
                isOpen ? 'border-accent' : 'border-line',
                drag?.from === index && 'opacity-50',
                drag && drag.over === index && drag.from !== index && 'outline-2 outline-accent',
              )}
            >
              <div className="flex items-center gap-1 py-2 pr-3 pl-1.5">
                {questions.length > 1 && (
                  <span
                    aria-hidden
                    draggable
                    title="Drag to move"
                    onDragStart={(event) => {
                      event.dataTransfer.effectAllowed = 'move'
                      setDrag({ from: index, over: index })
                    }}
                    onDragEnd={() => setDrag(null)}
                    className="flex h-7 cursor-grab items-center text-muted"
                  >
                    <GripVertical size={14} />
                  </span>
                )}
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
                  label={`Duplicate question ${number}`}
                  icon={<Copy size={14} aria-hidden />}
                  onClick={() => {
                    // Answers belong to the id, and branches to the place, so the copy has neither.
                    const { id: _, branching: __, ...copy } = question
                    onChange([...questions, copy])
                    onSelect(questions.length)
                  }}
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
        <Menu trigger={<Button icon={<Plus size={14} aria-hidden />}>Add question</Button>}>
          {QUESTION_TYPES.map(({ value, label }) => (
            <MenuItem key={value} onSelect={() => add(value)}>
              {label}
            </MenuItem>
          ))}
        </Menu>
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
          label="Text of the button"
          placeholder="Submit"
          value={question.buttonText ?? ''}
          onValueChange={(buttonText) => edit({ buttonText })}
        />
      </div>
      <TextField label="Question" value={question.question} onValueChange={(text) => edit({ question: text })} />
      <Field label="Description" hint="Optional">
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
      {question.type === 'open' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <CountField
            label="Shortest answer, in characters"
            value={lengthOf(question, 'min_length')}
            onChange={(length) => onChange(withLength(question, 'min_length', length))}
          />
          <CountField
            label="Longest answer, in characters"
            value={lengthOf(question, 'max_length')}
            onChange={(length) => onChange(withLength(question, 'max_length', length))}
          />
        </div>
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
      {canSkipSubmit(question) && (
        <Switch
          label="Send as soon as an answer is chosen"
          hint="There is no button then."
          checked={question.skipSubmitButton ?? false}
          onChange={(skipSubmitButton) => edit({ skipSubmitButton })}
        />
      )}
      <Switch label="Optional" checked={question.optional ?? false} onChange={(optional) => edit({ optional })} />
      <BranchingEditor questions={questions} index={index} onChange={(branching) => edit({ branching })} />
    </div>
  )
}

function ChoicesEditor({ question, onChange }: { question: Question; onChange: (question: Question) => void }) {
  const [pasting, setPasting] = useState(false)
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
      <div className="flex flex-wrap gap-1">
        <Button
          size="sm"
          variant="ghost"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => onChange({ ...question, choices: [...choices, ''], ...translations((all) => [...all, '']) })}
        >
          Add choice
        </Button>
        <Button size="sm" variant="ghost" icon={<ClipboardPaste size={14} aria-hidden />} onClick={() => setPasting(true)}>
          Paste a list
        </Button>
      </div>
      <PasteDialog
        open={pasting}
        onClose={() => setPasting(false)}
        onPaste={(text) => {
          const filled = choices.filter((choice) => choice !== '')
          // The last one stays last if people can write an own answer there.
          const last = question.hasOpenChoice ? filled.slice(-1) : []
          const first = filled.slice(0, filled.length - last.length)
          const added = readChoices(text, filled)
          // Their places change, and translations and branches go by the place.
          const isSame = first.length + last.length === choices.length && last.length === 0
          onChange({
            ...question,
            choices: [...first, ...added, ...last],
            ...(isSame
              ? translations((all) => [...all, ...added.map(() => '')])
              : { ...translations(() => [...first, ...added, ...last].map(() => '')), ...(question.branching?.type === 'response_based' && { branching: null }) }),
          })
          setPasting(false)
          toast.success(`${plural(added.length, 'choice')} added`)
        }}
      />
      <Switch
        label="People can write their own answer in the last choice"
        checked={question.hasOpenChoice ?? false}
        // Whoever writes an own answer needs the button.
        onChange={(hasOpenChoice) => onChange({ ...question, hasOpenChoice, ...(hasOpenChoice && question.skipSubmitButton && { skipSubmitButton: false }) })}
      />
      <Switch
        label="Shuffle the choices"
        checked={question.shuffleOptions ?? false}
        onChange={(shuffleOptions) => onChange({ ...question, shuffleOptions })}
      />
    </fieldset>
  )
}

function PasteDialog({ open, onClose, onPaste }: { open: boolean; onClose: () => void; onPaste: (text: string) => void }) {
  const [text, setText] = useState('')
  const found = readChoices(text)
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Paste a list of choices" description="Each line becomes one choice. Bullets and numbers in front of them go away.">
      <div className="flex flex-col gap-3">
        <Field label="Choices" hint={found.length > 0 ? `${plural(found.length, 'choice')} found` : 'One for each line'}>
          <TextArea rows={8} autoFocus value={text} onChange={(event) => setText(event.target.value)} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={found.length === 0}
            onClick={() => {
              onPaste(text)
              setText('')
            }}
          >
            Add choices
          </Button>
        </DialogActions>
      </div>
    </Dialog>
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
