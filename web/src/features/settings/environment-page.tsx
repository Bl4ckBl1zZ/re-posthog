import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { Form } from '@/components/form'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useEdits } from '@/lib/use-edits'

import { type EnvironmentChange, environmentQuery, type EnvironmentSettings } from './api'
import { useEnvironmentSave } from './save'
import { Bordered, SettingsPage } from './setting'

/** Settings of the environment in the address, one below the other. */
export function EnvironmentSettingsPage({
  title,
  children,
}: {
  title: string
  children: (settings: EnvironmentSettings, disabled: boolean) => ReactNode
}) {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  return (
    <SettingsPage title={title}>
      {settings.isPending && <LoadingState />}
      {settings.isError && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && (
        <div key={team.id} className="contents">
          {!isProjectAdmin && <Banner>Only administrators can change these settings.</Banner>}
          {children(settings.data, !isProjectAdmin)}
        </div>
      )}
    </SettingsPage>
  )
}

/** Saves as soon as it is pressed. */
export function SettingSwitch({
  label,
  hint,
  checked,
  disabled = false,
  message,
  toChange,
}: {
  label: string
  hint?: string
  checked: boolean
  /** For another reason than the rights of the person. */
  disabled?: boolean
  message?: string
  toChange: (checked: boolean) => EnvironmentChange
}) {
  const { save, disabled: isMember } = useEnvironmentSave({ ...(message !== undefined && { message }) })
  return (
    <Bordered>
      <Switch
        label={label}
        {...(hint !== undefined && { hint })}
        checked={checked}
        disabled={disabled || isMember}
        onChange={(next) => save.mutate(toChange(next))}
      />
    </Bordered>
  )
}

interface SettingFormProps<Values extends object> {
  /** The form shows this while nothing is edited. */
  saved: Values
  /** Gets only what was changed. */
  toChange: (changed: Partial<Values>) => EnvironmentChange
  /** Says why the values cannot be saved yet. */
  problem?: (values: Values) => string | undefined
  label?: string
  children: (values: Values, edit: (next: Partial<Values>) => void, disabled: boolean) => ReactNode
}

/** For values that people type, which wait for a button. */
export function SettingForm<Values extends object>({ saved, toChange, problem, label = 'Save', children }: SettingFormProps<Values>) {
  const { save, disabled } = useEnvironmentSave({ quiet: true })
  const { values, changed, isDirty, edit, onSaved } = useEdits(saved)
  const unfinished = problem?.(values)
  return (
    <div className="max-w-lg">
      <Form onSubmit={() => save.mutate(toChange(changed), { onSuccess: () => onSaved(changed) })} error={save.error}>
        <UnsavedGuard when={isDirty} />
        {children(values, edit, disabled)}
        {!disabled && (
          <div>
            <Button
              type="submit"
              variant="primary"
              loading={save.isPending}
              disabledReason={save.isPending ? undefined : (unfinished ?? (isDirty ? undefined : 'No changes to save'))}
            >
              {label}
            </Button>
          </div>
        )}
      </Form>
    </div>
  )
}

/** Adds one line at a time to a list that is saved at once. */
export function AddRow({
  label,
  placeholder,
  addLabel,
  start = '',
  problem,
  onAdd,
  onCancel,
}: {
  label: string
  placeholder: string
  addLabel: string
  start?: string
  problem: (text: string) => string | undefined
  onAdd: (text: string) => void
  onCancel: () => void
}) {
  const [text, setText] = useState(start)
  const wrong = problem(text.trim())
  return (
    <form
      className="flex flex-col gap-2 rounded-md border border-line bg-surface p-3"
      onSubmit={(event) => {
        event.preventDefault()
        if (wrong === undefined) onAdd(text.trim())
      }}
    >
      <Input mono autoFocus aria-label={label} placeholder={placeholder} value={text} onValueChange={setText} />
      <div className="flex justify-end gap-2">
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" disabledReason={wrong}>
          {addLabel}
        </Button>
      </div>
    </form>
  )
}
