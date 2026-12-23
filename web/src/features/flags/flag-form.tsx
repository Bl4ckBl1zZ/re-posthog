import { Plus, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { ApiError } from '@/api/request'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Checkbox, Switch } from '@/components/switch'
import { UnsavedGuard } from '@/components/unsaved-guard'

import type { FeatureFlag, FlagChange } from './api'
import { ConditionsEditor, Percentage } from './conditions'
import { evenShares, findProblems, type FlagForm, hasProblems, HIDDEN, type Kind, toChange } from './model'

const KINDS: { value: Kind; label: string; hint: string }[] = [
  { value: 'boolean', label: 'On or off', hint: 'People either get the feature or not.' },
  { value: 'variants', label: 'Variants', hint: 'People get one of several versions. Experiments need this.' },
  { value: 'config', label: 'Remote config', hint: 'A value that your servers read, the same for everybody.' },
]
const PEOPLE = 'people'

interface FlagEditorProps {
  teamId: number
  initial: FlagForm
  /** The flag that is changed. Without it, a new one is made. */
  flag?: FeatureFlag
  onSave: (change: FlagChange) => void
  pending: boolean
  error: Error | null
  /** After saving, leaving loses nothing. */
  saved: boolean
  cancel: ReactNode
}

export function FlagEditor({ teamId, initial, flag, onSave, pending, error, saved, cancel }: FlagEditorProps) {
  const [form, setForm] = useState(initial)
  const [tried, setTried] = useState(false)
  const edit = (next: Partial<FlagForm>) => setForm((before) => ({ ...before, ...next }))
  const groupTypes = useGroupTypes(teamId)
  const found = findProblems(form)
  const problems = tried ? found : { conditions: {}, variants: {} }
  const isDirty = JSON.stringify(form) !== JSON.stringify(initial)
  const keyError = error instanceof ApiError && error.attr === 'key' ? error.message : undefined
  const isUsed = (flag?.experiment_set_metadata.length ?? 0) > 0

  return (
    <form
      noValidate
      aria-label={flag ? 'Edit flag' : 'New flag'}
      className="flex flex-col gap-5"
      onSubmit={(event) => {
        event.preventDefault()
        setTried(true)
        if (!pending && !hasProblems(found)) onSave(toChange(form, flag))
      }}
    >
      <UnsavedGuard when={isDirty && !saved} />
      {error && !keyError && <Banner tone="danger">{error.message}</Banner>}
      {flag?.broken && (
        <Banner tone="warning">The stored conditions of this flag cannot be read. Saving replaces them with what is below.</Banner>
      )}
      {isUsed && (
        <Banner tone="warning">An experiment uses this flag. Changing who gets which variant can spoil its results.</Banner>
      )}
      <Panel title="About">
        <div className="flex max-w-2xl flex-col gap-4">
          <TextField
            label="Key"
            mono
            autoComplete="off"
            spellCheck={false}
            value={form.key}
            onValueChange={(key) => edit({ key: key.replace(/\s/g, '-') })}
            hint={
              flag && form.key !== flag.key
                ? 'Code that asks for the old key gets no answer any more, and people may get another result.'
                : 'What your code asks for.'
            }
            error={problems.key ?? keyError}
          />
          <Field label="Description">
            <TextArea rows={2} value={form.name} onChange={(event) => edit({ name: event.target.value })} />
          </Field>
          <Field label="Tags">
            <MultiCombobox allowCustom aria-label="Tags" placeholder="Type and press Enter" options={[]} values={form.tags} onChange={(tags) => edit({ tags })} />
          </Field>
          {!flag && <Switch label="Turn it on when it is saved" checked={form.active} onChange={(active) => edit({ active })} />}
        </div>
      </Panel>

      <Panel title="What people get">
        <div className="flex flex-col gap-5">
          <RadioGroup label="Type" name="kind" options={KINDS} value={form.kind} onChange={(kind) => edit({ kind })} />
          {form.kind === 'variants' ? (
            <VariantsEditor
              variants={form.variants}
              problems={problems.variants}
              onChange={(variants) => {
                // Conditions follow a variant that gets another name.
                const renamed = new Map(
                  variants.length === form.variants.length
                    ? form.variants.map(({ key }, index) => [key, variants[index]?.key ?? key])
                    : [],
                )
                const conditions = form.conditions.map((condition) => {
                  const next = condition.variant ? renamed.get(condition.variant) : undefined
                  return next === undefined ? condition : { ...condition, variant: next }
                })
                edit({ variants, conditions })
              }}
            />
          ) : (
            <Field
              label="Payload"
              hint={
                form.encrypted
                  ? 'JSON. It is stored encrypted, and only servers with a server key can read it.'
                  : 'JSON that comes with the flag, such as a text, a colour or a price. Everybody can see it in the browser.'
              }
              error={problems.payload}
            >
              <TextArea
                mono
                rows={3}
                placeholder='{"title": "Hello"}'
                value={form.payload}
                onFocus={(event) => form.payload === HIDDEN && event.target.select()}
                onChange={(event) => edit({ payload: event.target.value })}
              />
            </Field>
          )}
          {problems.variantSum && form.kind === 'variants' && (
            <p role="alert" className="text-xs text-danger">
              {problems.variantSum}
            </p>
          )}
          {form.kind === 'config' && (
            <Checkbox
              label="Keep the payload secret"
              hint="It is shown to nobody after saving. Changing this needs a new payload."
              checked={form.encrypted}
              onChange={(encrypted) => edit({ encrypted, ...(form.payload === HIDDEN && { payload: '' }) })}
            />
          )}
        </div>
      </Panel>

      <Panel title="Who gets it" description="Somebody gets the flag if one of these conditions fits. The first one that fits counts.">
        <div className="flex flex-col gap-4">
          <div className="w-full max-w-72">
            <Field label="Decide for each">
              <Select
                options={[
                  { value: PEOPLE, label: 'Person' },
                  ...(groupTypes.data ?? []).map((type) => ({
                    value: String(type.group_type_index),
                    label: type.name_singular ?? type.group_type,
                    description: 'All its members get the same',
                  })),
                ]}
                value={form.groupType === null ? PEOPLE : String(form.groupType)}
                onChange={(next) => {
                  const groupType = next === PEOPLE ? null : Number(next)
                  // Filters on persons mean nothing for a group, and the other way round.
                  const conditions = form.conditions.map(({ aggregation_group_type_index: _, ...condition }) => ({
                    ...condition,
                    properties: condition.properties.filter(({ type }) => type === 'flag'),
                  }))
                  edit({ groupType, conditions, ...(groupType !== null && { enrollment: false, persist: false }) })
                }}
              />
            </Field>
          </div>
          <ConditionsEditor
            teamId={teamId}
            conditions={form.conditions}
            onChange={(conditions) => edit({ conditions })}
            groupType={form.groupType}
            variants={form.kind === 'variants' ? form.variants.map(({ key }) => key).filter((key) => key !== '') : []}
            problems={problems.conditions}
          />
          {form.groupType === null && (
            <Switch
              label="Also people who joined early access"
              hint="They come before all conditions: who joined always has the flag, and who left never. Early access features turn this on by themselves."
              checked={form.enrollment}
              onChange={(enrollment) => edit({ enrollment })}
            />
          )}
        </div>
      </Panel>

      <Panel title="Advanced">
        <div className="flex max-w-2xl flex-col gap-4">
          <Field label="Where it is used" hint="SDKs of the other side do not get the flag.">
            <Select
              options={[
                { value: 'all', label: 'Apps and servers' },
                { value: 'client', label: 'Only in browsers and apps' },
                { value: 'server', label: 'Only on servers' },
              ]}
              value={form.runtime}
              onChange={(runtime) => edit({ runtime })}
            />
          </Field>
          {form.groupType === null && (
            <>
              <Field label="Shares are chosen by">
                <Select
                  options={[
                    { value: 'distinct_id', label: 'Person', description: 'The result can change once when somebody signs in' },
                    { value: 'device_id', label: 'Device', description: 'The same before and after signing in, on one device' },
                  ]}
                  value={form.bucketing}
                  onChange={(bucketing) => edit({ bucketing, ...(bucketing === 'device_id' && { persist: false }) })}
                />
              </Field>
              <Switch
                label="Keep the result when somebody signs in"
                hint="For features that people see before and after. It makes answers slower and does not work with local evaluation."
                checked={form.persist}
                disabled={form.bucketing === 'device_id'}
                onChange={(persist) => edit({ persist })}
              />
            </>
          )}
        </div>
      </Panel>

      <div className="sticky bottom-0 -mx-1 flex flex-wrap items-center justify-end gap-2 border-t border-line bg-page px-1 py-3">
        {tried && hasProblems(found) && (
          <p role="alert" className="flex-1 text-danger">
            Something above is missing or wrong.
          </p>
        )}
        {cancel}
        <Button type="submit" variant="primary" loading={pending} disabled={!!flag && !isDirty && !flag.broken}>
          {flag ? 'Save changes' : 'Create flag'}
        </Button>
      </div>
    </form>
  )
}

type FormVariant = FlagForm['variants'][number]

interface VariantsEditorProps {
  variants: FormVariant[]
  onChange: (variants: FormVariant[]) => void
  problems: Record<number, string>
}

export function VariantsEditor({ variants, onChange, problems }: VariantsEditorProps) {
  const replace = (index: number, next: Partial<FormVariant>) => {
    const before = variants[index]
    if (before) onChange(variants.with(index, { ...before, ...next }))
  }
  const share = (list: FormVariant[]) => {
    const shares = evenShares(list.length)
    onChange(list.map((variant, index) => ({ ...variant, rollout_percentage: shares[index] ?? 0 })))
  }
  return (
    <div className="flex flex-col items-start gap-3">
      <ul className="flex w-full flex-col gap-3" aria-label="Variants">
        {variants.map((variant, index) => (
          <li key={index} className="flex flex-col gap-2 rounded-md border border-line p-3">
            <div className="grid items-end gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto_auto]">
              <Field label={`Key of variant ${index + 1}`}>
                <Input mono autoComplete="off" value={variant.key} onValueChange={(key) => replace(index, { key })} />
              </Field>
              <Field label="Description">
                <Input value={variant.name ?? ''} onValueChange={(name) => replace(index, { name })} />
              </Field>
              <Field label="Share">
                <Percentage
                  aria-label={`Share of variant ${index + 1}`}
                  value={variant.rollout_percentage}
                  onChange={(rollout_percentage) => replace(index, { rollout_percentage })}
                />
              </Field>
              <IconButton
                label={`Remove variant ${index + 1}`}
                icon={<Trash2 size={14} aria-hidden />}
                disabled={variants.length === 1}
                onClick={() => onChange(variants.toSpliced(index, 1))}
              />
            </div>
            <Field label="Payload" hint="Optional JSON that comes with this variant.">
              <TextArea
                mono
                rows={1}
                value={variant.payload}
                onChange={(event) => replace(index, { payload: event.target.value })}
              />
            </Field>
            {problems[index] && (
              <p role="alert" className="text-xs text-danger">
                {problems[index]}
              </p>
            )}
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => {
            const names = new Set(variants.map(({ key }) => key))
            let number = variants.length
            while (names.has(`test-${number}`)) number += 1
            share([...variants, { key: `test-${number}`, name: '', rollout_percentage: 0, payload: '' }])
          }}
        >
          Add variant
        </Button>
        <Button size="sm" variant="ghost" onClick={() => share(variants)}>
          Same share for all
        </Button>
      </div>
    </div>
  )
}
