import { useState } from 'react'

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/**
 * Edits on top of what the server has. Send `changed`, never all values: someone else may have
 * changed the others in the meantime. What was not touched follows the server.
 */
export function useEdits<Values extends object>(saved: Values) {
  const [edits, setEdits] = useState<Partial<Values>>({})
  const keys = Object.keys(edits) as (keyof Values)[]
  const changed: Partial<Values> = {}
  for (const key of keys) if (!same(edits[key], saved[key])) changed[key] = edits[key]
  return {
    values: { ...saved, ...edits },
    changed,
    isDirty: Object.keys(changed).length > 0,
    edit: (next: Partial<Values>) => setEdits((before) => ({ ...before, ...next })),
    /** Call it with what was sent. Edits made while it was on its way stay. */
    onSaved: (sent: Partial<Values>) =>
      setEdits((now) => {
        const rest = { ...now }
        for (const key of Object.keys(sent) as (keyof Values)[]) if (same(rest[key], sent[key])) delete rest[key]
        return rest
      }),
  }
}
