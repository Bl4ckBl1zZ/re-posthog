import { Plus } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import { CountField } from './count-field'
import type { PartProps } from './look-editor'
import { isChoice, isLanguage, languageName, languagesOf, type QuestionTexts, toLanguage } from './model'

const PACE_UNITS = [
  { value: 'day', label: 'Days' },
  { value: 'week', label: 'Weeks' },
  { value: 'month', label: 'Months of 30 days' },
] as const

/** How often one person sees it. */
export function RepeatEditor({ draft, onEdit }: PartProps) {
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
    </div>
  )
}

/** When it ends. */
export function LimitsEditor({ draft, onEdit }: PartProps) {
  const unit = draft.response_sampling_interval_type ?? 'week'
  return (
    <div className="flex flex-col gap-5">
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
  ['introScreenHeader', 'Intro title'],
  ['introScreenDescription', 'Intro text'],
  ['introScreenButtonText', 'Text of the button that begins'],
  ['backButtonText', 'Text of the button that goes back'],
  ['skipButtonText', 'Text of the button that skips'],
  ['thankYouMessageHeader', 'Thank-you title'],
  ['thankYouMessageDescription', 'Thank-you text'],
  ['thankYouMessageCloseButtonText', 'Text of the button that closes it'],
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
