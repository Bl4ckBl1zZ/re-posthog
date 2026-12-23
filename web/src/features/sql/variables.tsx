import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'

import { createVariable, type Variable, variablesQuery } from './api'
import { type Draft, valueOf, variablesIn } from './node'
import { VariableInput } from './variable-input'

interface VariableInputsProps {
  draft: Draft
  variables: readonly Variable[]
  onChange: (values: Draft['values']) => void
  onSubmit: () => void
}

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
        return (
          <div key={code} className={variable?.is_multi ? 'w-64' : 'w-44'}>
            <VariableInput label={label} variable={variable} value={value} onChange={set} />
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
  { value: 'List', label: 'From a list' },
  { value: 'Date', label: 'Date' },
] as const

const linesOf = (text: string) => text.split('\n').map((line) => line.trim()).filter(Boolean)

function hintOf(type: Variable['type'], isMulti: boolean): string | undefined {
  if (type === 'Boolean') return 'true or false'
  if (type === 'Date') return 'A date such as 2026-01-31, or -7d for 7 days ago'
  return type === 'List' && isMulti ? 'One on each line' : undefined
}

interface NewVariableProps {
  teamId: number
  onClose: () => void
  onCreated: (variable: Variable) => void
}

/** Defines a variable for the whole project. */
export function NewVariableDialog({ teamId, onClose, onCreated }: NewVariableProps) {
  const client = useQueryClient()
  const [type, setType] = useState<Variable['type']>('String')
  const [isFromQuery, setFromQuery] = useState(false)
  const [isMulti, setMulti] = useState(false)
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
      <Form<{ name: string; default_value?: string; values?: string; values_query?: string }>
        error={create.error}
        onSubmit={({ name, default_value = '', values = '', values_query = '' }) => {
          const text = default_value.trim()
          const isList = type === 'List'
          const several = isList && isMulti
          const typed =
            type === 'Number' && text !== '' ? Number(text) : type === 'Boolean' ? text === 'true' : several ? linesOf(default_value) : text
          create.mutate({
            name: name.trim(),
            type,
            default_value: typed,
            values: isList && !isFromQuery ? linesOf(values) : null,
            is_multi: several,
            values_query: isList && isFromQuery ? values_query : null,
          })
        }}
      >
        <TextField label="Name" name="name" required maxLength={400} hint="Country code becomes {variables.country_code}" />
        <Field label="Type">
          <Select aria-label="Type" options={TYPES} value={type} onChange={setType} />
        </Field>
        {type === 'List' && (
          <>
            <Switch label="Several values at once" checked={isMulti} onChange={setMulti} />
            <Switch label="Choices from a query" checked={isFromQuery} onChange={setFromQuery} />
            {isFromQuery ? (
              <Field label="Query" name="values_query" hint="The first column has the values. A second one can have their names.">
                <TextArea required placeholder="SELECT DISTINCT properties.$browser FROM events" />
              </Field>
            ) : (
              <Field label="Choices" name="values" hint="One on each line">
                <TextArea required />
              </Field>
            )}
          </>
        )}
        <Field label="Default value" name="default_value" {...(hintOf(type, isMulti) && { hint: hintOf(type, isMulti) })}>
          {type === 'List' && isMulti ? (
            <TextArea />
          ) : (
          <Input
            type="text"
            {...(type === 'Date' && { pattern: '\\d{4}-\\d\\d-\\d\\d|-\\d+[hdwmy]', title: 'A date such as 2026-01-31, or -7d' })}
            {...(type === 'Number' && { pattern: '-?\\d+(\\.\\d+)?', title: 'A number such as 2.5' })}
            {...(type === 'Boolean' && { pattern: 'true|false', title: 'true or false' })}
          />
          )}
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
