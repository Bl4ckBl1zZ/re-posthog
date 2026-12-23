import { Field } from '@/components/field'
import { PasswordInput } from '@/components/password-input'

export const MIN_PASSWORD = 8

/** A box for choosing a password. The server decides in the end. */
export function NewPasswordField({ label = 'Password', name = 'password' }: { label?: string; name?: string }) {
  return (
    <Field label={label} name={name} hint={`At least ${MIN_PASSWORD} characters. Longer is better than complicated.`}>
      <PasswordInput required minLength={MIN_PASSWORD} autoComplete="new-password" />
    </Field>
  )
}
