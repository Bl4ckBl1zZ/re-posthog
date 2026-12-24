import type { SelectOption } from '@/components/select'
import { formatDate } from '@/lib/format'

/** Days, or `never`. `keep` leaves the date of the key as it is. */
export type Expiry = 'keep' | 'never' | '1' | '7' | '30' | '90' | '365'

export const EXPIRIES: readonly SelectOption<Expiry>[] = [
  { value: 'never', label: 'Never' },
  { value: '1', label: '1 day' },
  { value: '7', label: '7 days' },
  { value: '30', label: '30 days' },
  { value: '90', label: '90 days' },
  { value: '365', label: '1 year' },
]

export const isExpired = (at: string | null | undefined) => at != null && Date.parse(at) <= Date.now()

export function expiryOptions(current: string | null | undefined): readonly SelectOption<Expiry>[] {
  if (current == null) return EXPIRIES
  return [{ value: 'keep', label: `${isExpired(current) ? 'Expired' : 'Expires'} ${formatDate(current)}` }, ...EXPIRIES]
}

/** What to send to the server. Undefined: nothing changes. */
export function expiresAt(expiry: Expiry, now = Date.now()): string | null | undefined {
  if (expiry === 'keep') return undefined
  return expiry === 'never' ? null : new Date(now + Number(expiry) * 86_400_000).toISOString()
}
