import { Plus } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import {
  type Appearance,
  DEFAULT_LOOK,
  type Draft,
  isChoice,
  isLanguage,
  languageName,
  languagesOf,
  type QuestionTexts,
  toLanguage,
} from './model'
import { CountField } from './targeting-editor'

interface PartProps {
  draft: Draft
  onEdit: (change: Partial<Draft>) => void
}

const POSITIONS = [
  { value: 'top_left', label: 'Top left' },
  { value: 'top_center', label: 'Top centre' },
  { value: 'top_right', label: 'Top right' },
  { value: 'middle_left', label: 'Middle left' },
  { value: 'middle_center', label: 'Middle' },
  { value: 'middle_right', label: 'Middle right' },
  { value: 'left', label: 'Bottom left' },
  { value: 'center', label: 'Bottom centre' },
  { value: 'right', label: 'Bottom right' },
]
const COLOURS: [keyof typeof DEFAULT_LOOK, string][] = [
  ['backgroundColor', 'Background'],
  ['borderColor', 'Border'],
  ['submitButtonColor', 'Button'],
  ['submitButtonTextColor', 'Text of the button'],
  ['ratingButtonColor', 'Ratings'],
  ['ratingButtonActiveColor', 'Chosen rating'],
]

const textOf = (appearance: Appearance, name: string) => {
  const value = appearance[name]
  return typeof value === 'string' ? value : ''
}

/** How it is shown, and its look. */
export function AppearanceEditor({ draft, onEdit }: PartProps) {
  const { appearance, type } = draft
  const edit = (change: Appearance) => onEdit({ appearance: { ...appearance, ...change } })
  const text = (name: string) => textOf(appearance, name)
  const branches = draft.questions.some(({ branching }) => branching)
  return (
    <div className="flex flex-col gap-5">
      <RadioGroup
        label="Shown as"
        name="type"
        value={type}
        onChange={(next) =>
          onEdit({
            type: next,
            // A page knows nothing about who opens it, so nothing can be asked for.
            ...(next === 'external_survey' && { conditions: {}, linked_flag_id: null, targeting: null }),
            ...(next === 'widget' &&
              !appearance.widgetType && {
                appearance: { ...appearance, widgetType: 'tab', widgetLabel: 'Feedback', widgetColor: '#000000' },
              }),
          })
        }
        options={[
          { value: 'popover', label: 'Pop-up', hint: 'Opens by itself when the conditions fit.' },
          { value: 'widget', label: 'Feedback button', hint: 'Opens when people click a button on the page.' },
          { value: 'external_survey', label: 'Page of its own', hint: 'Anybody with the link can answer.' },
          { value: 'api', label: 'API', hint: 'Your own code shows it and sends the answers.' },
        ]}
      />
      {type === 'external_survey' && (
        <Switch
          label="Other sites can show it inside their pages"
          checked={draft.enable_iframe_embedding}
          onChange={(on) => onEdit({ enable_iframe_embedding: on })}
        />
      )}
      {type === 'widget' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Button">
            <Select
              options={[
                { value: 'tab', label: 'A tab at the edge' },
                { value: 'selector', label: 'An element of the page' },
              ]}
              value={text('widgetType') || 'tab'}
              onChange={(widgetType) => edit({ widgetType })}
            />
          </Field>
          {text('widgetType') === 'selector' ? (
            <TextField
              label="CSS selector"
              mono
              value={text('widgetSelector')}
              onValueChange={(widgetSelector) => edit({ widgetSelector })}
            />
          ) : (
            <>
              <TextField label="Label" value={text('widgetLabel')} onValueChange={(widgetLabel) => edit({ widgetLabel })} />
              <Colour label="Colour" value={text('widgetColor') || '#000000'} onChange={(widgetColor) => edit({ widgetColor })} />
            </>
          )}
        </div>
      )}
      {type !== 'api' && (
        <>
          <div className="grid gap-4 sm:grid-cols-2">
            {type !== 'external_survey' && (
              <Field label="Position">
                <Select options={POSITIONS} value={text('position') || 'right'} onChange={(position) => edit({ position })} />
              </Field>
            )}
            {type === 'popover' && (
              <CountField
                label="Wait before it opens, in seconds"
                value={typeof appearance.surveyPopupDelaySeconds === 'number' ? appearance.surveyPopupDelaySeconds : null}
                onChange={(surveyPopupDelaySeconds) => edit({ surveyPopupDelaySeconds })}
              />
            )}
            {COLOURS.map(([name, label]) => (
              <Colour key={name} label={label} value={text(name) || DEFAULT_LOOK[name]} onChange={(value) => edit({ [name]: value })} />
            ))}
            <TextField
              label="Placeholder of open questions"
              value={text('placeholder')}
              onValueChange={(placeholder) => edit({ placeholder })}
            />
            <TextField
              label="Text of the button"
              value={text('submitButtonText')}
              onValueChange={(submitButtonText) => edit({ submitButtonText })}
            />
          </div>
          <Switch
            label="Thank people at the end"
            checked={appearance.displayThankYouMessage !== false}
            onChange={(displayThankYouMessage) => edit({ displayThankYouMessage })}
          />
          {appearance.displayThankYouMessage !== false && (
            <div className="grid gap-4 sm:grid-cols-2">
              <TextField
                label="Thank-you title"
                value={text('thankYouMessageHeader')}
                onValueChange={(thankYouMessageHeader) => edit({ thankYouMessageHeader })}
              />
              <TextField
                label="Thank-you text"
                value={text('thankYouMessageDescription')}
                onValueChange={(thankYouMessageDescription) => edit({ thankYouMessageDescription })}
              />
            </div>
          )}
          <Switch
            label="Shuffle the questions"
            hint={branches ? 'Not possible while a question leads somewhere else than to the next one.' : undefined}
            disabled={branches && appearance.shuffleQuestions !== true}
            checked={appearance.shuffleQuestions === true}
            onChange={(shuffleQuestions) => edit({ shuffleQuestions })}
          />
          <Switch
            label="Hide “Survey by PostHog”"
            checked={appearance.whiteLabel === true}
            onChange={(whiteLabel) => edit({ whiteLabel })}
          />
        </>
      )}
    </div>
  )
}

/** A colour, by eye or as any CSS colour. */
function Colour({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  const isHex = /^#[\da-f]{6}$/i.test(value)
  return (
    <Field label={label}>
      <div className="flex items-center gap-2">
        <input
          type="color"
          aria-label={`Pick: ${label}`}
          value={isHex ? value : '#000000'}
          onChange={(event) => onChange(event.target.value)}
          className="h-8 w-10 shrink-0 rounded-md border border-control bg-surface p-1"
        />
        <Input mono value={value} onValueChange={onChange} />
      </div>
    </Field>
  )
}

const PACE_UNITS = [
  { value: 'day', label: 'Days' },
  { value: 'week', label: 'Weeks' },
  { value: 'month', label: 'Months of 30 days' },
] as const

/** How often it is shown, and when it ends. */
export function LimitsEditor({ draft, onEdit }: PartProps) {
  const unit = draft.response_sampling_interval_type ?? 'week'
  return (
    <div className="flex flex-col gap-5">
      {draft.type !== 'external_survey' && (
        <RadioGroup
          label="How often one person sees it"
          name="schedule"
          value={draft.schedule}
          onChange={(schedule) =>
            onEdit({
              schedule,
              iteration_count: schedule === 'recurring' ? (draft.iteration_count ?? 2) : null,
              iteration_frequency_days: schedule === 'recurring' ? (draft.iteration_frequency_days ?? 90) : null,
              repeat_until_stopped: schedule === 'recurring' && draft.repeat_until_stopped,
            })
          }
          options={[
            { value: 'once', label: 'Until they answer or close it' },
            { value: 'recurring', label: 'Again after some time' },
            { value: 'always', label: 'Every time the conditions fit' },
          ]}
        />
      )}
      {draft.schedule === 'recurring' && (
        <div className="grid gap-4 sm:grid-cols-2">
          <CountField
            label="Days between"
            value={draft.iteration_frequency_days}
            onChange={(days) => onEdit({ iteration_frequency_days: days })}
          />
          {!draft.repeat_until_stopped && (
            <CountField
              label="Times in all"
              hint="The survey stops after the last one."
              value={draft.iteration_count}
              onChange={(count) => onEdit({ iteration_count: count })}
            />
          )}
          <Switch
            label="Repeat until I stop it"
            checked={draft.repeat_until_stopped}
            onChange={(on) => onEdit({ repeat_until_stopped: on, iteration_count: on ? null : 2 })}
          />
        </div>
      )}
      <CountField
        label="Stop after this many responses"
        hint="Checked every two minutes, so a few more can arrive. Empty is no limit."
        value={draft.responses_limit}
        onChange={(limit) => onEdit({ responses_limit: limit })}
      />
      <Switch
        label="Spread the responses over days"
        hint="Shows it each day only until an even share has arrived."
        checked={draft.response_sampling_limit !== null}
        onChange={(on) =>
          onEdit({
            response_sampling_limit: on ? 100 : null,
            response_sampling_interval: on ? 1 : null,
            response_sampling_interval_type: on ? 'week' : null,
          })
        }
      />
      {draft.response_sampling_limit !== null && (
        <div className="grid gap-4 sm:grid-cols-3">
          <CountField
            label="Responses"
            value={draft.response_sampling_limit}
            onChange={(limit) => onEdit({ response_sampling_limit: limit ?? 0 })}
          />
          <CountField
            label="In each"
            value={draft.response_sampling_interval}
            onChange={(count) => onEdit({ response_sampling_interval: count })}
          />
          <Field label="Unit">
            <Select
              options={PACE_UNITS}
              value={unit}
              onChange={(next) => onEdit({ response_sampling_interval_type: next })}
            />
          </Field>
        </div>
      )}
      <Switch
        label="Keep answers of people who do not finish"
        checked={draft.enable_partial_responses}
        onChange={(on) => onEdit({ enable_partial_responses: on })}
      />
    </div>
  )
}

const SURVEY_TEXTS: [string, string][] = [
  ['submitButtonText', 'Text of the button'],
  ['thankYouMessageHeader', 'Thank-you title'],
  ['thankYouMessageDescription', 'Thank-you text'],
]
const QUESTION_TEXTS: ['question' | 'description' | 'buttonText' | 'lowerBoundLabel' | 'upperBoundLabel', string][] = [
  ['question', 'Question'],
  ['description', 'Description'],
  ['buttonText', 'Button'],
  ['lowerBoundLabel', 'Label of the lowest'],
  ['upperBoundLabel', 'Label of the highest'],
]

interface TranslationsProps extends PartProps {
  /** Null is the language of the survey itself. */
  language: string | null
  onLanguageChange: (language: string | null) => void
}

export function TranslationsEditor({ draft, onEdit, language, onLanguageChange }: TranslationsProps) {
  const [added, setAdded] = useState<string[]>([])
  const [code, setCode] = useState('')
  const languages = [...new Set([...languagesOf(draft), ...added])]
  const next = toLanguage(code)
  const isNew = isLanguage(next) && next !== draft.base_language && !languages.includes(next)
  const texts = language === null ? undefined : draft.translations[language]
  const editQuestion = (index: number, change: QuestionTexts) => {
    if (language === null) return
    const question = draft.questions[index]!
    const translations = { ...question.translations, [language]: { ...question.translations?.[language], ...change } }
    onEdit({ questions: draft.questions.with(index, { ...question, translations }) })
  }
  return (
    <div className="flex flex-col gap-4">
      <p className="text-muted">
        People see the language of their browser if it is here, and {languageName(draft.base_language)} otherwise.
      </p>
      <div className="flex flex-wrap items-end gap-3">
        {languages.length > 0 && (
          <Select
            inline
            aria-label="Language"
            options={[
              { value: draft.base_language, label: `${languageName(draft.base_language)} (original)` },
              ...languages.map((value) => ({ value, label: languageName(value) })),
            ]}
            value={language ?? draft.base_language}
            onChange={(value) => onLanguageChange(value === draft.base_language ? null : value)}
          />
        )}
        <TextField label="Add a language" hideLabel placeholder="Code, such as es or pt-BR" value={code} onValueChange={setCode} />
        <Button
          icon={<Plus size={14} aria-hidden />}
          disabled={!isNew}
          onClick={() => {
            setAdded([...added, next])
            onLanguageChange(next)
            setCode('')
          }}
        >
          Add language
        </Button>
        {language !== null && (
          <Button
            variant="danger"
            onClick={() => {
              const without = <T,>(all: Record<string, T> | undefined) =>
                Object.fromEntries(Object.entries(all ?? {}).filter(([key]) => key !== language))
              setAdded(added.filter((other) => other !== language))
              onEdit({
                translations: without(draft.translations),
                questions: draft.questions.map((question) =>
                  question.translations ? { ...question, translations: without(question.translations) } : question,
                ),
              })
              onLanguageChange(null)
            }}
          >
            Remove {languageName(language)}
          </Button>
        )}
      </div>
      {language !== null && (
        <>
          {draft.questions.map((question, index) => {
            const own = question.translations?.[language]
            return (
              <fieldset key={index} className="flex flex-col gap-3 rounded-md border border-line p-3">
                <legend className="px-1 font-medium">Question {index + 1}</legend>
                {QUESTION_TEXTS.filter(([name]) => question[name]).map(([name, label]) => (
                  <TextField
                    key={name}
                    label={label}
                    hint={question[name]}
                    value={own?.[name] ?? ''}
                    onValueChange={(text) => editQuestion(index, { [name]: text })}
                  />
                ))}
                {isChoice(question) &&
                  (question.choices ?? []).map((choice, place) => (
                    <TextField
                      key={place}
                      label={`Choice ${place + 1}`}
                      hint={choice}
                      value={own?.choices?.[place] ?? ''}
                      onValueChange={(text) =>
                        editQuestion(index, {
                          choices: (question.choices ?? []).map((_, other) =>
                            other === place ? text : (own?.choices?.[other] ?? ''),
                          ),
                        })
                      }
                    />
                  ))}
              </fieldset>
            )
          })}
          {SURVEY_TEXTS.filter(([name]) => draft.appearance[name]).map(([name, label]) => (
            <TextField
              key={name}
              label={label}
              hint={String(draft.appearance[name])}
              value={texts?.[name] ?? ''}
              onValueChange={(text) =>
                onEdit({ translations: { ...draft.translations, [language]: { ...texts, [name]: text } } })
              }
            />
          ))}
        </>
      )}
    </div>
  )
}

export function DetailsEditor({ draft, onEdit }: PartProps) {
  return (
    <div className="flex flex-col gap-4">
      <TextField label="Name" name="name" required value={draft.name} onValueChange={(name) => onEdit({ name })} />
      <Field label="Notes" hint="Only for your team.">
        <TextArea rows={2} value={draft.description} onChange={(event) => onEdit({ description: event.target.value })} />
      </Field>
    </div>
  )
}
