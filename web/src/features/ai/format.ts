import { formatCompact, formatNumber } from '@/lib/format'

/** Calls often cost much less than a cent, so small amounts keep two digits that count. */
export function formatCost(value: number | null): string {
  if (value === null) return '–'
  if (value === 0) return '$0'
  if (value >= 1) return `$${formatNumber(Math.round(value * 100) / 100)}`
  if (value < 0.000001) return '<$0.000001'
  const digits = Math.min(8, Math.max(2, 1 - Math.floor(Math.log10(value))))
  return `$${value.toFixed(digits)}`
}

export function formatSeconds(value: number | null): string {
  if (value === null) return '–'
  if (value < 1) return `${Math.round(value * 1000)} ms`
  if (value < 60) return `${value.toFixed(1)} s`
  return `${Math.floor(value / 60)} min ${Math.round(value % 60)} s`
}

export const formatTokens = (value: number | null) => (value === null ? '–' : formatCompact(value))
