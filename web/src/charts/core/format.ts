import { BREAKDOWN_NULL, BREAKDOWN_OTHER, type BreakdownValue, type ValueFormat } from '../types'

export const DEFAULT_LOCALE = 'en-US'
export const NO_VALUE = '–'

const cache = new Map<string, Intl.NumberFormat>()

function number(locale: string, options: Intl.NumberFormatOptions): Intl.NumberFormat {
  const key = locale + JSON.stringify(options)
  let format = cache.get(key)
  if (!format) cache.set(key, (format = new Intl.NumberFormat(locale, options)))
  return format
}

interface FormatOptions {
  locale?: string | undefined
  /** 12.9K instead of 12,900, for axes and tiles. */
  compact?: boolean
}

function plain(value: number, { decimals, minDecimals }: Partial<ValueFormat> = {}, { locale = DEFAULT_LOCALE, compact }: FormatOptions): string {
  const size = Math.abs(value)
  // Compact notation has no letter past trillions.
  if (size >= 1e15) return number(locale, { notation: 'scientific', maximumFractionDigits: 2 }).format(value)
  if (compact && !(decimals === undefined && size > 0 && size < 1)) {
    return number(locale, { notation: 'compact', maximumFractionDigits: decimals ?? 2 }).format(value)
  }
  if (minDecimals !== undefined) {
    const most = Math.max(decimals ?? 2, minDecimals)
    return number(locale, { minimumFractionDigits: minDecimals, maximumFractionDigits: most }).format(value)
  }
  if (decimals !== undefined) {
    return number(locale, { minimumFractionDigits: decimals, maximumFractionDigits: decimals }).format(value)
  }
  if (size > 0 && size < 1) return number(locale, { maximumSignificantDigits: 3 }).format(value)
  return number(locale, { maximumFractionDigits: 2 }).format(value)
}

const UNITS: [name: string, seconds: number][] = [
  ['d', 86400],
  ['h', 3600],
  ['m', 60],
  ['s', 1],
]

/** 45s, 2m 12s, 1h 4m. At most two units. */
export function formatDuration(seconds: number, locale = DEFAULT_LOCALE): string {
  const sign = seconds < 0 ? '-' : ''
  const size = Math.abs(seconds)
  if (size === 0) return '0s'
  if (size < 1) return `${sign}${plain(Number((size * 1000).toPrecision(3)), undefined, { locale })}ms`
  if (size < 60) {
    const rounded = size < 10 ? Math.round(size * 10) / 10 : Math.round(size)
    if (rounded < 60) return `${sign}${number(locale, { maximumFractionDigits: 1 }).format(rounded)}s`
  }
  // Round to the smaller of the two units first, so 59m 59.9s becomes 1h, not 59m 60s.
  const at = size >= 86400 ? 0 : size >= 3600 ? 1 : 2
  const small = UNITS[at + 1]![1]
  const total = Math.round(size / small) * small
  const top = UNITS.findIndex(([, unit]) => total >= unit)
  const [bigName, big] = UNITS[top]!
  const count = Math.floor(total / big)
  const next = UNITS[top + 1]
  const rest = next ? Math.floor((total - count * big) / next[1]) : 0
  const head = `${sign}${plain(count, undefined, { locale })}${bigName}`
  return next && rest > 0 ? `${head} ${rest}${next[0]}` : head
}

export function formatValue(
  value: number | null | undefined,
  format: ValueFormat = { kind: 'numeric' },
  options: FormatOptions = {},
): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return NO_VALUE
  let text: string
  switch (format.kind) {
    case 'duration':
      text = formatDuration(value, options.locale)
      break
    case 'duration_ms':
      text = formatDuration(value / 1000, options.locale)
      break
    case 'percentage':
      text = `${plain(value, format, options)}%`
      break
    case 'percentage_scaled':
      text = `${plain(value * 100, format, options)}%`
      break
    case 'currency':
      text = currency(value, format, options)
      break
    case 'short':
      text = plain(value, format, { ...options, compact: true })
      break
    default:
      text = plain(value, format, options)
  }
  return `${format.prefix ?? ''}${text}${format.postfix ?? ''}`
}

function currency(value: number, format: ValueFormat, { locale = DEFAULT_LOCALE, compact }: FormatOptions): string {
  const short = compact || Math.abs(value) >= 1e15
  const options: Intl.NumberFormatOptions = short
    ? { notation: 'compact', maximumFractionDigits: format.decimals ?? 2 }
    : format.decimals === undefined
      ? {}
      : { minimumFractionDigits: format.decimals, maximumFractionDigits: format.decimals }
  return money(value, format.currency, locale, options)
}

function money(value: number, code = 'USD', locale = DEFAULT_LOCALE, options: Intl.NumberFormatOptions = {}): string {
  try {
    return number(locale, { style: 'currency', currency: code, ...options }).format(value)
  } catch {
    // Not a currency code. The amount still matters more than the symbol.
    return `${number(locale, options).format(value)} ${code}`
  }
}

/**
 * Labels for an axis, with as many decimals as its steps need. The format's own
 * decimals are for values: with 0 of them, 1M and 1.5M would both read 2M.
 */
export function formatTicks(ticks: readonly number[], format: ValueFormat = { kind: 'numeric' }, locale?: string): string[] {
  if (format.kind === 'duration' || format.kind === 'duration_ms') {
    return ticks.map((tick) => formatValue(tick, format, { locale }))
  }
  const factor = format.kind === 'percentage_scaled' ? 100 : 1
  const shown = ticks.map((tick) => Number((tick * factor).toPrecision(12)))
  const compact = format.kind === 'short' || Math.max(...shown.map(Math.abs)) >= 10_000
  // Intl decides how to shorten: by 1,000 in English, by 10,000 in Japanese.
  const at = (value: number, digits: number) =>
    number(locale ?? DEFAULT_LOCALE, {
      maximumFractionDigits: digits,
      ...(compact ? { notation: 'compact' } : {}),
    }).format(value)
  let decimals = 0
  while (decimals < 7 && shown.some((value) => Math.abs(value) < 1e15 && at(value, decimals) !== at(value, 20))) {
    decimals++
  }
  const smallest = Math.min(...shown.map(Math.abs).filter((size) => size > 0))
  const options: Intl.NumberFormatOptions =
    decimals === 7 && smallest < 1e-6
      ? { notation: 'scientific', maximumFractionDigits: 2 }
      : { maximumFractionDigits: decimals, ...(compact ? { notation: 'compact' } : {}) }
  // $0.50, not $0.5.
  if (format.kind === 'currency' && !compact && decimals === 1) options.maximumFractionDigits = 2
  return shown.map((value) => {
    const size = Math.abs(value)
    const own: Intl.NumberFormatOptions =
      value === 0
        ? { maximumFractionDigits: 0 }
        : size >= 1e15
          ? { notation: 'scientific', maximumFractionDigits: 2 }
          : { ...options }
    const cents = format.kind === 'currency' && !own.notation && !Number.isInteger(value)
    const text =
      format.kind === 'currency'
        ? money(value, format.currency, locale, { minimumFractionDigits: cents ? Math.min(2, own.maximumFractionDigits!) : 0, ...own })
        : number(locale ?? DEFAULT_LOCALE, own).format(value)
    const percent = format.kind === 'percentage' || format.kind === 'percentage_scaled' ? '%' : ''
    return `${format.prefix ?? ''}${text}${percent}${format.postfix ?? ''}`
  })
}

/** A share from 0 to 1 as a percentage with one decimal. */
export function formatShare(share: number | null, locale = DEFAULT_LOCALE): string {
  if (share === null || !Number.isFinite(share)) return NO_VALUE
  return number(locale, { style: 'percent', maximumFractionDigits: 1 }).format(share)
}

export function breakdownLabel(value: BreakdownValue | undefined): string {
  if (Array.isArray(value)) return value.map(breakdownLabel).join(' · ')
  if (value === BREAKDOWN_OTHER) return 'Other'
  if (value === null || value === undefined || value === BREAKDOWN_NULL) return 'None'
  return value === '' ? '(empty)' : String(value)
}
