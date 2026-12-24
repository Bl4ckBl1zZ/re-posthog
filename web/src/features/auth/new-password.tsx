import { useState } from 'react'

import { Field } from '@/components/field'
import { PasswordInput } from '@/components/password-input'
import { cx } from '@/lib/cx'

import { strengthOf } from './password-strength'

export const MIN_PASSWORD = 8

const COLOURS = ['bg-danger', 'bg-danger', 'bg-danger', 'bg-warning', 'bg-success', 'bg-success']

/** A box for choosing a password, with a bar that shows how good it is. The server decides in the end. */
export function NewPasswordField({ label = 'Password', name = 'password' }: { label?: string; name?: string }) {
  const [typed, setTyped] = useState('')
  const { score, hint } = strengthOf(typed, MIN_PASSWORD)
  return (
    <div>
      <Field label={label} name={name} hint={typed === '' ? `At least ${MIN_PASSWORD} characters. Longer is better than complicated.` : undefined}>
        <PasswordInput required minLength={MIN_PASSWORD} autoComplete="new-password" onValueChange={setTyped} />
      </Field>
      {typed !== '' && (
        <div className="mt-1.5 flex items-start gap-2">
          <span
            role="meter"
            aria-label="Strength of the password"
            aria-valuemin={0}
            aria-valuemax={5}
            aria-valuenow={score}
            aria-valuetext={`${score} of 5`}
            className="mt-1.5 h-1.5 w-20 shrink-0 overflow-hidden rounded-full bg-sunken"
          >
            <span className={cx('block h-full rounded-full transition-[width]', COLOURS[score])} style={{ width: `${score * 20}%` }} />
          </span>
          <span className="min-w-0 text-xs text-muted">{hint || 'Good password'}</span>
        </div>
      )}
    </div>
  )
}
