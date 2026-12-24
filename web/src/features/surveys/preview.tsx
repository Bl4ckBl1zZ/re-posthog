import { ArrowLeft, X } from 'lucide-react'
import { type CSSProperties, useState } from 'react'

import { Button } from '@/components/button'
import { Select } from '@/components/select'

import {
  type Appearance,
  canSkipSubmit,
  DEFAULT_LOOK,
  type Draft,
  hasIntro,
  isChoice,
  lengthOf,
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
function textOn(colour: string): string {
  const hex = /^#([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(colour)
  if (!hex) return 'black'
  const [red = 0, green = 0, blue = 0] = hex.slice(1).map((part) => parseInt(part, 16))
  return red * 0.299 + green * 0.587 + blue * 0.114 > 140 ? 'black' : 'white'
}

/** Only the text: what people write must not run in this app. */
const plain = (text: string | null | undefined) =>
  text?.includes('<') ? (new DOMParser().parseFromString(text, 'text/html').body.textContent ?? '') : (text ?? '')

/** The part that is shown: a question by its place, or what comes before and after them. */
export type Stage = number | 'intro' | 'end'

interface PreviewProps {
  survey: Pick<Draft, 'questions' | 'appearance' | 'translations'>
  language: string | null
  /** What is being edited. */
  index: Stage
  onIndexChange: (index: Stage) => void
}

/** The survey as people see it. It can be answered, and follows the branches. */
export function SurveyPreview({ survey, language, index, onIndexChange }: PreviewProps) {
  // The questions that were answered on the way here, for the button that goes back.
  const [way, setWay] = useState<readonly number[]>([])
  const { appearance, questions } = survey
  const texts = lookOf(translatedTexts(survey, language))
  const withThanks = appearance.displayThankYouMessage !== false
  const place = typeof index === 'number' ? Math.min(index, questions.length - 1) : index
  const question = typeof place === 'number' ? questions[place] : undefined
  const background = texts('backgroundColor')
  const box: CSSProperties = {
    backgroundColor: background,
    borderColor: texts('borderColor'),
    color: texts('textColor', textOn(background)),
    borderRadius: texts('borderRadius', '10px'),
    fontFamily: texts('fontFamily', 'inherit'),
    maxWidth: `min(100%, ${texts('maxWidth', '320px')})`,
    padding: texts('boxPadding', '20px 24px'),
    ...(texts('boxShadow') !== '' && { boxShadow: texts('boxShadow') }),
  }
  const go = (next: Stage) => {
    setWay([])
    onIndexChange(next)
  }
  const restart = () => go(hasIntro(appearance) ? 'intro' : 0)
  const back = way.at(-1)
  const stages: { value: string; label: string }[] = [
    ...(appearance.displayIntroScreen === true ? [{ value: 'intro', label: 'Intro' }] : []),
    ...questions.map(({ question: text }, number) => ({ value: String(number), label: `${number + 1}. ${plain(text) || 'New question'}` })),
    ...(withThanks ? [{ value: 'end', label: 'Thank-you message' }] : []),
  ]
  return (
    <div className="flex min-w-0 flex-col items-center gap-3">
      <section aria-label="Preview" className="relative w-full border text-sm" style={box}>
        <X size={14} aria-hidden className="absolute top-3 right-3 opacity-60" />
        {place === 'intro' ? (
          <Screen
            title={texts('introScreenHeader', '')}
            text={texts('introScreenDescription', '')}
            button={texts('introScreenButtonText', 'Start')}
            look={texts}
            onClick={() => go(0)}
          />
        ) : place === 'end' ? (
          <Screen
            title={texts('thankYouMessageHeader', 'Thank you!')}
            text={texts('thankYouMessageDescription', '')}
            button={texts('thankYouMessageCloseButtonText', 'Close')}
            look={texts}
            onClick={restart}
          />
        ) : question ? (
          <QuestionPreview
            // Another question starts without an answer.
            key={`${place} ${question.type} ${language ?? ''}`}
            question={translated(question, language)}
            look={texts}
            {...(appearance.allowGoBack === true &&
              back !== undefined && {
                onBack: () => {
                  setWay(way.slice(0, -1))
                  onIndexChange(back)
                },
              })}
            onSubmit={(response) => {
              const next = nextStep(questions, place, response)
              if (next !== 'end') {
                setWay([...way, place])
                onIndexChange(next)
              } else if (withThanks) go('end')
              else restart()
            }}
          />
        ) : (
          <p>Add a question.</p>
        )}
      </section>
      <div className="flex max-w-full flex-wrap items-center justify-center gap-2">
        {stages.length > 1 && (
          <div className="max-w-56 min-w-0">
            <Select
              aria-label="Part of the survey"
              options={stages}
              value={String(place)}
              onChange={(next) => go(next === 'intro' || next === 'end' ? next : Number(next))}
            />
          </div>
        )}
        <Button size="sm" variant="ghost" onClick={restart}>
          Start again
        </Button>
      </div>
    </div>
  )
}

interface ScreenProps {
  title: string
  text: string
  button: string
  look: Look
  onClick: () => void
}

/** Without a question: the intro, and the thanks. */
function Screen({ title, text, button, look, onClick }: ScreenProps) {
  const colour = look('submitButtonColor')
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-1 pr-5">
        <p className="font-semibold wrap-anywhere">{plain(title) || 'Title'}</p>
        {text !== '' && <p className="wrap-anywhere">{plain(text)}</p>}
      </div>
      <button
        type="button"
        onClick={onClick}
        className="rounded-md px-3 py-2 font-semibold"
        style={{ backgroundColor: colour, color: look('submitButtonTextColor', textOn(colour)) }}
      >
        {plain(button)}
      </button>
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
  /** Missing where there is nothing to go back to. */
  onBack?: () => void
}

function QuestionPreview({ question, look, onSubmit, onBack }: QuestionPreviewProps) {
  const [response, setResponse] = useState<Response>(null)
  const input: CSSProperties = {
    backgroundColor: look('inputBackground', 'white'),
    borderColor: look('borderColor'),
    color: look('inputTextColor', textOn(look('inputBackground', '#ffffff'))),
  }
  const hasResponse = response !== null && response !== '' && !(Array.isArray(response) && response.length === 0)
  const length = typeof response === 'string' ? response.trim().length : 0
  const fits =
    question.type !== 'open' ||
    (length >= (lengthOf(question, 'min_length') ?? 0) && length <= (lengthOf(question, 'max_length') ?? Infinity))
  const isAnswered = question.type === 'link' || (hasResponse ? fits : question.optional === true)
  const sendsByClick = question.skipSubmitButton === true && canSkipSubmit(question)
  const choose = (next: Response) => {
    setResponse(next)
    if (sendsByClick) onSubmit(next)
  }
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
      {question.type === 'rating' && <Rating question={question} look={look} value={response} onChange={choose} />}
      {isChoice(question) && (
        <Choices question={question} look={look} style={input} value={response} onChange={choose} />
      )}
      <div className="flex gap-2">
        {onBack && (
          <button type="button" onClick={onBack} className="inline-flex items-center gap-1 rounded-md border px-2 py-2" style={{ borderColor: look('borderColor') }}>
            <ArrowLeft size={14} aria-hidden />
            {plain(look('backButtonText', 'Back'))}
          </button>
        )}
        {question.optional === true && question.type !== 'link' && (
          <button type="button" onClick={() => onSubmit(null)} className="rounded-md border px-2 py-2" style={{ borderColor: look('borderColor') }}>
            {plain(look('skipButtonText', 'Skip'))}
          </button>
        )}
        {!sendsByClick && (
          <button
            type="button"
            disabled={!isAnswered}
            onClick={() => onSubmit(response)}
            className="flex-1 rounded-md px-3 py-2 font-semibold disabled:opacity-60"
            style={{ backgroundColor: button, color: look('submitButtonTextColor', textOn(button)) }}
          >
            {plain(question.buttonText) || plain(look('submitButtonText', 'Submit'))}
          </button>
        )}
      </div>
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
