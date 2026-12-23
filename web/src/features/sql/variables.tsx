import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'

import { createVariable, type Variable, variablesQuery } from './api'
import { type Draft, valueOf, variablesIn } from './node'

interface VariableInputsProps {
  draft: Draft
  variables: readonly Variable[]
  onChange: (values: Draft['values']) => void
  onSubmit: () => void
}

const toText = (value: unknown) =>
  value === null || value === undefined ? '' : typeof value === 'string' ? value : JSON.stringify(value)

/** One field for each variable that the text uses. */
export function VariableInputs({ draft, variables, onChange, onSubmit }: VariableInputsProps) {
  const codes = variablesIn(draft.sql)
  if (codes.length === 0) return null
  return (
    <form
      aria-label="Variables"
      className="flex flex-wrap items-end gap-3"
      onSubmit={(event) => {
        event.preventDefault()
        onSubmit()
      }}
    >
      {codes.map((code) => {
        const variable = variables.find(({ code_name }) => code_name === code)
        const value = valueOf(draft, code, variable)
        const set = (next: unknown) => onChange({ ...draft.values, [code]: next })
        const label = variable?.name ?? code
        const choices =
          variable?.type === 'Boolean' ? ['true', 'false'] : variable?.type === 'List' ? (variable.values ?? []) : null
        return (
          <div key={code} className="w-44">
            {choices ? (
              <Field label={label}>
                <Select
                  aria-label={label}
                  options={choices.map((choice) => ({ value: choice, label: choice }))}
                  value={toText(value)}
                  placeholder="Pick a value"
                  onChange={(next) => set(variable?.type === 'Boolean' ? next === 'true' : next)}
                />
              </Field>
            ) : (
              <TextField
                label={label}
                type={variable?.type === 'Date' ? 'date' : 'text'}
                inputMode={variable?.type === 'Number' ? 'decimal' : 'text'}
                value={toText(value)}
                onValueChange={(next) => {
                  const isNumber = variable?.type === 'Number' && /^-?\d+(\.\d+)?$/.test(next) && String(Number(next)) === next
                  set(isNumber ? Number(next) : next)
                }}
              />
            )}
          </div>
        )
      })}
      {/* Enter runs the query, which needs a button in the form. */}
      <button type="submit" className="sr-only" tabIndex={-1} aria-hidden>
        Run
      </button>
    </form>
  )
}

const TYPES = [
  { value: 'String', label: 'Text' },
  { value: 'Number', label: 'Number' },
  { value: 'Boolean', label: 'Yes or no' },
  { value: 'List', label: 'One of a list' },
  { value: 'Date', label: 'Date' },
] as const

interface NewVariableProps {
  teamId: number
  onClose: () => void
  onCreated: (variable: Variable) => void
}

/** Defines a variable for the whole project. */
export function NewVariableDialog({ teamId, onClose, onCreated }: NewVariableProps) {
  const client = useQueryClient()
  const [type, setType] = useState<Variable['type']>('String')
  const create = useMutation({
    mutationFn: (body: Parameters<typeof createVariable>[1]) => createVariable(teamId, body),
    onSuccess: async (variable) => {
      await client.invalidateQueries({ queryKey: variablesQuery(teamId).queryKey })
      toast.success('Variable added')
      onCreated(variable)
    },
  })
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title="New variable"
      description="A value that readers of a query can change. All queries of the project can use it."
    >
      <Form<{ name: string; default_value?: string; values?: string }>
        error={create.error}
        onSubmit={({ name, default_value = '', values = '' }) => {
          const text = default_value.trim()
          const typed = type === 'Number' && text !== '' ? Number(text) : type === 'Boolean' ? text === 'true' : text
          const choices = values.split('\n').map((line) => line.trim()).filter(Boolean)
          create.mutate({ name: name.trim(), type, default_value: typed, values: type === 'List' ? choices : null })
        }}
      >
        <TextField label="Name" name="name" required maxLength={400} hint="Country code becomes {variables.country_code}" />
        <Field label="Type">
          <Select aria-label="Type" options={TYPES} value={type} onChange={setType} />
        </Field>
        {type === 'List' && (
          <Field label="Choices" name="values" hint="One on each line">
            <TextArea required />
          </Field>
        )}
        <Field label="Default value" name="default_value" {...(type === 'Boolean' && { hint: 'true or false' })}>
          <Input
            type={type === 'Date' ? 'date' : 'text'}
            {...(type === 'Number' && { pattern: '-?\\d+(\\.\\d+)?', title: 'A number such as 2.5' })}
            {...(type === 'Boolean' && { pattern: 'true|false', title: 'true or false' })}
          />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Add variable
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
