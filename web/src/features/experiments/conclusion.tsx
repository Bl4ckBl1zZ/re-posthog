import { Field, TextArea } from '@/components/field'
import { Select } from '@/components/select'

import type { Conclusion } from './api'
import { CONCLUSIONS } from './status'

export interface Outcome {
  conclusion: Conclusion | null
  comment: string
}

/** How it turned out, and why somebody thinks so. */
export function ConclusionFields({ value, onChange }: { value: Outcome; onChange: (value: Outcome) => void }) {
  return (
    <>
      <Field label="Conclusion">
        <Select
          options={CONCLUSIONS}
          placeholder="Select a conclusion"
          {...(value.conclusion !== null && { defaultValue: value.conclusion })}
          onChange={(conclusion) => onChange({ ...value, conclusion })}
        />
      </Field>
      <Field label="Comment (optional)">
        <TextArea
          rows={5}
          maxLength={4000}
          placeholder="Optional details about why this conclusion was selected..."
          value={value.comment}
          onChange={(event) => onChange({ ...value, comment: event.target.value })}
        />
      </Field>
    </>
  )
}
