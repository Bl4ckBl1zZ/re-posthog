import { Field as BaseField } from '@base-ui/react/field'

import { Field } from '@/components/field'

/** As the server accepts it. */
const MAX_BYTES = 20 * 1024 * 1024

interface CsvFieldProps {
  onChange: (file: File | null) => void
  error: string | undefined
  required?: boolean
}

/** Picks a list of persons. */
export function CsvField({ onChange, error, required = false }: CsvFieldProps) {
  return (
    <Field
      label="CSV file"
      name="csv"
      error={error}
      hint="One distinct ID per line, or columns with a header, one of them person_id, distinct_id or email."
    >
      <BaseField.Control
        type="file"
        accept=".csv,.txt,text/csv,text/plain"
        required={required}
        onChange={(event) => onChange((event.currentTarget as HTMLInputElement).files?.[0] ?? null)}
        className="max-w-full text-sm file:mr-3 file:h-8 file:rounded-md file:border file:border-solid file:border-control file:bg-surface file:px-3 file:font-medium"
      />
    </Field>
  )
}

export const csvProblem = (file: File | null) =>
  file && file.size > MAX_BYTES ? 'The file is larger than 20 MB. Split it.' : undefined
