import { Field, Input, TextArea } from '@/components/field'
import { PasswordInput } from '@/components/password-input'
import { Select } from '@/components/select'

import type { Inputs, TemplateInput } from './api'

const isSaved = (value: unknown) =>
  typeof value === 'object' && value !== null && (value as Record<string, unknown>)['secret'] === true

/** What stands in the boxes. JSON and lists of headers are edited as text. */
export type Texts = Record<string, string>

/** One header per line: `Name: value`. */
const fromLines = (text: string): Record<string, string> =>
  Object.fromEntries(
    text
      .split('\n')
      .filter((line) => line.trim() !== '')
      .map((line) => {
        const at = line.indexOf(':')
        if (at < 1) throw new Error('Write one per line, as Name: value.')
        return [line.slice(0, at).trim(), line.slice(at + 1).trim()]
      }),
  )

const toLines = (value: unknown) =>
  typeof value === 'object' && value !== null
    ? Object.entries(value)
        .map(([name, text]) => `${name}: ${String(text)}`)
        .join('\n')
    : ''

/** Secrets that are saved are empty, since nobody can see them again. */
export function toTexts(fields: readonly TemplateInput[], inputs: Inputs | null): Texts {
  return Object.fromEntries(
    fields.map((field) => {
      const value = inputs === null ? field.default : inputs[field.key]
      if (value === undefined || value === null || isSaved(value)) return [field.key, '']
      if (field.type === 'json') return [field.key, JSON.stringify(value, null, 2)]
      if (field.type === 'dictionary') return [field.key, toLines(value)]
      return [field.key, typeof value === 'string' ? value : JSON.stringify(value)]
    }),
  )
}

/** Swaps default texts that nobody has changed when it becomes, or stops being, only about errors. */
export function swapDefaults(fields: readonly TemplateInput[], texts: Texts, toIssues: boolean): Texts {
  const usual = toTexts(fields, null)
  const issues = toTexts(
    fields.map((field) => ({ ...field, default: field.issue_default ?? field.default })),
    null,
  )
  const [from, to] = toIssues ? [usual, issues] : [issues, usual]
  return Object.fromEntries(
    Object.entries(texts).map(([key, text]) => [key, text === from[key] ? (to[key] ?? text) : text]),
  )
}

/** Why a text cannot be sent, by the key of the input. */
export function findMistakes(fields: readonly TemplateInput[], texts: Texts): Record<string, string> {
  const mistakes: Record<string, string> = {}
  for (const field of fields) {
    try {
      fromText(field, texts[field.key] ?? '')
    } catch (error) {
      mistakes[field.key] = field.type === 'json' ? 'This is not valid JSON.' : (error as Error).message
    }
  }
  return mistakes
}

function fromText(field: TemplateInput, text: string): unknown {
  if (text.trim() === '') return null
  if (field.type === 'json') return JSON.parse(text)
  if (field.type === 'dictionary') return fromLines(text)
  return text
}

/** `saved` tells which secrets stay when their box is empty. */
export function toInputs(fields: readonly TemplateInput[], texts: Texts, saved: Inputs | null): Inputs {
  return Object.fromEntries(
    fields.map((field) => {
      const value = fromText(field, texts[field.key] ?? '')
      const stays = value === null && field.secret && isSaved(saved?.[field.key])
      return [field.key, stays ? { secret: true } : value]
    }),
  )
}

interface InputFieldProps {
  field: TemplateInput
  /** Where it is in what is sent, for errors of the server. */
  path?: string
  text: string
  onChange: (text: string) => void
  isSavedSecret: boolean
  error: string | undefined
}

export function InputField({ field, path = 'inputs', text, onChange, isSavedSecret, error }: InputFieldProps) {
  const lines = field.type === 'dictionary' ? 'One per line, as Name: value.' : ''
  const hint = [field.description, lines].filter(Boolean).join(' ')
  const placeholder = isSavedSecret ? 'Saved. Type to replace it.' : undefined
  const isRequired = field.required && !isSavedSecret
  return (
    <Field
      label={field.required ? field.label : `${field.label} (optional)`}
      name={`${path}.${field.key}`}
      {...(hint !== '' && { hint })}
      error={error}
    >
      {field.type === 'choice' ? (
        <Select
          options={field.choices.map((value) => ({ value, label: value }))}
          value={text}
          onChange={onChange}
          aria-label={field.label}
        />
      ) : field.type === 'text' || field.type === 'json' || field.type === 'dictionary' ? (
        <TextArea
          mono={field.type !== 'text'}
          rows={field.type === 'json' ? 6 : 3}
          value={text}
          onChange={(event) => onChange(event.target.value)}
          required={isRequired}
          {...(placeholder !== undefined && { placeholder })}
        />
      ) : field.secret ? (
        <PasswordInput
          value={text}
          onValueChange={onChange}
          required={isRequired}
          autoComplete="off"
          {...(placeholder !== undefined && { placeholder })}
        />
      ) : (
        <Input value={text} onValueChange={onChange} required={isRequired} />
      )}
    </Field>
  )
}

interface InputFieldsProps {
  fields: readonly TemplateInput[]
  texts: Texts
  saved: Inputs | null
  mistakes: Record<string, string>
  onChange: (key: string, text: string) => void
}

/** The form of a template. */
export function InputFields({ fields, texts, saved, mistakes, onChange }: InputFieldsProps) {
  return fields.map((field) => (
    <InputField
      key={field.key}
      field={field}
      text={texts[field.key] ?? ''}
      onChange={(text) => onChange(field.key, text)}
      isSavedSecret={isSaved(saved?.[field.key])}
      error={mistakes[field.key]}
    />
  ))
}
