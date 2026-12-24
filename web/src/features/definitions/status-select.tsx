import { Select } from '@/components/select'

const STATES = [
  { value: 'any', label: 'Any status' },
  { value: 'verified', label: 'Verified' },
  { value: 'unverified', label: 'Unverified' },
] as const
type State = 'verified' | 'unverified'

/** For the server: `null` is both. */
export const isVerified = (state: State | undefined) => (state === undefined ? null : state === 'verified')

export function StatusSelect({ value, onChange }: { value: State | undefined; onChange: (value: State | undefined) => void }) {
  return (
    <Select inline aria-label="Status" options={STATES} value={value ?? 'any'} onChange={(next) => onChange(next === 'any' ? undefined : next)} />
  )
}
