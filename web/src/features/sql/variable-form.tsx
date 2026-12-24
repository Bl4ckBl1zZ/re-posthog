import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { createVariable, deleteVariable, updateVariable, type Variable, variablesQuery, variableUsesQuery } from './api'

export type VariableBody = Omit<Variable, 'id' | 'code_name'>

export const TYPES = ['String', 'Number', 'Boolean', 'List', 'Date'].map((value) => ({ value: value as Variable['type'], label: value }))

const linesOf = (text: string) => text.split('\n').map((line) => line.trim()).filter(Boolean)

/** A choice or a default as text. PostHog also has choices with a `value` and a `label`. */
function toText(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (Array.isArray(value)) return value.map(toText).join('\n')
  if (typeof value === 'object') return 'value' in value ? toText(value.value) : JSON.stringify(value)
  return typeof value === 'string' ? value : JSON.stringify(value)
}

/** What the server makes of a name. */
export const codeNameOf = (name: string) => name.trim().toLowerCase().replace(/\s/g, '_').replace(/[^a-z0-9_]/g, '')

interface Values {
  name: string
  type: Variable['type']
  default_value: string
  values: string
  values_query: string
  is_multi: boolean
  isFromQuery: boolean
}

const valuesOf = (variable: Variable | undefined, type: Variable['type']): Values => ({
  name: variable?.name ?? '',
  type: variable?.type ?? type,
  default_value: toText(variable?.default_value),
  values: toText(variable?.values),
  values_query: variable?.values_query ?? '',
  is_multi: variable?.is_multi ?? false,
  isFromQuery: !!variable?.values_query,
})

function toBody({ name, type, default_value, values, values_query, is_multi, isFromQuery }: Values, before: Variable | undefined): VariableBody {
  const text = default_value.trim()
  const isList = type === 'List'
  const several = isList && is_multi
  // Choices with a label of their own stay, unless somebody writes others.
  const stored = before?.values && toText(before.values) === values ? before.values : linesOf(values)
  return {
    name: name.trim(),
    type,
    default_value: text === '' && !several ? (type === 'String' ? '' : null) : type === 'Number' ? Number(text) : type === 'Boolean' ? text === 'true' : several ? linesOf(default_value) : text,
    values: isList && !isFromQuery ? stored : null,
    is_multi: several,
    values_query: isList && isFromQuery ? values_query : null,
  }
}

/** The fields of a variable, with what was changed. `state` is given to `VariableFields`. */
export function useVariableForm(teamId: number, variable: Variable | undefined, onSaved: (variable: Variable) => void, type: Variable['type'] = 'String') {
  const client = useQueryClient()
  const [values, setValues] = useState(() => valuesOf(variable, type))
  const save = useMutation({
    mutationFn: () => (variable ? updateVariable(teamId, variable.id, toBody(values, variable)) : createVariable(teamId, toBody(values, undefined))),
    onSuccess: async (saved) => {
      await client.invalidateQueries({ queryKey: variablesQuery(teamId).queryKey })
      toast.success(variable ? 'Variable updated' : 'Variable created')
      setValues(valuesOf(saved, saved.type))
      onSaved(saved)
    },
  })
  return {
    values,
    change: (next: Partial<Values>) => setValues((before) => ({ ...before, ...next })),
    isChanged: JSON.stringify(values) !== JSON.stringify(valuesOf(variable, type)),
    discard: () => setValues(valuesOf(variable, type)),
    save,
    variable,
  }
}
export type VariableState = ReturnType<typeof useVariableForm>

export function VariableFields({ state: { values, change, variable } }: { state: VariableState }) {
  const { type, is_multi: isMulti, isFromQuery } = values
  // The name in SQL stays when the name is changed: queries use it.
  const code = variable?.code_name ?? codeNameOf(values.name)
  const reference = `{variables.${code}}`
  return (
    <>
      <TextField
        label="Name"
        name="name"
        required
        maxLength={400}
        pattern="[A-Za-z0-9_ ]+"
        title="Only letters, numbers, spaces and underscores"
        placeholder="Name"
        value={values.name}
        onValueChange={(name) => change({ name })}
      />
      {code !== '' && (
        <p className="flex flex-wrap items-center gap-1 text-xs text-muted">
          Use this variable by referencing <code className="rounded-sm bg-sunken px-1 py-0.5">{reference}</code>
          <CopyButton text={reference} label="Copy variable code" />
        </p>
      )}
      <Field label="Type">
        <Select aria-label="Type" options={TYPES} value={type} onChange={(next) => change({ type: next, default_value: '' })} />
      </Field>
      {type === 'List' && (
        <>
          <Field label="Options source">
            <Select
              aria-label="Options source"
              options={[{ value: 'static', label: 'Static options' }, { value: 'query', label: 'HogQL query' }]}
              value={isFromQuery ? 'query' : 'static'}
              onChange={(source) => change({ isFromQuery: source === 'query' })}
            />
          </Field>
          {isFromQuery ? (
            <Field label="Options query" name="values_query" hint="The first column supplies the option values. An optional second column supplies their display labels.">
              <TextArea required mono placeholder="SELECT DISTINCT properties.$browser FROM events" value={values.values_query} onChange={(event) => change({ values_query: event.currentTarget.value })} />
            </Field>
          ) : (
            <Field label="Options" name="values" hint="One on each line">
              <TextArea required placeholder="Options..." value={values.values} onChange={(event) => change({ values: event.currentTarget.value })} />
            </Field>
          )}
          <Switch label="Allow multiple selections" checked={isMulti} onChange={(is_multi) => change({ is_multi })} />
        </>
      )}
      {type === 'Boolean' ? (
        <Field label="Default value">
          <Select
            aria-label="Default value"
            placeholder="Default value"
            options={[{ value: 'true', label: 'true' }, { value: 'false', label: 'false' }]}
            value={values.default_value}
            onChange={(default_value) => change({ default_value })}
          />
        </Field>
      ) : (
        <Field
          label="Default value"
          name="default_value"
          {...(type === 'Date' && { hint: 'A date such as 2026-01-31, or -7d for 7 days ago' })}
          {...(type === 'List' && isMulti && { hint: 'One on each line' })}
        >
          {type === 'List' && isMulti ? (
            <TextArea value={values.default_value} onChange={(event) => change({ default_value: event.currentTarget.value })} />
          ) : (
            <Input
              placeholder="Default value"
              value={values.default_value}
              onValueChange={(default_value) => change({ default_value })}
              {...(type === 'Date' && { pattern: '\\d{4}-\\d\\d-\\d\\d(T.*)?|-\\d+[hdwmy]', title: 'A date such as 2026-01-31, or -7d' })}
              {...(type === 'Number' && { pattern: '-?\\d+(\\.\\d+)?', title: 'A number such as 2.5' })}
            />
          )}
        </Field>
      )}
    </>
  )
}

/** Makes or changes a variable without leaving the editor. */
export function VariableDialog({ teamId, variable, type, onClose, onSaved }: { teamId: number; variable?: Variable | undefined; type?: Variable['type'] | undefined; onClose: () => void; onSaved?: (variable: Variable) => void }) {
  const state = useVariableForm(
    teamId,
    variable,
    (saved) => {
      onSaved?.(saved)
      onClose()
    },
    type,
  )
  const [isDeleting, setDeleting] = useState(false)
  return (
    <>
      <Dialog open onOpenChange={(open) => !open && onClose()} title={variable ? `Editing ${variable.name}` : `New ${state.values.type} variable`} description="Changes apply to all queries of the project that use this variable.">
        <Form<object> error={state.save.error} onSubmit={() => state.save.mutate()}>
          <VariableFields state={state} />
          <DialogActions>
            {variable && (
              <span className="mr-auto">
                <Button variant="danger" onClick={() => setDeleting(true)}>
                  Delete variable
                </Button>
              </span>
            )}
            <Button onClick={onClose}>Close</Button>
            <Button type="submit" variant="primary" loading={state.save.isPending}>
              Save
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      {isDeleting && variable && <DeleteVariable teamId={teamId} variable={variable} onClose={() => setDeleting(false)} onDeleted={onClose} />}
    </>
  )
}

export function DeleteVariable({ teamId, variable, onClose, onDeleted }: { teamId: number; variable: Variable; onClose: () => void; onDeleted?: () => void }) {
  const client = useQueryClient()
  const uses = useQuery(variableUsesQuery(teamId, variable.id)).data?.length ?? 0
  const remove = useMutation({
    mutationFn: () => deleteVariable(teamId, variable.id),
    onSuccess: async () => {
      toast.success('Variable deleted')
      onClose()
      onDeleted?.()
      await client.invalidateQueries({ queryKey: variablesQuery(teamId).queryKey })
    },
  })
  return (
    <ConfirmDialog open onOpenChange={(open) => !open && onClose()} title={`Delete variable "${variable.name}"?`} confirmLabel="Delete" onConfirm={() => remove.mutate()} pending={remove.isPending} error={remove.error}>
      Are you sure you want to delete this variable? This cannot be undone. Queries that use this variable will no longer work.
      {uses > 0 && ` ${plural(uses, 'insight')} ${uses === 1 ? 'uses' : 'use'} it.`}
    </ConfirmDialog>
  )
}
