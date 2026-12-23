import { X } from 'lucide-react'
import { type CSSProperties, useState } from 'react'

import { Button } from '@/components/button'

import {
  type Appearance,
  DEFAULT_LOOK,
  type Draft,
  isChoice,
  nextStep,
  type Question,
  ratingsOf,
  type Response,
  translated,
  translatedTexts,
} from './model'

type Look = (name: string, fallback?: string) => string

const lookOf =
  (appearance: Appearance): Look =>
  (name, fallback = (DEFAULT_LOOK as Record<string, string>)[name] ?? '') => {
    const value = appearance[name]
    return typeof value === 'string' && value !== '' ? value : fallback
  }

/** Black or white, whichever can be read on a colour. */
export function textOn(colour: string): string {
  const hex = /^#([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(colour)
  if (!hex) return 'black'
  const [red = 0, green = 0, blue = 0] = hex.slice(1).map((part) => parseInt(part, 16))
  return red * 0.299 + green * 0.587 + blue * 0.114 > 140 ? 'black' : 'white'
}

/** Only the text: what people write must not run in this app. */
const plain = (text: string | null | undefined) =>
  text?.includes('<') ? (new DOMParser().parseFromString(text, 'text/html').body.textContent ?? '') : (text ?? '')

interface PreviewProps {
  survey: Pick<Draft, 'questions' | 'appearance' | 'translations'>
  language: string | null
  /** The question that is being edited. */
  index: number
  onIndexChange: (index: number) => void
}

/** The survey as people see it. It can be answered, and follows the branches. */
export function SurveyPreview({ survey, language, index, onIndexChange }: PreviewProps) {
  const [isDone, setIsDone] = useState(false)
  const texts = lookOf(translatedTexts(survey, language))
  const question = survey.questions[Math.min(index, survey.questions.length - 1)]
  const background = texts('backgroundColor')
  const box: CSSProperties = {
    backgroundColor: background,
    borderColor: texts('borderColor'),
    color: texts('textColor', textOn(background)),
    borderRadius: texts('borderRadius', '10px'),
    fontFamily: texts('fontFamily', 'inherit'),
  }
  const restart = () => {
    setIsDone(false)
    onIndexChange(0)
  }
  return (
    <div className="flex flex-col gap-2">
      <section aria-label="Preview" className="relative w-full max-w-80 border p-4 text-sm" style={box}>
        <X size={14} aria-hidden className="absolute top-3 right-3 opacity-60" />
        {isDone ? (
          <div className="flex flex-col gap-1 py-2 text-center">
            <p className="font-semibold">{plain(texts('thankYouMessageHeader', 'Thank you!'))}</p>
            <p>{plain(texts('thankYouMessageDescription', ''))}</p>
          </div>
        ) : question ? (
          <QuestionPreview
            // Another question starts without an answer.
            key={`${index} ${question.type} ${language ?? ''}`}
            question={translated(question, language)}
            look={texts}
            onSubmit={(response) => {
              const next = nextStep(survey.questions, index, response)
              if (next !== 'end') onIndexChange(next)
              else if (survey.appearance.displayThankYouMessage !== false) setIsDone(true)
              else restart()
            }}
          />
        ) : (
          <p>Add a question.</p>
        )}
      </section>
      <div className="flex items-center gap-2 text-xs text-muted">
        <span>{isDone ? 'The end' : `Question ${Math.min(index + 1, survey.questions.length)} of ${survey.questions.length}`}</span>
        <Button size="sm" variant="ghost" onClick={restart}>
          Start again
        </Button>
      </div>
    </div>
  )
}

const FACES: Record<number, string[]> = {
  2: ['👍', '👎'],
  3: ['🙁', '😐', '🙂'],
  5: ['😡', '🙁', '😐', '🙂', '😍'],
}

interface QuestionPreviewProps {
  question: Question
  look: Look
  onSubmit: (response: Response) => void
}

function QuestionPreview({ question, look, onSubmit }: QuestionPreviewProps) {
  const [response, setResponse] = useState<Response>(null)
  const input: CSSProperties = {
    backgroundColor: look('inputBackground', 'white'),
    borderColor: look('borderColor'),
    color: look('inputTextColor', textOn(look('inputBackground', '#ffffff'))),
  }
  const isAnswered = question.type === 'link' || question.optional === true || (response !== null && response !== '' && !(Array.isArray(response) && response.length === 0))
  const button = look('submitButtonColor')
  return (
    // No form: the editor around it is one.
    <div className="flex flex-col gap-3">
      <div className="pr-5">
        <p className="font-semibold wrap-anywhere">{plain(question.question) || 'Your question'}</p>
        {question.description && <p className="mt-1 text-xs wrap-anywhere">{plain(question.description)}</p>}
      </div>
      {question.type === 'open' && (
        <textarea
          aria-label="Your answer"
          rows={3}
          placeholder={look('placeholder', 'Start typing...')}
          value={typeof response === 'string' ? response : ''}
          onChange={(event) => setResponse(event.target.value)}
          className="w-full resize-none rounded-md border p-2"
          style={input}
        />
      )}
      {question.type === 'rating' && <Rating question={question} look={look} value={response} onChange={setResponse} />}
      {isChoice(question) && (
        <Choices question={question} look={look} style={input} value={response} onChange={setResponse} />
      )}
      <button
        type="button"
        disabled={!isAnswered}
        onClick={() => onSubmit(response)}
        className="rounded-md px-3 py-2 font-semibold disabled:opacity-60"
        style={{ backgroundColor: button, color: look('submitButtonTextColor', textOn(button)) }}
      >
        {plain(question.buttonText) || plain(look('submitButtonText', 'Submit'))}
      </button>
    </div>
  )
}

interface PartProps {
  question: Question
  look: Look
  value: Response
  onChange: (value: Response) => void
}

function Rating({ question, look, value, onChange }: PartProps) {
  const ratings = ratingsOf(question)
  const faces = question.display === 'emoji' ? FACES[question.scale ?? 5] : undefined
  const colours = (isActive: boolean): CSSProperties => {
    const colour = look(isActive ? 'ratingButtonActiveColor' : 'ratingButtonColor')
    return faces
      ? { opacity: isActive || value === null ? 1 : 0.4 }
      : { backgroundColor: colour, color: textOn(colour), borderColor: look('borderColor') }
  }
  return (
    <div>
      <div className={faces ? 'flex justify-between text-2xl' : 'flex'}>
        {ratings.map((rating, index) => (
          <button
            key={rating}
            type="button"
            aria-label={`Rate ${rating}`}
            aria-pressed={value === rating}
            onClick={() => onChange(rating)}
            className={faces ? 'px-1' : 'min-w-0 flex-1 border py-2 text-xs font-semibold not-first:border-l-0 first:rounded-l-md last:rounded-r-md'}
            style={colours(value === rating)}
          >
            {faces ? faces[index] : rating}
          </button>
        ))}
      </div>
      <div className="mt-1 flex justify-between gap-4 text-xs">
        <span>{plain(question.lowerBoundLabel)}</span>
        <span className="text-right">{plain(question.upperBoundLabel)}</span>
      </div>
    </div>
  )
}

function Choices({ question, value, onChange, style }: PartProps & { style: CSSProperties }) {
  const isMultiple = question.type === 'multiple_choice'
  const chosen = Array.isArray(value) ? value : typeof value === 'string' ? [value] : []
  const toggle = (choice: string) => {
    if (!isMultiple) onChange(choice)
    else onChange(chosen.includes(choice) ? chosen.filter((other) => other !== choice) : [...chosen, choice])
  }
  const choices = question.choices ?? []
  return (
    <div className="flex flex-col gap-2">
      {choices.map((choice, index) => (
        <label key={index} className="flex items-center gap-2 rounded-md border px-2.5 py-2" style={style}>
          <input
            type={isMultiple ? 'checkbox' : 'radio'}
            checked={chosen.includes(choice)}
            onChange={() => toggle(choice)}
          />
          <span className="min-w-0 wrap-anywhere">
            {plain(choice)}
            {question.hasOpenChoice && index === choices.length - 1 && ': …'}
          </span>
        </label>
      ))}
    </div>
  )
}
