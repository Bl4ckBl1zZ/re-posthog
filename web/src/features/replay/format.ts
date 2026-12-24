import type { Clock } from './preferences'

/** `1:02:03` or `2:03`. */
export function formatClock(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds))
  const [h, m, s] = [Math.floor(whole / 3600), Math.floor(whole / 60) % 60, whole % 60]
  const two = (value: number) => String(value).padStart(2, '0')
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`
}

/** Without the part that is the same everywhere, if there is a path. */
export function shortUrl(url: string | null): string {
  if (!url) return ''
  if (!URL.canParse(url)) return url
  const { host, pathname, search, hash, protocol } = new URL(url)
  if (!protocol.startsWith('http')) return url
  return pathname === '/' && search === '' && hash === '' ? host : `${pathname}${search}${hash}`
}

/** `14:03:05` in a time zone. A zone that the browser does not know is that of the browser. */
export function formatTimeOfDay(time: number, timeZone?: string): string {
  const options = { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' } as const
  try {
    return new Intl.DateTimeFormat('en-GB', { ...options, timeZone }).format(time)
  } catch {
    return new Intl.DateTimeFormat('en-GB', options).format(time)
  }
}

/** A moment of a recording, as somebody wants to read it. `zone` is that of the recorded device. */
export function formatMoment(time: number, start: number, clock: Clock, zone?: string): string {
  if (clock === 'relative') return formatClock((time - start) / 1000)
  return formatTimeOfDay(time, clock === 'utc' ? 'UTC' : zone)
}

export const CLOCK_LABELS: Record<Clock, string> = { relative: 'Relative', utc: 'UTC', device: 'Device' }
