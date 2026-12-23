import { Form as BaseForm } from '@base-ui/react/form'
import { type ReactNode, useMemo, useState } from 'react'

import { ApiError } from '@/api/request'

import { Banner } from './banner'

interface FormProps<Values> {
  /** Gets the values of all named fields. Called only when the browser checks pass. */
  onSubmit: (values: Values) => void
  /**
   * The error of the last attempt, for example `mutation.error`. It is shown at the field
   * that caused it, or above the form if it belongs to none.
   */
  error?: Error | null
  children: ReactNode
}

export function Form<Values extends object>({ onSubmit, error = null, children }: FormProps<Values>) {
  const [names, setNames] = useState<string[]>([])
  const attr = error instanceof ApiError && error.attr !== null && names.includes(error.attr) ? error.attr : null
  const errors = useMemo(() => (error && attr !== null ? { [attr]: error.message } : {}), [error, attr])
  return (
    <BaseForm
      errors={errors}
      // A dialog can stand in the form of a page, which must not be sent with it.
      onSubmit={(event) => event.stopPropagation()}
      onFormSubmit={(values) => {
        setNames(Object.keys(values))
        onSubmit(values as Values)
      }}
      className="flex flex-col gap-4"
    >
      {error && attr === null && <Banner tone="danger">{error.message}</Banner>}
      {children}
    </BaseForm>
  )
}
